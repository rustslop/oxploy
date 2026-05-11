//! Tag management endpoints.
//!
//! Maps to: dokploy/packages/server/src/routes/tag.ts

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Deserialize;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for tag resources.
#[derive(Debug, serde::Serialize)]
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

/// Query parameters for listing tags.
#[derive(Debug, Deserialize)]
pub struct ListTagsQuery {
    pub organization_id: Option<String>,
}

/// List all tags, optionally filtered by organization.
#[instrument(skip(state))]
pub async fn list_tags(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<ListTagsQuery>,
) -> Result<Json<Vec<TagResponse>>, ApiError> {
    let tags = if let Some(org_id) = &params.organization_id {
        oxploy_infra::db::services::infra::find_tags_by_organization(&state.db, org_id).await?
    } else {
        oxploy_infra::db::services::infra::find_all_tags(&state.db).await?
    };
    Ok(Json(tags.into_iter().map(TagResponse::from).collect()))
}

/// Request body for creating a tag.
#[derive(Debug, Deserialize)]
pub struct CreateTagRequest {
    pub name: String,
    pub color: Option<String>,
    pub organization_id: String,
}

/// Create a new tag.
#[instrument(skip(state))]
pub async fn create_tag(
    _auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateTagRequest>,
) -> Result<Json<TagResponse>, ApiError> {
    let created = oxploy_infra::db::services::infra::create_tag(
        &state.db,
        body.name,
        body.color,
        body.organization_id,
    )
    .await?;
    Ok(Json(TagResponse::from(created)))
}

/// Delete a tag by ID.
#[instrument(skip(state))]
pub async fn delete_tag(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_tag(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true, "id": id})))
}

/// Request body for assigning a tag to a project.
#[derive(Debug, Deserialize)]
pub struct AssignTagRequest {
    pub project_id: String,
}

/// Assign a tag to a project.
#[instrument(skip(state))]
pub async fn assign_tag(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<AssignTagRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let project_id = body.project_id;
    oxploy_infra::db::services::infra::assign_tag_to_project(&state.db, project_id.clone(), id.clone())
        .await?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "tag_id": id,
        "project_id": project_id,
    })))
}

/// Request body for unassigning a tag from a project.
#[derive(Debug, Deserialize)]
pub struct UnassignTagRequest {
    pub project_id: String,
}

/// Unassign a tag from a project.
#[instrument(skip(state))]
pub async fn unassign_tag(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UnassignTagRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let project_id = body.project_id;
    oxploy_infra::db::services::infra::unassign_tag_from_project(
        &state.db,
        &project_id,
        &id,
    )
    .await?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "tag_id": id,
        "project_id": project_id,
    })))
}
