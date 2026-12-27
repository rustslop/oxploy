//! Monitoring endpoints.

#![allow(missing_docs, clippy::cast_precision_loss)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use crate::tenancy;
use axum::{Json, extract::State};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_monitoring::access_log::AccessLogEntry;
use oxploy_monitoring::alert::{Alert, AlertEvaluator, AlertThreshold, dispatch_alerts};
use oxploy_notifications::NotificationDispatcher;
use oxploy_proxy::ProxyType;
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct HostStatsResponse {
    pub cpu_percent: f64,
    pub memory_percent: f64,
    pub disk_percent: f64,
    pub uptime_seconds: u64,
    pub total_memory_mb: u64,
    pub used_memory_mb: u64,
    pub total_disk_gb: f64,
    pub used_disk_gb: f64,
}

#[derive(Debug, Serialize)]
pub struct ContainerStatsResponse {
    pub container_id: String,
    pub name: String,
    pub cpu_percent: f64,
    pub memory_usage_mb: f64,
}

/// Get host system metrics.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/monitoring/host",
    operation_id = "monitoring_host_stats",
    tag = "monitoring",
    responses((status = OK, body = HostStatsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn host_stats(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<HostStatsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    tenancy::require_operator(&auth, &state.db).await?;
    let metrics = oxploy_monitoring::metrics::collect_host()
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    let mem_pct = if metrics.memory_total_bytes > 0 {
        (metrics.memory_used_bytes as f64 / metrics.memory_total_bytes as f64) * 100.0
    } else {
        0.0
    };
    let disk_pct = if metrics.disk_total_bytes > 0 {
        (metrics.disk_used_bytes as f64 / metrics.disk_total_bytes as f64) * 100.0
    } else {
        0.0
    };

    Ok(Json(HostStatsResponse {
        cpu_percent: metrics.cpu_percent,
        memory_percent: mem_pct,
        disk_percent: disk_pct,
        uptime_seconds: metrics.uptime_secs,
        total_memory_mb: metrics.memory_total_bytes / (1024 * 1024),
        used_memory_mb: metrics.memory_used_bytes / (1024 * 1024),
        total_disk_gb: metrics.disk_total_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        used_disk_gb: metrics.disk_used_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
    }))
}

// ---------------------------------------------------------------------------
// Alert threshold management
// ---------------------------------------------------------------------------

/// Response body for `GET /monitoring/alert-thresholds`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AlertThresholdsResponse {
    /// Current alert thresholds.
    pub thresholds: AlertThreshold,
}

/// Request body for `PUT /monitoring/alert-thresholds`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateAlertThresholdsRequest {
    /// New alert thresholds (partial update supported — `None` fields are left unchanged).
    pub thresholds: AlertThreshold,
}

/// Response body for `POST /monitoring/test-alert`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TestAlertResponse {
    /// Whether the test alert was dispatched successfully.
    pub success: bool,
    /// The alerts that would have been triggered based on current metrics.
    pub triggered_alerts: Vec<Alert>,
    /// Human-readable status message.
    pub message: String,
}

/// Get the current alert thresholds.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/monitoring/alert-thresholds",
    operation_id = "monitoring_get_alert_thresholds",
    tag = "monitoring",
    responses((status = OK, body = AlertThresholdsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_alert_thresholds(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<AlertThresholdsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    tenancy::require_operator(&auth, &state.db).await?;

    let thresholds = load_thresholds(&state.config.data_dir).await?;

    Ok(Json(AlertThresholdsResponse { thresholds }))
}

/// Update the alert thresholds.
///
/// Accepts a partial update: fields set to `None` in the request body
/// are left at their current value.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/monitoring/alert-thresholds",
    operation_id = "monitoring_update_alert_thresholds",
    tag = "monitoring",
    request_body = UpdateAlertThresholdsRequest,
    responses((status = OK, body = AlertThresholdsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_alert_thresholds(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateAlertThresholdsRequest>,
) -> Result<Json<AlertThresholdsResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    tenancy::require_operator(&auth, &state.db).await?;

    let current = load_thresholds(&state.config.data_dir).await?;
    let merged = merge_thresholds(current, body.thresholds);
    save_thresholds(&merged, &state.config.data_dir).await?;

    tracing::info!(
        cpu = ?merged.cpu_percent,
        memory = ?merged.memory_percent,
        disk = ?merged.disk_percent,
        "alert thresholds updated"
    );

    Ok(Json(AlertThresholdsResponse { thresholds: merged }))
}

/// Send a test alert notification using current host metrics.
///
/// Evaluates the current metrics against the configured thresholds and
/// dispatches a notification for any exceeded thresholds. If no thresholds
/// are exceeded, sends a synthetic test alert anyway.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/monitoring/test-alert",
    operation_id = "monitoring_test_alert",
    tag = "monitoring",
    responses((status = OK, body = TestAlertResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_alert(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<TestAlertResponse>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Settings)?;
    tenancy::require_operator(&auth, &state.db).await?;

    let thresholds = load_thresholds(&state.config.data_dir).await?;
    let metrics = oxploy_monitoring::metrics::collect_host()
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    let mem_pct = if metrics.memory_total_bytes > 0 {
        (metrics.memory_used_bytes as f64 / metrics.memory_total_bytes as f64) * 100.0
    } else {
        0.0
    };
    let disk_pct = if metrics.disk_total_bytes > 0 {
        (metrics.disk_used_bytes as f64 / metrics.disk_total_bytes as f64) * 100.0
    } else {
        0.0
    };

    let mut triggered =
        AlertEvaluator::check_thresholds(metrics.cpu_percent, mem_pct, disk_pct, &thresholds);

    // If nothing exceeded, create a synthetic test alert so the user can verify
    // the notification pipeline works.
    if triggered.is_empty() {
        triggered.push(Alert {
            metric: "test".to_string(),
            current_value: 0.0,
            threshold: 0.0,
            message: "This is a test alert from Oxploy monitoring.".to_string(),
        });
    }

    let dispatcher = NotificationDispatcher::new();
    match dispatch_alerts(&triggered, "test-server", &dispatcher).await {
        Ok(()) => Ok(Json(TestAlertResponse {
            success: true,
            triggered_alerts: triggered,
            message: "Test alert dispatched successfully.".to_string(),
        })),
        Err(e) => Ok(Json(TestAlertResponse {
            success: false,
            triggered_alerts: triggered,
            message: format!("Test alert dispatched with errors: {e}"),
        })),
    }
}

// ---------------------------------------------------------------------------
// Access log endpoints
// ---------------------------------------------------------------------------

/// Query parameters for access log listing.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct AccessLogsQuery {
    /// Filter by status code ranges (e.g. `["success","client"]`).
    pub status: Option<Vec<String>>,
    /// Search filter applied to request host (case-insensitive).
    pub search: Option<String>,
    /// Start of date range filter (ISO 8601).
    pub start: Option<String>,
    /// End of date range filter (ISO 8601).
    pub end: Option<String>,
    /// Page index (0-based).
    pub page_index: Option<usize>,
    /// Number of entries per page.
    pub page_size: Option<usize>,
    /// Sort field (`timestamp`, `status_code`, `duration_ms`).
    pub sort_by: Option<String>,
    /// Sort descending when true.
    pub sort_desc: Option<bool>,
}

/// Response body for `GET /monitoring/access-logs`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AccessLogsResponse {
    /// Parsed access log entries for this page.
    pub data: Vec<oxploy_monitoring::access_log::AccessLogEntry>,
    /// Total number of entries matching the filter (before pagination).
    pub total_count: usize,
}

/// Response body for `GET /monitoring/access-logs/summary`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AccessLogsSummaryResponse {
    /// Summary statistics.
    pub summary: oxploy_monitoring::access_log::AccessLogSummary,
}

/// Read and parse the access log of the proxy the host of the panel routes
/// through.
///
/// Reads the access log file (OBS-030), parses each line as JSON, and returns
/// the matching entries with optional filtering, searching, and pagination.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/monitoring/access-logs",
    operation_id = "monitoring_get_access_logs",
    tag = "monitoring",
    params(AccessLogsQuery),
    responses((status = OK, body = AccessLogsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_access_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    axum::extract::Query(query): axum::extract::Query<AccessLogsQuery>,
) -> Result<Json<AccessLogsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    tenancy::require_operator(&auth, &state.db).await?;

    let mut entries = access_log_entries(&state).await?;

    // Apply date range filter
    if query.start.is_some() || query.end.is_some() {
        entries = oxploy_monitoring::access_log::filter_by_date(
            &entries,
            query.start.as_deref(),
            query.end.as_deref(),
        );
    }

    // Apply search filter
    if let Some(ref search) = query.search
        && !search.is_empty()
    {
        entries = oxploy_monitoring::access_log::filter_by_search(&entries, search);
    }

    // Apply status filter
    if let Some(ref statuses) = query.status
        && !statuses.is_empty()
    {
        let status_refs: Vec<&str> = statuses.iter().map(String::as_str).collect();
        entries = oxploy_monitoring::access_log::filter_by_status(&entries, &status_refs);
    }

    // Paginate and sort
    let page_index = query.page_index.unwrap_or(0);
    let page_size = query.page_size.unwrap_or(50).clamp(1, 500);
    let sort_by = query.sort_by.as_deref();
    let sort_desc = query.sort_desc.unwrap_or(true);

    let (data, total_count) = oxploy_monitoring::access_log::paginate_entries(
        entries, page_index, page_size, sort_by, sort_desc,
    );

    Ok(Json(AccessLogsResponse { data, total_count }))
}

/// Get summary statistics from access logs.
///
/// Parses all access log entries and returns aggregated statistics including
/// status code distribution, top paths, top hosts, and timing metrics.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/monitoring/access-logs/summary",
    operation_id = "monitoring_get_access_logs_summary",
    tag = "monitoring",
    params(AccessLogsQuery),
    responses((status = OK, body = AccessLogsSummaryResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_access_logs_summary(
    auth: AuthUser,
    State(state): State<AppState>,
    axum::extract::Query(query): axum::extract::Query<AccessLogsQuery>,
) -> Result<Json<AccessLogsSummaryResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    tenancy::require_operator(&auth, &state.db).await?;

    let mut entries = access_log_entries(&state).await?;

    // Apply date range filter
    if query.start.is_some() || query.end.is_some() {
        entries = oxploy_monitoring::access_log::filter_by_date(
            &entries,
            query.start.as_deref(),
            query.end.as_deref(),
        );
    }

    // Apply search filter
    if let Some(ref search) = query.search
        && !search.is_empty()
    {
        entries = oxploy_monitoring::access_log::filter_by_search(&entries, search);
    }

    // Apply status filter
    if let Some(ref statuses) = query.status
        && !statuses.is_empty()
    {
        let status_refs: Vec<&str> = statuses.iter().map(String::as_str).collect();
        entries = oxploy_monitoring::access_log::filter_by_status(&entries, &status_refs);
    }

    let summary = oxploy_monitoring::access_log::access_log_summary(&entries);

    Ok(Json(AccessLogsSummaryResponse { summary }))
}

/// The entries of the access log of the proxy the host of the panel routes
/// through, for the Requests and Access Logs pages (OBS-030).
///
/// Where the host routes through Caddy it is `{data_dir}/caddy/access.log`,
/// which its sites write where they carry their `log` directive, read as the
/// traffic analytics read it; else it is where Traefik writes its. No entries
/// where the file does not exist.
pub(crate) async fn access_log_entries(state: &AppState) -> Result<Vec<AccessLogEntry>, ApiError> {
    let proxy_type = oxploy_jobs::proxy_routes::proxy_type_for_server(&state.db, None).await;
    let content = read_access_log_file(proxy_type, &state.config.data_dir).await?;
    Ok(match proxy_type {
        ProxyType::Caddy => oxploy_monitoring::access_log::parse_caddy_access_logs(&content),
        ProxyType::Traefik | ProxyType::None => {
            oxploy_monitoring::access_log::parse_access_logs(&content)
        }
    })
}

/// Read the access log file of a proxy on the host of the panel.
///
/// The access log file is located at `{data_dir}/traefik/dynamic/access.log`
/// for Traefik and at `{data_dir}/caddy/access.log` for Caddy.
/// Returns an empty string if the file does not exist.
async fn read_access_log_file(proxy_type: ProxyType, data_dir: &str) -> Result<String, ApiError> {
    let access_log_path = oxploy_jobs::traffic::access_log_path_of(proxy_type, data_dir);

    match tokio::fs::read_to_string(&access_log_path).await {
        Ok(contents) => Ok(contents),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            tracing::debug!(path = %access_log_path.display(), "access log file not found");
            Ok(String::new())
        }
        Err(e) => {
            tracing::warn!(error = %e, path = %access_log_path.display(), "failed to read access log");
            Err(ApiError::Internal(format!("failed to read access log: {e}")))
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers — threshold persistence via a simple JSON file in the data dir
// ---------------------------------------------------------------------------

/// Load thresholds from a JSON file in the data directory.
///
/// Falls back to default (no thresholds) if the file does not exist or is
/// corrupt.
async fn load_thresholds(data_dir: &str) -> Result<AlertThreshold, ApiError> {
    let path = std::path::Path::new(data_dir).join("alert-thresholds.json");

    match tokio::fs::read_to_string(&path).await {
        Ok(contents) => {
            let thresholds: AlertThreshold = serde_json::from_str(&contents).unwrap_or_else(|e| {
                tracing::warn!(error = %e, "failed to parse alert thresholds");
                AlertThreshold::default()
            });
            Ok(thresholds)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(AlertThreshold::default()),
        Err(e) => {
            tracing::warn!(error = %e, path = %path.display(), "failed to read alert thresholds");
            Ok(AlertThreshold::default())
        }
    }
}

/// Save thresholds to a JSON file in the data directory.
async fn save_thresholds(thresholds: &AlertThreshold, data_dir: &str) -> Result<(), ApiError> {
    let dir = std::path::Path::new(data_dir);

    // Ensure the directory exists.
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to create config directory: {e}")))?;

    let path = dir.join("alert-thresholds.json");
    let contents = serde_json::to_string_pretty(thresholds)
        .map_err(|e| ApiError::Internal(format!("failed to serialize thresholds: {e}")))?;

    // Write atomically via temp file + rename.
    let tmp = tempfile::NamedTempFile::new_in(dir)
        .map_err(|e| ApiError::Internal(format!("failed to create temp file: {e}")))?;
    tokio::fs::write(tmp.path(), &contents)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to write thresholds: {e}")))?;
    tmp.persist(&path)
        .map_err(|e| ApiError::Internal(format!("failed to persist thresholds: {e}")))?;

    Ok(())
}

/// Merge new threshold values into existing ones.
///
/// For each field: if the new value is `Some`, it replaces the old value.
/// If the new value is `None`, the old value is preserved.
fn merge_thresholds(current: AlertThreshold, new: AlertThreshold) -> AlertThreshold {
    AlertThreshold {
        cpu_percent: new.cpu_percent.or(current.cpu_percent),
        memory_percent: new.memory_percent.or(current.memory_percent),
        disk_percent: new.disk_percent.or(current.disk_percent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_merge_thresholds_all_new() {
        let current = AlertThreshold::default();
        let new = AlertThreshold::new().with_cpu(80.0).with_memory(90.0).with_disk(95.0);

        let merged = merge_thresholds(current, new);
        assert_eq!(merged.cpu_percent, Some(80.0));
        assert_eq!(merged.memory_percent, Some(90.0));
        assert_eq!(merged.disk_percent, Some(95.0));
    }

    #[test]
    fn test_merge_thresholds_partial_update() {
        let current = AlertThreshold::new().with_cpu(80.0).with_memory(85.0).with_disk(90.0);
        let new = AlertThreshold::new().with_cpu(75.0);

        let merged = merge_thresholds(current, new);
        assert_eq!(merged.cpu_percent, Some(75.0));
        assert_eq!(merged.memory_percent, Some(85.0)); // preserved
        assert_eq!(merged.disk_percent, Some(90.0)); // preserved
    }

    #[test]
    fn test_merge_thresholds_none_clears() {
        // When the user explicitly sends `null` for a field, we preserve the old value.
        // This is the "partial update" semantics.
        let current = AlertThreshold::new().with_cpu(80.0);
        let new = AlertThreshold::default();

        let merged = merge_thresholds(current, new);
        assert_eq!(merged.cpu_percent, Some(80.0));
    }

    #[test]
    fn test_host_stats_response_serialization() {
        let resp = HostStatsResponse {
            cpu_percent: 45.2,
            memory_percent: 50.0,
            disk_percent: 50.0,
            uptime_seconds: 86400,
            total_memory_mb: 8192,
            used_memory_mb: 4096,
            total_disk_gb: 100.0,
            used_disk_gb: 50.0,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["cpu_percent"], 45.2);
        assert_eq!(json["memory_percent"], 50.0);
        assert_eq!(json["uptime_seconds"], 86400);
    }

    #[test]
    fn test_access_logs_query_defaults() {
        let query: AccessLogsQuery = serde_json::from_str("{}").unwrap();
        assert!(query.search.is_none());
        assert!(query.start.is_none());
        assert!(query.end.is_none());
        assert!(query.status.is_none());
        assert!(query.page_index.is_none());
        assert!(query.page_size.is_none());
    }

    #[test]
    fn test_access_logs_query_with_filters() {
        let query: AccessLogsQuery = serde_json::from_str(
            r#"{"search":"api","status":["200","404"],"pageIndex":2,"pageSize":100}"#,
        )
        .unwrap();
        assert_eq!(query.search.as_deref(), Some("api"));
        assert_eq!(query.status.as_ref().unwrap().len(), 2);
        assert_eq!(query.page_index, Some(2));
        assert_eq!(query.page_size, Some(100));
    }

    #[test]
    fn test_update_thresholds_request_deserialize() {
        let json = r#"{"thresholds":{"cpu_percent":85.0,"memory_percent":90.0}}"#;
        let req: UpdateAlertThresholdsRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.thresholds.cpu_percent, Some(85.0));
        assert_eq!(req.thresholds.memory_percent, Some(90.0));
        assert!(req.thresholds.disk_percent.is_none());
    }

    #[test]
    fn test_alert_threshold_default() {
        let t = AlertThreshold::default();
        assert!(t.cpu_percent.is_none());
        assert!(t.memory_percent.is_none());
        assert!(t.disk_percent.is_none());
    }

    #[test]
    fn test_alert_threshold_builder() {
        let t = AlertThreshold::new().with_cpu(75.0).with_memory(80.0).with_disk(85.0);
        assert_eq!(t.cpu_percent, Some(75.0));
        assert_eq!(t.memory_percent, Some(80.0));
        assert_eq!(t.disk_percent, Some(85.0));
    }
}
