//! Audit log management endpoints.
//!
//! Maps to: dokploy/packages/server/src/routes/auditLog.ts

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{extract::{Path, Query, State}, Json};
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, QuerySelect};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::PaginatedResponse;
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

/// Response for a single audit log entry.
#[derive(Debug, Serialize)]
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
        }
    }
}

/// Query parameters for listing audit logs.
#[derive(Debug, Deserialize)]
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
}

/// List audit logs with pagination and optional filters.
pub async fn list_audit_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<AuditLogQuery>,
) -> Result<Json<PaginatedResponse<AuditLogResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::AuditLog)?;

    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(20).clamp(1, 200);

    let mut find = oxploy_infra::db::entities::audit_log::Entity::find();

    if let Some(ref user_id) = query.user_id {
        find = find.filter(
            oxploy_infra::db::entities::audit_log::Column::UserId.eq(user_id),
        );
    }
    if let Some(ref action) = query.action {
        find = find.filter(
            oxploy_infra::db::entities::audit_log::Column::Action.eq(action),
        );
    }
    if let Some(ref resource_type) = query.resource_type {
        find = find.filter(
            oxploy_infra::db::entities::audit_log::Column::ResourceType.eq(resource_type),
        );
    }
    if let Some(ref from_date) = query.from_date {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(from_date) {
            find = find.filter(
                oxploy_infra::db::entities::audit_log::Column::CreatedAt.gte(dt.naive_utc()),
            );
        }
    }
    if let Some(ref to_date) = query.to_date {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(to_date) {
            find = find.filter(
                oxploy_infra::db::entities::audit_log::Column::CreatedAt.lte(dt.naive_utc()),
            );
        }
    }

    // Most recent first.
    find = find.order_by_desc(oxploy_infra::db::entities::audit_log::Column::CreatedAt);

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

    let items: Vec<AuditLogResponse> = data.into_iter().map(AuditLogResponse::from).collect();
    let total_pages = total.div_ceil(per_page as u64) as usize;

    Ok(Json(PaginatedResponse {
        data: items,
        page,
        per_page,
        total: total as usize,
        total_pages,
    }))
}

/// Get a single audit log entry by ID.
pub async fn get_audit_log(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AuditLogResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::AuditLog)?;

    let log = oxploy_infra::db::entities::audit_log::Entity::find_by_id(&id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to get audit log: {e}")))?
        .ok_or_else(|| ApiError::NotFound(format!("audit log {id} not found")))?;

    Ok(Json(AuditLogResponse::from(log)))
}

/// Export audit logs as a JSON array.
///
/// Admin only. No pagination -- all matching entries are returned.
/// Respects the same filter parameters as [`list_audit_logs`].
pub async fn export_audit_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<AuditLogQuery>,
) -> Result<Json<Vec<AuditLogResponse>>, ApiError> {
    auth.require_admin()?;

    let mut find = oxploy_infra::db::entities::audit_log::Entity::find();

    if let Some(ref user_id) = query.user_id {
        find = find.filter(
            oxploy_infra::db::entities::audit_log::Column::UserId.eq(user_id),
        );
    }
    if let Some(ref action) = query.action {
        find = find.filter(
            oxploy_infra::db::entities::audit_log::Column::Action.eq(action),
        );
    }
    if let Some(ref resource_type) = query.resource_type {
        find = find.filter(
            oxploy_infra::db::entities::audit_log::Column::ResourceType.eq(resource_type),
        );
    }
    if let Some(ref from_date) = query.from_date {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(from_date) {
            find = find.filter(
                oxploy_infra::db::entities::audit_log::Column::CreatedAt.gte(dt.naive_utc()),
            );
        }
    }
    if let Some(ref to_date) = query.to_date {
        if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(to_date) {
            find = find.filter(
                oxploy_infra::db::entities::audit_log::Column::CreatedAt.lte(dt.naive_utc()),
            );
        }
    }

    // Most recent first.
    find = find.order_by_desc(oxploy_infra::db::entities::audit_log::Column::CreatedAt);

    let data = find
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to export audit logs: {e}")))?;

    Ok(Json(data.into_iter().map(AuditLogResponse::from).collect()))
}
