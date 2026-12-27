//! Rollback management endpoints.

#![allow(missing_docs)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::{EntityTrait as _, TransactionTrait};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for rollback resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RollbackResponse {
    pub id: String,
    pub deployment_id: String,
    pub version: Option<i32>,
    pub image: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::rollback::Model> for RollbackResponse {
    fn from(m: oxploy_infra::db::entities::rollback::Model) -> Self {
        Self {
            id: m.rollback_id,
            deployment_id: m.deployment_id,
            version: m.version,
            image: m.image,
            created_at: m.created_at,
        }
    }
}

/// Query parameters for listing rollback snapshots.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListRollbacksQuery {
    #[serde(flatten)]
    #[param(ignore)]
    pub pagination: PaginationParams,
    /// Optional filter by owning application ID.
    pub application_id: Option<String>,
    /// Optional filter by source deployment ID.
    pub deployment_id: Option<String>,
}

/// List rollback snapshots, optionally filtered by `application_id` or
/// `deployment_id`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/rollbacks",
    operation_id = "rollbacks_list_rollbacks",
    tag = "rollbacks",
    params(PaginationParams, ListRollbacksQuery),
    responses((status = OK, body = PaginatedResponse<RollbackResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_rollbacks(
    auth: AuthUser,
    Query(params): Query<ListRollbacksQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<RollbackResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;

    if let Some(app_id) = params.application_id.as_deref().filter(|s| !s.trim().is_empty()) {
        super::ownership::application(&auth, &state.db, app_id, Action::Read).await?;
        let all =
            oxploy_infra::db::services::infra::find_rollbacks_by_application(&state.db, app_id)
                .await?;
        let total = all.len();
        let offset =
            (params.pagination.page.saturating_sub(1)) * (params.pagination.limit() as usize);
        let items: Vec<RollbackResponse> = all
            .into_iter()
            .skip(offset)
            .take(params.pagination.limit() as usize)
            .map(RollbackResponse::from)
            .collect();
        return Ok(Json(PaginatedResponse::new(items, &params.pagination, total)));
    }

    if let Some(dep_id) = params.deployment_id.as_deref().filter(|s| !s.trim().is_empty()) {
        super::ownership::deployment(&auth, &state.db, dep_id, Action::Read).await?;
        let all =
            oxploy_infra::db::services::infra::find_rollbacks_by_deployment(&state.db, dep_id)
                .await?;
        let total = all.len();
        let offset =
            (params.pagination.page.saturating_sub(1)) * (params.pagination.limit() as usize);
        let items: Vec<RollbackResponse> = all
            .into_iter()
            .skip(offset)
            .take(params.pagination.limit() as usize)
            .map(RollbackResponse::from)
            .collect();
        return Ok(Json(PaginatedResponse::new(items, &params.pagination, total)));
    }

    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    if !visible.unrestricted() {
        let mine = visible_rollbacks(&auth, &state.db, &visible).await?;
        let total = mine.len();
        let offset = (params.pagination.page.saturating_sub(1))
            .saturating_mul(params.pagination.limit() as usize);
        let items: Vec<RollbackResponse> = mine
            .into_iter()
            .skip(offset)
            .take(params.pagination.limit() as usize)
            .map(RollbackResponse::from)
            .collect();
        return Ok(Json(PaginatedResponse::new(items, &params.pagination, total)));
    }

    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::rollback::Entity,
    >(&state.db, params.pagination.page as u64, params.pagination.limit())
    .await?;
    let items: Vec<RollbackResponse> =
        result.data.into_iter().map(RollbackResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params.pagination, result.total as usize)))
}

async fn rollback_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<oxploy_infra::db::entities::rollback::Model, ApiError> {
    let missing = || ApiError::NotFound(format!("rollback {id} not found"));
    let row = oxploy_infra::db::services::infra::find_rollback_by_id(db, id)
        .await?
        .ok_or_else(missing)?;
    super::ownership::deployment(auth, db, &row.deployment_id, action).await.map_err(|error| {
        match error {
            ApiError::NotFound(_) => missing(),
            other => other,
        }
    })?;
    Ok(row)
}

async fn visible_rollbacks(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    visible: &super::ownership::Visible,
) -> Result<Vec<oxploy_infra::db::entities::rollback::Model>, ApiError> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    let rows = oxploy_infra::db::services::infra::find_all_rollbacks(db).await?;
    let ids: Vec<&str> = rows.iter().map(|row| row.deployment_id.as_str()).collect();
    let deployments = oxploy_infra::db::entities::deployment::Entity::find()
        .filter(oxploy_infra::db::entities::deployment::Column::DeploymentId.is_in(ids))
        .all(db)
        .await?;
    let owners = super::ownership::DeploymentOwners::load(db, &deployments).await?;
    let mine: std::collections::HashSet<&str> = deployments
        .iter()
        .filter(|row| owners.owner(row).visible(auth, visible))
        .map(|row| row.deployment_id.as_str())
        .collect();
    Ok(rows.into_iter().filter(|row| mine.contains(row.deployment_id.as_str())).collect())
}

/// Request body for creating a rollback.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateRollbackRequest {
    #[garde(length(min = 1, max = 255))]
    pub deployment_id: String,
    #[garde(skip)]
    pub version: Option<i32>,
    #[garde(length(max = 1000))]
    pub image: Option<String>,
}

/// Create a new rollback.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/rollbacks",
    operation_id = "rollbacks_create_rollback",
    tag = "rollbacks",
    request_body = CreateRollbackRequest,
    responses((status = OK, body = RollbackResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_rollback(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRollbackRequest>,
) -> Result<Json<RollbackResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    let recorded =
        oxploy_infra::db::entities::deployment::Entity::find_by_id(body.deployment_id.clone())
            .one(&state.db)
            .await?;
    if recorded.is_some() || !super::ownership::instance_wide(&auth) {
        super::ownership::deployment(&auth, &state.db, &body.deployment_id, Action::Create).await?;
    }
    let rollback = oxploy_infra::db::services::infra::create_rollback(
        &state.db,
        body.deployment_id,
        body.version,
        body.image,
        None,
    )
    .await?;

    Ok(Json(RollbackResponse::from(rollback)))
}

/// Get a rollback by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/rollbacks/{id}",
    operation_id = "rollbacks_get_rollback",
    tag = "rollbacks",
    params(("id" = String, Path)),
    responses((status = OK, body = RollbackResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_rollback(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RollbackResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let rollback = rollback_for(&auth, &state.db, &id, Action::Read).await?;
    Ok(Json(RollbackResponse::from(rollback)))
}

/// Delete a rollback by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/rollbacks/{id}",
    operation_id = "rollbacks_delete_rollback",
    tag = "rollbacks",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_rollback(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    rollback_for(&auth, &state.db, &id, Action::Delete).await?;
    let tx = state.db.begin().await?;
    oxploy_infra::db::services::infra::clear_deployment_rollback_ref(&tx, &id).await?;
    let res = oxploy_infra::db::services::infra::delete_rollback_in(&tx, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("rollback {id} not found")));
    }
    tx.commit().await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Restore a rollback by ID.
///
/// Looks up the rollback record, validates that it has image information and
/// an owning application, then queues a real rollback deployment that deploys
/// the recorded image and config with no rebuild (APP-009, P05.S07).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/rollbacks/{id}/restore",
    operation_id = "rollbacks_restore_rollback",
    tag = "rollbacks",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn restore_rollback(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;

    let rollback = rollback_for(&auth, &state.db, &id, Action::Execute).await?;

    let image = rollback
        .image
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            ApiError::BadRequest(format!("rollback {id} has no associated image; cannot restore"))
        })?
        .to_owned();

    // Resolve owning application from the recorded full_context, falling back
    // to the source deployment row for manually created rollback records.
    let application_id = if let Some(ref raw_ctx) = rollback.full_context {
        serde_json::from_value::<oxploy_domain::rollback::RollbackContext>(raw_ctx.clone())
            .ok()
            .map(|ctx| ctx.application_id)
    } else {
        None
    };
    let application_id = match application_id {
        Some(app_id) => app_id,
        None => oxploy_infra::db::services::core::find_deployment_by_id(
            &state.db,
            &rollback.deployment_id,
        )
        .await?
        .and_then(|dep| dep.application_id)
        .ok_or_else(|| {
            ApiError::BadRequest(format!(
                "rollback {id} is not linked to an application; cannot restore"
            ))
        })?,
    };

    let app =
        super::ownership::application(&auth, &state.db, &application_id, Action::Execute).await?;

    let title = format!(
        "Rollback to v{} (image: {})",
        rollback.version.map_or_else(|| "?".to_string(), |v| v.to_string()),
        image,
    );
    let log_path = format!(
        "{}/deployments/{}/log",
        state.config.data_dir.trim_end_matches('/'),
        app.application_id
    );

    let enqueued = crate::routers::application::enqueue_application_deploy_titled(
        &state,
        &app,
        crate::routers::application::DeployStart {
            title: title.clone(),
            log_path,
            actor: crate::routers::actor_of(&auth),
            mark_running: true,
            rollback_id: Some(id.clone()),
        },
    )
    .await?;

    tracing::info!(
        rollback_id = %id,
        application_id = %app.application_id,
        deployment_id = %enqueued.deployment_id,
        job_id = %enqueued.first_job_id(),
        image = %image,
        title = %title,
        "rollback restore: deployment job queued"
    );

    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::json!({
            "status": "queued",
            "rollback_id": id,
            "deployment_id": enqueued.deployment_id,
            "job_id": enqueued.first_job_id(),
            "job_ids": enqueued.job_ids,
            "image": image,
            "message": "Rollback deployment queued to restore the recorded image and config without rebuilding.",
        })),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---------------------------------------------------------------------------
    // RollbackResponse (Serialize)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_rollback_response_serialize_full() {
        let resp = RollbackResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            deployment_id: "01JZZ0000000000000000001".into(),
            version: Some(3),
            image: Some("myapp:sha-abc123".into()),
            created_at: "2025-06-15T10:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize RollbackResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["deployment_id"], "01JZZ0000000000000000001");
        assert_eq!(json["version"], 3);
        assert_eq!(json["image"], "myapp:sha-abc123");
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
    }

    #[test]
    fn test_rollback_response_serialize_optionals_none() {
        let resp = RollbackResponse {
            id: "01J0000000000000000000001".into(),
            deployment_id: "01JZZ0000000000000000002".into(),
            version: None,
            image: None,
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["version"], serde_json::Value::Null);
        assert_eq!(json["image"], serde_json::Value::Null);
    }

    #[test]
    fn test_rollback_response_serialize_negative_version() {
        let resp = RollbackResponse {
            id: "01J0000000000000000000003".into(),
            deployment_id: "01JZZ0000000000000000004".into(),
            version: Some(-1),
            image: Some("myapp:latest".into()),
            created_at: "2025-03-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["version"], -1);
    }

    #[test]
    fn test_rollback_response_serialize_zero_version() {
        let resp = RollbackResponse {
            id: "01J0000000000000000000005".into(),
            deployment_id: "01JZZ0000000000000000006".into(),
            version: Some(0),
            image: None,
            created_at: "2025-04-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["version"], 0);
    }

    // ---------------------------------------------------------------------------
    // CreateRollbackRequest (Deserialize + Validate)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_create_rollback_request_deserialize_minimal() {
        let raw = r#"{"deployment_id":"deploy-123"}"#;
        let req: CreateRollbackRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.deployment_id, "deploy-123");
        assert!(req.version.is_none());
        assert!(req.image.is_none());
    }

    #[test]
    fn test_create_rollback_request_deserialize_all_fields() {
        let raw = r#"{"deployment_id":"deploy-456","version":5,"image":"myapp:v1.0.0"}"#;
        let req: CreateRollbackRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.deployment_id, "deploy-456");
        assert_eq!(req.version, Some(5));
        assert_eq!(req.image.as_deref(), Some("myapp:v1.0.0"));
    }

    #[test]
    fn test_create_rollback_request_deserialize_null_optionals() {
        let raw = r#"{"deployment_id":"deploy-789","version":null,"image":null}"#;
        let req: CreateRollbackRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.deployment_id, "deploy-789");
        assert!(req.version.is_none());
        assert!(req.image.is_none());
    }

    #[test]
    fn test_create_rollback_request_deserialize_zero_version() {
        let raw = r#"{"deployment_id":"deploy-000","version":0}"#;
        let req: CreateRollbackRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.version, Some(0));
    }

    #[test]
    fn test_create_rollback_request_validate_valid() {
        let req = CreateRollbackRequest {
            deployment_id: "valid-deploy-id".into(),
            version: Some(1),
            image: Some("myapp:sha-abc".into()),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_rollback_request_validate_empty_deployment_id() {
        let req =
            CreateRollbackRequest { deployment_id: String::new(), version: None, image: None };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_rollback_request_validate_deployment_id_too_long() {
        let req =
            CreateRollbackRequest { deployment_id: "a".repeat(256), version: None, image: None };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_rollback_request_validate_image_too_long() {
        let req = CreateRollbackRequest {
            deployment_id: "valid-id".into(),
            version: None,
            image: Some("x".repeat(1001)),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_rollback_request_validate_image_max_length() {
        let req = CreateRollbackRequest {
            deployment_id: "valid-id".into(),
            version: None,
            image: Some("x".repeat(1000)),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_rollback_request_validate_no_optionals_ok() {
        let req = CreateRollbackRequest {
            deployment_id: "deploy-only".into(),
            version: None,
            image: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_rollback_request_deserialize_extra_fields_rejected() {
        let raw = r#"{"deployment_id":"d1","version":2,"image":"img:tag","unexpected":"data"}"#;
        assert!(serde_json::from_str::<CreateRollbackRequest>(raw).is_err());
    }

    #[test]
    fn test_create_rollback_request_deserialize_missing_deployment_id_rejects() {
        let raw = r#"{"version":1}"#;
        let result: Result<CreateRollbackRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }
}
