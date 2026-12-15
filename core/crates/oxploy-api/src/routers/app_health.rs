//! The health monitor of an application (OBS-023; P12.S07).
//!
//! An application is handed to the monitor with `PUT
//! /applications/{id}/health-monitor`, which saves its policy: after how many
//! checks in a row that fail it is restarted, how many restarts are made
//! while it keeps failing, and how often it is checked. `GET` on the same
//! path answers the policy and what the monitor counted; `GET
//! /applications/{id}/health-monitor/results` lists the checks, newest first;
//! and `DELETE /applications/{id}/health-monitor?confirm=true` takes the
//! application from the monitor and forgets its checks.
//!
//! The monitor itself is [`oxploy_jobs::app_health`]: what it asks, how it
//! counts and when it restarts is written there.

use axum::Json;
use axum::extract::{Path, Query, State};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::application;
use oxploy_infra::db::entities::enums::HealthCheckType as EntityHealthCheckType;
use oxploy_infra::db::entities::{application_health_monitor, application_health_result};
use oxploy_infra::db::services::core::find_application_by_id;
use oxploy_jobs::app_health::{
    DEFAULT_FAILURE_THRESHOLD, DEFAULT_INTERVAL_SECS, DEFAULT_MAX_RESTARTS, Policy,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, Set,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::field_validation_error;
use crate::state::AppState;

/// How many checks a list answers, where none is asked.
const DEFAULT_LIMIT: u64 = 100;

/// The most a list answers.
const MAX_LIMIT: u64 = 500;

/// The policy of the monitor of an application, and what it counted.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct HealthMonitorResponse {
    /// Checks in a row that fail before the application is restarted.
    pub failure_threshold: i32,
    /// Restarts while the application keeps failing before the monitor stops.
    pub max_restarts: i32,
    /// Seconds between two checks.
    pub interval_secs: i32,
    /// Checks in a row that failed since the last restart decision.
    pub consecutive_failures: i32,
    /// Restarts made since the application last answered.
    pub restarts: i32,
    /// Whether the limit was reached and the channels were told.
    pub limit_reached: bool,
    /// `healthy`, `unhealthy` or `unknown`; absent until the first check.
    pub last_status: Option<String>,
    /// When the application was last checked, RFC 3339.
    pub last_checked_at: Option<String>,
    /// When the monitor last restarted the application, RFC 3339.
    pub last_restarted_at: Option<String>,
}

impl From<application_health_monitor::Model> for HealthMonitorResponse {
    fn from(m: application_health_monitor::Model) -> Self {
        let written = |at: OffsetDateTime| at.format(&Rfc3339).unwrap_or_default();
        Self {
            failure_threshold: m.failure_threshold,
            max_restarts: m.max_restarts,
            interval_secs: m.interval_secs,
            consecutive_failures: m.consecutive_failures,
            restarts: m.restarts,
            limit_reached: m.limit_reached,
            last_status: m.last_status,
            last_checked_at: m.last_checked_at.map(written),
            last_restarted_at: m.last_restarted_at.map(written),
        }
    }
}

/// One check, as `GET /applications/{id}/health-monitor/results` lists it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct HealthResultResponse {
    /// The id of the check.
    pub id: String,
    /// The server the application was checked on; absent for the one Oxploy
    /// itself runs on.
    pub server_id: Option<String>,
    /// `healthy`, `unhealthy` or `unknown`.
    pub status: String,
    /// How long the check took.
    pub duration_ms: i32,
    /// How the probe ended, where it ran.
    pub exit_code: Option<i32>,
    /// Why the application did not answer, or could not be asked.
    pub reason: Option<String>,
    /// Whether this check made the monitor restart the application.
    pub restarted: bool,
    /// Why the restart failed, where it did.
    pub restart_error: Option<String>,
    /// When the application was checked, RFC 3339.
    pub checked_at: String,
}

impl From<application_health_result::Model> for HealthResultResponse {
    fn from(m: application_health_result::Model) -> Self {
        Self {
            id: m.health_result_id,
            server_id: m.server_id,
            status: m.status,
            duration_ms: m.duration_ms,
            exit_code: m.exit_code,
            reason: m.reason,
            restarted: m.restarted,
            restart_error: m.restart_error,
            checked_at: m.checked_at.format(&Rfc3339).unwrap_or_default(),
        }
    }
}

/// The body of `PUT /applications/{id}/health-monitor`. A field left out
/// keeps what is saved, or takes the default where nothing is.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateHealthMonitorRequest {
    /// Checks in a row that fail before the application is restarted.
    pub failure_threshold: Option<i32>,
    /// Restarts while the application keeps failing before the monitor stops.
    pub max_restarts: Option<i32>,
    /// Seconds between two checks.
    pub interval_secs: Option<i32>,
}

/// The query of `DELETE /applications/{id}/health-monitor`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct RemoveQuery {
    /// Has to be `true`: the policy and the checks of the application are
    /// forgotten, and nothing restarts it again.
    pub confirm: Option<bool>,
}

/// The query of the list of checks.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ResultsQuery {
    /// How many checks to answer, the newest first; 100 where none is asked.
    pub limit: Option<u64>,
}

/// The application of a request, or `404`.
async fn application_of(state: &AppState, id: &str) -> Result<application::Model, ApiError> {
    find_application_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))
}

/// The saved policy of `id`, or `404` saying the application is not watched.
async fn policy_of(
    db: &DatabaseConnection,
    id: &str,
) -> Result<application_health_monitor::Model, ApiError> {
    application_health_monitor::Entity::find_by_id(id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} has no health monitor policy")))
}

/// `GET /applications/{id}/health-monitor`: the policy and what the monitor
/// counted.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    get,
    path = "/applications/{id}/health-monitor",
    operation_id = "app_health_status",
    tag = "app_health",
    params(("id" = String, Path)),
    responses((status = OK, body = HealthMonitorResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn status(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<HealthMonitorResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    application_of(&state, &id).await?;
    // No policy saved yet answers the defaults the first save would use, so the
    // page can offer the form that creates one instead of an error (UI-040).
    let policy =
        match application_health_monitor::Entity::find_by_id(id.clone()).one(&state.db).await? {
            Some(saved) => HealthMonitorResponse::from(saved),
            None => HealthMonitorResponse {
                failure_threshold: DEFAULT_FAILURE_THRESHOLD,
                max_restarts: DEFAULT_MAX_RESTARTS,
                interval_secs: DEFAULT_INTERVAL_SECS,
                consecutive_failures: 0,
                restarts: 0,
                limit_reached: false,
                last_status: None,
                last_checked_at: None,
                last_restarted_at: None,
            },
        };
    Ok(Json(policy))
}

/// `PUT /applications/{id}/health-monitor`: hand the application to the
/// monitor, or change its policy.
///
/// The monitor asks the endpoint the health check of the application
/// describes, whether or not Docker's own check is on, so that check must
/// name something to ask: a command check without a command is refused.
/// What was counted is kept, and the limit is armed again, so that a policy
/// which allows more restarts lets the monitor go on at once.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    put,
    path = "/applications/{id}/health-monitor",
    operation_id = "app_health_update",
    tag = "app_health",
    params(("id" = String, Path)),
    request_body = UpdateHealthMonitorRequest,
    responses((status = OK, body = HealthMonitorResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateHealthMonitorRequest>,
) -> Result<Json<HealthMonitorResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let app = application_of(&state, &id).await?;
    let saved = application_health_monitor::Entity::find_by_id(id.clone()).one(&state.db).await?;
    let policy = Policy {
        failure_threshold: body.failure_threshold.unwrap_or_else(|| {
            saved.as_ref().map_or(DEFAULT_FAILURE_THRESHOLD, |s| s.failure_threshold)
        }),
        max_restarts: body
            .max_restarts
            .unwrap_or_else(|| saved.as_ref().map_or(DEFAULT_MAX_RESTARTS, |s| s.max_restarts)),
        interval_secs: body
            .interval_secs
            .unwrap_or_else(|| saved.as_ref().map_or(DEFAULT_INTERVAL_SECS, |s| s.interval_secs)),
    };
    if let Err((field, message)) = policy.validate() {
        return Err(field_validation_error(field, message));
    }
    if app.health_check_type == EntityHealthCheckType::Cmd
        && app.health_check_command.as_deref().is_none_or(str::is_empty)
    {
        return Err(field_validation_error(
            "health_check_command",
            "the health monitor asks the command of the health check of the application, and it names none".to_owned(),
        ));
    }

    let now = OffsetDateTime::now_utc();
    let row = match saved {
        Some(saved) => {
            let mut row: application_health_monitor::ActiveModel = saved.into();
            row.failure_threshold = Set(policy.failure_threshold);
            row.max_restarts = Set(policy.max_restarts);
            row.interval_secs = Set(policy.interval_secs);
            row.limit_reached = Set(false);
            row.updated_at = Set(now);
            row.update(&state.db).await?
        }
        None => {
            application_health_monitor::ActiveModel {
                application_id: Set(id),
                failure_threshold: Set(policy.failure_threshold),
                max_restarts: Set(policy.max_restarts),
                interval_secs: Set(policy.interval_secs),
                consecutive_failures: Set(0),
                restarts: Set(0),
                limit_reached: Set(false),
                last_status: Set(None),
                last_checked_at: Set(None),
                last_restarted_at: Set(None),
                created_at: Set(now),
                updated_at: Set(now),
            }
            .insert(&state.db)
            .await?
        }
    };
    Ok(Json(row.into()))
}

/// `DELETE /applications/{id}/health-monitor`: take the application from the
/// monitor, and forget its checks.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    delete,
    path = "/applications/{id}/health-monitor",
    operation_id = "app_health_remove",
    tag = "app_health",
    params(("id" = String, Path), RemoveQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<RemoveQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    application_of(&state, &id).await?;
    policy_of(&state.db, &id).await?;
    if params.confirm != Some(true) {
        return Err(field_validation_error(
            "confirm",
            "must be true: the policy and the checks of the application are forgotten, and nothing restarts it again".to_owned(),
        ));
    }
    application_health_monitor::Entity::delete_by_id(id.clone()).exec(&state.db).await?;
    Ok(Json(serde_json::json!({"ok": true, "removed": "health_monitor"})))
}

/// `GET /applications/{id}/health-monitor/results`: the checks of the
/// application, newest first.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    get,
    path = "/applications/{id}/health-monitor/results",
    operation_id = "app_health_results",
    tag = "app_health",
    params(("id" = String, Path), ResultsQuery),
    responses((status = OK, body = Vec<HealthResultResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn results(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ResultsQuery>,
) -> Result<Json<Vec<HealthResultResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    application_of(&state, &id).await?;
    // No policy yet means no checks yet: the list is empty, not an error.
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(field_validation_error(
            "limit",
            format!("limit must be between 1 and {MAX_LIMIT}"),
        ));
    }
    let checks = application_health_result::Entity::find()
        .filter(application_health_result::Column::ApplicationId.eq(id))
        .order_by_desc(application_health_result::Column::CheckedAt)
        .limit(limit)
        .all(&state.db)
        .await?;
    Ok(Json(checks.into_iter().map(HealthResultResponse::from).collect()))
}
