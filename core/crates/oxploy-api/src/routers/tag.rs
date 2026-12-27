//! Tag management endpoints.
//!
//! Maps to: dokploy/packages/server/src/routes/tag.ts

#![allow(missing_docs)]
use axum::Json;
use axum::extract::{Path, Query, State};
use garde::Validate;
use serde::Deserialize;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use oxploy_domain::permissions::{Action, ResourceType};

/// Response for tag resources.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct TagResponse {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub organization_id: String,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::tag::Model> for TagResponse {
    fn from(m: oxploy_infra::db::entities::tag::Model) -> Self {
        Self {
            id: m.tag_id,
            name: m.name,
            color: m.color,
            organization_id: m.organization_id,
            created_at: m.created_at,
        }
    }
}

/// List all tags, optionally filtered by organization.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/tags",
    operation_id = "tag_list_tags",
    tag = "tag",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<TagResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_tags(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<TagResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    if let Some(org) = auth.organization_id() {
        let mine: Vec<_> = oxploy_infra::db::services::infra::find_all_tags(&state.db)
            .await?
            .into_iter()
            .filter(|tag| tag.organization_id == org)
            .map(TagResponse::from)
            .collect();
        let total = mine.len();
        return Ok(Json(PaginatedResponse::from_slice(mine, &params, total)));
    }
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::tag::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<TagResponse> = result.data.into_iter().map(TagResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a tag.
async fn tag_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
) -> Result<oxploy_infra::db::entities::tag::Model, ApiError> {
    let tag = oxploy_infra::db::services::infra::find_tag_by_id(db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("tag {id} not found")))?;
    auth.require_org_match(&tag.organization_id, &format!("tag {id}"))?;
    Ok(tag)
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateTagRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(length(max = 7))]
    pub color: Option<String>,
    #[garde(skip)]
    pub organization_id: String,
}

/// Create a new tag.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/tags",
    operation_id = "tag_create_tag",
    tag = "tag",
    request_body = CreateTagRequest,
    responses((status = OK, body = TagResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_tag(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateTagRequest>,
) -> Result<Json<TagResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    body.validate()?;
    let organization_id =
        crate::tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;
    let created = oxploy_infra::db::services::infra::create_tag(
        &state.db,
        body.name,
        body.color,
        organization_id,
    )
    .await?;
    Ok(Json(TagResponse::from(created)))
}

/// Delete a tag by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/tags/{id}",
    operation_id = "tag_delete_tag",
    tag = "tag",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_tag(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    tag_for(&auth, &state.db, &id).await?;
    let res = oxploy_infra::db::services::infra::delete_tag(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("tag {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true, "id": id})))
}

/// Get a tag by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/tags/{id}",
    operation_id = "tag_get_tag",
    tag = "tag",
    params(("id" = String, Path)),
    responses((status = OK, body = TagResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_tag(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TagResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let tag = tag_for(&auth, &state.db, &id).await?;
    Ok(Json(TagResponse::from(tag)))
}

/// Request body for renaming / recoloring a tag.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateTagRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(max = 7))]
    pub color: Option<String>,
}

/// Rename a tag (proxy-domains task 10).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/tags/{id}",
    operation_id = "tag_update_tag",
    tag = "tag",
    params(("id" = String, Path)),
    request_body = UpdateTagRequest,
    responses((status = OK, body = TagResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_tag(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateTagRequest>,
) -> Result<Json<TagResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    let existing = tag_for(&auth, &state.db, &id).await?;

    use sea_orm::ActiveModelTrait as _;
    let mut active: oxploy_infra::db::entities::tag::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = sea_orm::Set(name);
    }
    if let Some(color) = body.color {
        active.color = sea_orm::Set(crate::routers::proxy_sync::non_empty(color));
    }
    let updated = active.update(&state.db).await?;
    Ok(Json(TagResponse::from(updated)))
}

/// Request body for bulk-assigning a tag to projects.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct BulkAssignTagRequest {
    pub project_ids: Vec<String>,
}

/// Assign a tag to many projects at once (proxy-domains task 10).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/tags/{id}/bulk-assign",
    operation_id = "tag_bulk_assign_tag",
    tag = "tag",
    params(("id" = String, Path)),
    request_body = BulkAssignTagRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn bulk_assign_tag(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<BulkAssignTagRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    if body.project_ids.is_empty() {
        return Err(ApiError::BadRequest("projectIds cannot be empty".into()));
    }
    tag_for(&auth, &state.db, &id).await?;
    for project_id in &body.project_ids {
        super::ownership::project(&auth, &state.db, project_id).await?;
    }
    let mut assigned = Vec::new();
    let mut failed = Vec::new();
    for project_id in &body.project_ids {
        match oxploy_infra::db::services::infra::assign_tag_to_project(
            &state.db,
            project_id.clone(),
            id.clone(),
        )
        .await
        {
            Ok(_) => assigned.push(project_id.clone()),
            Err(e) => {
                tracing::warn!(project_id, tag_id = %id, error = %e, "bulk assign failed");
                failed.push(project_id.clone());
            }
        }
    }
    Ok(Json(serde_json::json!({
        "status": "ok",
        "tag_id": id,
        "assigned": assigned,
        "failed": failed,
    })))
}

/// Request body for assigning a tag to a project.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AssignTagRequest {
    pub project_id: String,
}

/// Assign a tag to a project.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/tags/{id}/assign",
    operation_id = "tag_assign_tag",
    tag = "tag",
    params(("id" = String, Path)),
    request_body = AssignTagRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn assign_tag(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<AssignTagRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let project_id = body.project_id;
    tag_for(&auth, &state.db, &id).await?;
    super::ownership::project(&auth, &state.db, &project_id).await?;
    oxploy_infra::db::services::infra::assign_tag_to_project(
        &state.db,
        project_id.clone(),
        id.clone(),
    )
    .await?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "tag_id": id,
        "project_id": project_id,
    })))
}

/// Request body for unassigning a tag from a project.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UnassignTagRequest {
    pub project_id: String,
}

/// Unassign a tag from a project.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/tags/{id}/unassign",
    operation_id = "tag_unassign_tag",
    tag = "tag",
    params(("id" = String, Path)),
    request_body = UnassignTagRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn unassign_tag(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UnassignTagRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let project_id = body.project_id;
    tag_for(&auth, &state.db, &id).await?;
    super::ownership::project(&auth, &state.db, &project_id).await?;
    oxploy_infra::db::services::infra::unassign_tag_from_project(&state.db, &project_id, &id)
        .await?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "tag_id": id,
        "project_id": project_id,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---------------------------------------------------------------------------
    // TagResponse (Serialize)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_tag_response_serialize_full() {
        let resp = TagResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            name: "production".into(),
            color: Some("#FF0000".into()),
            organization_id: "01JZZ0000000000000000001".into(),
            created_at: "2025-06-15T10:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize TagResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["name"], "production");
        assert_eq!(json["color"], "#FF0000");
        assert_eq!(json["organization_id"], "01JZZ0000000000000000001");
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
    }

    #[test]
    fn test_tag_response_serialize_color_none() {
        let resp = TagResponse {
            id: "01J0000000000000000000001".into(),
            name: "staging".into(),
            color: None,
            organization_id: "01JZZ0000000000000000002".into(),
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["color"], serde_json::Value::Null);
    }

    #[test]
    fn test_tag_response_serialize_empty_color() {
        let resp = TagResponse {
            id: "01J0000000000000000000003".into(),
            name: "dev".into(),
            color: Some(String::new()),
            organization_id: "01JZZ0000000000000000004".into(),
            created_at: "2025-03-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["color"], "");
    }

    // ---------------------------------------------------------------------------
    // CreateTagRequest (Deserialize + Validate)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_create_tag_request_deserialize_minimal() {
        let raw = r#"{"name":"mytag","organization_id":"org-123"}"#;
        let req: CreateTagRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "mytag");
        assert!(req.color.is_none());
        assert_eq!(req.organization_id, "org-123");
    }

    #[test]
    fn test_create_tag_request_deserialize_with_color() {
        let raw = r##"{"name":"urgent","color":"#FF0000","organization_id":"org-456"}"##;
        let req: CreateTagRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "urgent");
        assert_eq!(req.color.as_deref(), Some("#FF0000"));
    }

    #[test]
    fn test_create_tag_request_deserialize_null_color() {
        let raw = r#"{"name":"plain","color":null,"organization_id":"org-789"}"#;
        let req: CreateTagRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.color.is_none());
    }

    #[test]
    fn test_create_tag_request_validate_valid() {
        let req = CreateTagRequest {
            name: "production".into(),
            color: Some("#00FF00".into()),
            organization_id: "org-1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_tag_request_validate_empty_name() {
        let req =
            CreateTagRequest { name: String::new(), color: None, organization_id: "org-1".into() };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_tag_request_validate_name_too_long() {
        let req = CreateTagRequest {
            name: "a".repeat(256),
            color: None,
            organization_id: "org-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_tag_request_validate_name_max_length() {
        let req = CreateTagRequest {
            name: "a".repeat(255),
            color: None,
            organization_id: "org-1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_tag_request_validate_color_too_long() {
        let req = CreateTagRequest {
            name: "tag".into(),
            color: Some("12345678".into()), // 8 chars, max is 7
            organization_id: "org-1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_tag_request_validate_color_max_length() {
        let req = CreateTagRequest {
            name: "tag".into(),
            color: Some("1234567".into()), // 7 chars, exactly at max
            organization_id: "org-1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_tag_request_validate_no_color_ok() {
        let req = CreateTagRequest {
            name: "nocolor".into(),
            color: None,
            organization_id: "org-1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_tag_request_deserialize_extra_fields_rejected() {
        let raw =
            r##"{"name":"extra","color":"#000","organization_id":"org-1","unexpected":true}"##;
        assert!(serde_json::from_str::<CreateTagRequest>(raw).is_err());
    }

    // ---------------------------------------------------------------------------
    // AssignTagRequest (Deserialize)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_assign_tag_request_deserialize() {
        let raw = r#"{"project_id":"proj-abc"}"#;
        let req: AssignTagRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.project_id, "proj-abc");
    }

    #[test]
    fn test_assign_tag_request_deserialize_empty_project_id() {
        let raw = r#"{"project_id":""}"#;
        let req: AssignTagRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.project_id, "");
    }

    #[test]
    fn test_assign_tag_request_deserialize_extra_fields_rejected() {
        let raw = r#"{"project_id":"p1","tag_name":"ignored"}"#;
        assert!(serde_json::from_str::<AssignTagRequest>(raw).is_err());
    }

    #[test]
    fn test_assign_tag_request_deserialize_missing_project_id_rejects() {
        let raw = r#"{}"#;
        let result: Result<AssignTagRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }

    // ---------------------------------------------------------------------------
    // UnassignTagRequest (Deserialize)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_unassign_tag_request_deserialize() {
        let raw = r#"{"project_id":"proj-xyz"}"#;
        let req: UnassignTagRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.project_id, "proj-xyz");
    }

    #[test]
    fn test_unassign_tag_request_deserialize_empty_project_id() {
        let raw = r#"{"project_id":""}"#;
        let req: UnassignTagRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.project_id, "");
    }

    #[test]
    fn test_unassign_tag_request_deserialize_extra_fields_rejected() {
        let raw = r#"{"project_id":"p2","force":true}"#;
        assert!(serde_json::from_str::<UnassignTagRequest>(raw).is_err());
    }

    #[test]
    fn test_unassign_tag_request_deserialize_missing_project_id_rejects() {
        let raw = r#"{}"#;
        let result: Result<UnassignTagRequest, _> = serde_json::from_str(raw);
        assert!(result.is_err());
    }
}
