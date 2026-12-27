//! Audit log management endpoints.
//!
//! List, get and export over the `audit_log` table. Built from Oxploy's
//! own design (decision D-12): the row shape follows the Apache-licensed
//! `dokploy/packages/server/src/db/schema/audit-log.ts` (credited in
//! NOTICE, cited on the entity), the filters and pagination follow our
//! REST rules (decision D-17), and entries are written by
//! `record_auth_audit` plus the cloud audit middleware.

#![allow(missing_docs)]

use axum::{
    Json,
    extract::{Path, Query, State},
};
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::PaginatedResponse;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};
use tracing::instrument;

/// Response for a single audit log entry.
#[derive(Debug, Default, Serialize, utoipa::ToSchema)]
pub struct AuditLogResponse {
    pub id: String,
    pub organization_id: Option<String>,
    pub user_id: Option<String>,
    pub user_email: String,
    pub user_role: String,
    pub action: String,
    pub resource_type: String,
    pub resource_id: Option<String>,
    pub resource_name: Option<String>,
    pub metadata: Option<String>,
    pub created_at: String,
    /// `success`, `denied` or `failed`; `null` on entries older than outcomes.
    pub outcome: Option<String>,
    pub status_code: Option<i32>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    /// `session`, `api_key`, `service_user`, `impersonation`, or how a sign-in was tried.
    pub auth_method: Option<String>,
    pub api_key_id: Option<String>,
    pub api_key_name: Option<String>,
    /// The administrator acting as `user_id`.
    pub impersonator_id: Option<String>,
    /// `[{"field", "old", "new"}]`, with secrets replaced.
    #[schema(value_type = Option<Vec<Object>>)]
    pub changes: Option<serde_json::Value>,
}

impl From<oxploy_infra::db::entities::audit_log::Model> for AuditLogResponse {
    fn from(m: oxploy_infra::db::entities::audit_log::Model) -> Self {
        Self {
            id: m.id,
            organization_id: m.organization_id,
            user_id: m.user_id,
            user_email: m.user_email,
            user_role: m.user_role,
            action: m.action,
            resource_type: m.resource_type,
            resource_id: m.resource_id,
            resource_name: m.resource_name,
            metadata: m.metadata,
            created_at: m.created_at.to_string(),
            outcome: m.outcome,
            status_code: m.status_code,
            ip_address: m.ip_address,
            user_agent: m.user_agent,
            auth_method: m.auth_method,
            api_key_id: m.api_key_id,
            api_key_name: m.api_key_name,
            impersonator_id: m.impersonator_id,
            changes: m.changes,
        }
    }
}

/// Query parameters for listing audit logs.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct AuditLogQuery {
    /// Page number (1-based).
    #[serde(default)]
    pub page: Option<usize>,
    /// Items per page.
    #[serde(default)]
    pub per_page: Option<usize>,
    /// Filter by user ID.
    pub user_id: Option<String>,
    /// Filter by action (e.g. "create", "update", "delete").
    pub action: Option<String>,
    /// Filter by resource type (e.g. "application", "server").
    pub resource_type: Option<String>,
    /// Filter entries created on or after this ISO-8601 date.
    pub from_date: Option<String>,
    /// Filter entries created on or before this ISO-8601 date.
    pub to_date: Option<String>,
    /// Filter by outcome (`success`, `denied`, `failed`).
    pub outcome: Option<String>,
    /// Filter by resource ID.
    pub resource_id: Option<String>,
    /// Filter by client address.
    pub ip_address: Option<String>,
    /// Filter by how the caller signed in.
    pub auth_method: Option<String>,
}

fn filtered(
    auth: &AuthUser,
    query: &AuditLogQuery,
) -> sea_orm::Select<oxploy_infra::db::entities::audit_log::Entity> {
    use oxploy_infra::db::entities::audit_log::Column;
    let mut find = visible_logs(auth);
    for (column, value) in [
        (Column::Action, &query.action),
        (Column::ResourceType, &query.resource_type),
        (Column::Outcome, &query.outcome),
        (Column::ResourceId, &query.resource_id),
        (Column::IpAddress, &query.ip_address),
        (Column::AuthMethod, &query.auth_method),
    ] {
        if let Some(value) = value.as_deref().filter(|value| !value.is_empty()) {
            find = find.filter(column.eq(value));
        }
    }
    if let Some(actor) = query.user_id.as_deref().filter(|value| !value.is_empty()) {
        find = find.filter(
            sea_orm::Condition::any()
                .add(Column::UserId.eq(actor))
                .add(Column::UserEmail.eq(actor))
                .add(Column::ImpersonatorId.eq(actor))
                .add(Column::ApiKeyId.eq(actor)),
        );
    }
    if let Some(from) = &query.from_date
        && let Ok(from) = chrono::DateTime::parse_from_rfc3339(from)
    {
        find = find.filter(Column::CreatedAt.gte(from.naive_utc()));
    }
    if let Some(to) = &query.to_date
        && let Ok(to) = chrono::DateTime::parse_from_rfc3339(to)
    {
        find = find.filter(Column::CreatedAt.lte(to.naive_utc()));
    }
    find.order_by_desc(Column::CreatedAt)
}

fn shown(auth: &AuthUser, row: oxploy_infra::db::entities::audit_log::Model) -> AuditLogResponse {
    let mut response = AuditLogResponse::from(row);
    if !auth.is_admin() {
        response.changes = None;
        response.ip_address = None;
        response.user_agent = None;
    }
    response
}

fn visible_logs(auth: &AuthUser) -> sea_orm::Select<oxploy_infra::db::entities::audit_log::Entity> {
    use oxploy_infra::db::entities::audit_log;

    let all = audit_log::Entity::find();
    match auth.organization_id() {
        Some(org) if !auth.is_platform_admin() => {
            all.filter(audit_log::Column::OrganizationId.eq(org))
        }
        Some(_) => all,
        None if auth.is_platform_admin() => all,
        None => all.filter(audit_log::Column::Id.is_in(Vec::<String>::new())),
    }
}

/// List audit logs with pagination and optional filters.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/audit-logs",
    operation_id = "audit_log_list_audit_logs",
    tag = "audit_log",
    params(AuditLogQuery),
    responses((status = OK, body = PaginatedResponse<AuditLogResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_audit_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<AuditLogQuery>,
) -> Result<Json<PaginatedResponse<AuditLogResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::AuditLog)?;

    let page = query.page.unwrap_or(1).clamp(1, crate::pagination::MAX_PAGE);
    let per_page = query.per_page.unwrap_or(20).clamp(1, 200);

    let find = filtered(&auth, &query);

    let total = find
        .clone()
        .count(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count audit logs: {e}")))?;

    let offset = page.saturating_sub(1) * per_page;
    let data = find
        .offset(offset as u64)
        .limit(per_page as u64)
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list audit logs: {e}")))?;

    let items: Vec<AuditLogResponse> = data.into_iter().map(|row| shown(&auth, row)).collect();
    let total_pages = total.div_ceil(per_page as u64) as usize;

    Ok(Json(PaginatedResponse { data: items, page, per_page, total: total as usize, total_pages }))
}

/// Get a single audit log entry by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/audit-logs/{id}",
    operation_id = "audit_log_get_audit_log",
    tag = "audit_log",
    params(("id" = String, Path)),
    responses((status = OK, body = AuditLogResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_audit_log(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AuditLogResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::AuditLog)?;

    let log = visible_logs(&auth)
        .filter(oxploy_infra::db::entities::audit_log::Column::Id.eq(&id))
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to get audit log: {e}")))?
        .ok_or_else(|| ApiError::NotFound(format!("audit log {id} not found")))?;

    Ok(Json(shown(&auth, log)))
}

/// Export audit logs as a JSON array.
///
/// Admin only. No pagination -- all matching entries are returned.
/// Respects the same filter parameters as [`list_audit_logs`].
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/audit-logs/export",
    operation_id = "audit_log_export_audit_logs",
    tag = "audit_log",
    params(AuditLogQuery),
    responses((status = OK, body = Vec<AuditLogResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn export_audit_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<AuditLogQuery>,
) -> Result<Json<Vec<AuditLogResponse>>, ApiError> {
    auth.require_admin()?;

    let find = filtered(&auth, &query);

    let data = find
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to export audit logs: {e}")))?;

    Ok(Json(data.into_iter().map(AuditLogResponse::from).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- AuditLogResponse (Serialize) ----

    #[test]
    fn test_audit_log_response_serialize_full() {
        let resp = AuditLogResponse {
            id: "audit-001".into(),
            organization_id: Some("org-1".into()),
            user_id: Some("user-42".into()),
            user_email: "admin@example.com".into(),
            user_role: "admin".into(),
            action: "create".into(),
            resource_type: "application".into(),
            resource_id: Some("app-99".into()),
            resource_name: Some("my-app".into()),
            metadata: Some(r#"{"image":"nginx:latest"}"#.into()),
            created_at: "2025-06-15T10:00:00Z".into(),
            ..AuditLogResponse::default()
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["id"], "audit-001");
        assert_eq!(json["organization_id"], "org-1");
        assert_eq!(json["user_id"], "user-42");
        assert_eq!(json["user_email"], "admin@example.com");
        assert_eq!(json["user_role"], "admin");
        assert_eq!(json["action"], "create");
        assert_eq!(json["resource_type"], "application");
        assert_eq!(json["resource_id"], "app-99");
        assert_eq!(json["resource_name"], "my-app");
        assert_eq!(json["metadata"], r#"{"image":"nginx:latest"}"#);
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
    }

    #[test]
    fn test_audit_log_response_serialize_minimal() {
        let resp = AuditLogResponse {
            id: "audit-002".into(),
            organization_id: None,
            user_id: None,
            user_email: "system@internal".into(),
            user_role: "system".into(),
            action: "delete".into(),
            resource_type: "server".into(),
            resource_id: None,
            resource_name: None,
            metadata: None,
            created_at: "2025-01-01T00:00:00Z".into(),
            ..AuditLogResponse::default()
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["organization_id"], serde_json::Value::Null);
        assert_eq!(json["user_id"], serde_json::Value::Null);
        assert_eq!(json["resource_id"], serde_json::Value::Null);
        assert_eq!(json["resource_name"], serde_json::Value::Null);
        assert_eq!(json["metadata"], serde_json::Value::Null);
    }

    #[test]
    fn test_audit_log_response_serialize_all_actions() {
        for action in &["create", "update", "delete", "read", "deploy"] {
            let resp = AuditLogResponse {
                id: "audit-003".into(),
                organization_id: None,
                user_id: None,
                user_email: "user@example.com".into(),
                user_role: "member".into(),
                action: (*action).to_owned(),
                resource_type: "application".into(),
                resource_id: None,
                resource_name: None,
                metadata: None,
                created_at: "2025-06-15T10:00:00Z".into(),
                ..AuditLogResponse::default()
            };
            let json = serde_json::to_value(&resp).expect("serialize");
            assert_eq!(json["action"], *action);
        }
    }

    #[test]
    fn test_audit_log_response_serialize_empty_metadata_string() {
        let resp = AuditLogResponse {
            id: "audit-004".into(),
            organization_id: None,
            user_id: None,
            user_email: "user@example.com".into(),
            user_role: "member".into(),
            action: "update".into(),
            resource_type: "server".into(),
            resource_id: Some("srv-1".into()),
            resource_name: Some("prod-server".into()),
            metadata: Some(String::new()),
            created_at: "2025-06-15T10:00:00Z".into(),
            ..AuditLogResponse::default()
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["metadata"], "");
    }

    // ---- AuditLogQuery (Deserialize) ----

    #[test]
    fn test_audit_log_query_deserialize_empty() {
        let raw = r#"{}"#;
        let query: AuditLogQuery = serde_json::from_str(raw).expect("deserialize");
        assert!(query.page.is_none());
        assert!(query.per_page.is_none());
        assert!(query.user_id.is_none());
        assert!(query.action.is_none());
        assert!(query.resource_type.is_none());
        assert!(query.from_date.is_none());
        assert!(query.to_date.is_none());
    }

    #[test]
    fn test_audit_log_query_deserialize_all_fields() {
        let raw = r#"{
            "page": 3,
            "per_page": 50,
            "user_id": "user-42",
            "action": "delete",
            "resource_type": "application",
            "from_date": "2025-01-01T00:00:00Z",
            "to_date": "2025-12-31T23:59:59Z"
        }"#;
        let query: AuditLogQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(query.page, Some(3));
        assert_eq!(query.per_page, Some(50));
        assert_eq!(query.user_id.as_deref(), Some("user-42"));
        assert_eq!(query.action.as_deref(), Some("delete"));
        assert_eq!(query.resource_type.as_deref(), Some("application"));
        assert_eq!(query.from_date.as_deref(), Some("2025-01-01T00:00:00Z"));
        assert_eq!(query.to_date.as_deref(), Some("2025-12-31T23:59:59Z"));
    }

    #[test]
    fn test_audit_log_query_deserialize_page_only() {
        let raw = r#"{"page": 5}"#;
        let query: AuditLogQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(query.page, Some(5));
        assert!(query.per_page.is_none());
    }

    #[test]
    fn test_audit_log_query_deserialize_per_page_only() {
        let raw = r#"{"per_page": 100}"#;
        let query: AuditLogQuery = serde_json::from_str(raw).expect("deserialize");
        assert!(query.page.is_none());
        assert_eq!(query.per_page, Some(100));
    }

    #[test]
    fn test_audit_log_query_deserialize_filter_by_user() {
        let raw = r#"{"user_id":"user-123"}"#;
        let query: AuditLogQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(query.user_id.as_deref(), Some("user-123"));
        assert!(query.action.is_none());
        assert!(query.resource_type.is_none());
    }

    #[test]
    fn test_audit_log_query_deserialize_filter_by_action() {
        let raw = r#"{"action":"create"}"#;
        let query: AuditLogQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(query.action.as_deref(), Some("create"));
        assert!(query.user_id.is_none());
    }

    #[test]
    fn test_audit_log_query_deserialize_filter_by_resource_type() {
        let raw = r#"{"resource_type":"server"}"#;
        let query: AuditLogQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(query.resource_type.as_deref(), Some("server"));
    }

    #[test]
    fn test_audit_log_query_deserialize_date_range() {
        let raw = r#"{"from_date":"2025-06-01T00:00:00Z","to_date":"2025-06-30T23:59:59Z"}"#;
        let query: AuditLogQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(query.from_date.as_deref(), Some("2025-06-01T00:00:00Z"));
        assert_eq!(query.to_date.as_deref(), Some("2025-06-30T23:59:59Z"));
    }

    #[test]
    fn test_audit_log_query_deserialize_combined_filters() {
        let raw = r#"{"user_id":"user-1","action":"update","resource_type":"compose"}"#;
        let query: AuditLogQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(query.user_id.as_deref(), Some("user-1"));
        assert_eq!(query.action.as_deref(), Some("update"));
        assert_eq!(query.resource_type.as_deref(), Some("compose"));
        assert!(query.page.is_none());
        assert!(query.per_page.is_none());
    }
}
