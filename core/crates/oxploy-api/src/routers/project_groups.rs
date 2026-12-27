//! Project groups (P22.S05, DEV-013): several services from one
//! repository, sharing variables.
//!
//! A group belongs to a project and names the repository its services are
//! built from. Applications join it as members; applying the repository
//! copies the group's source onto a member. The group's variables live in
//! the ordinary per-variable records under the project_group scope, and a
//! member's deploy reads them under its own variables (over its
//! environment), so a group change reaches each service on its next
//! deploy -- and marks each member for one, the way a shared team or
//! server variable does.

#![allow(missing_docs)]

use axum::routing::{get, post};
use axum::{Json, Router};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{
    application, environment, project, project_group, project_group_member,
};
use oxploy_infra::db::services::env_var::{self, EnvVarInput};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter, QueryOrder, Set,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use crate::tenancy;

fn now() -> chrono::NaiveDateTime {
    chrono::Utc::now().naive_utc()
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ProjectGroupResponse {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub repository_url: Option<String>,
    pub branch: Option<String>,
    pub build_path: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

fn group_response(row: project_group::Model) -> ProjectGroupResponse {
    ProjectGroupResponse {
        id: row.id,
        project_id: row.project_id,
        name: row.name,
        repository_url: row.repository_url,
        branch: row.branch,
        build_path: row.build_path,
        created_at: row.created_at.to_string(),
        updated_at: row.updated_at.to_string(),
    }
}

async fn load_group(state: &AppState, id: &str) -> Result<project_group::Model, ApiError> {
    project_group::Entity::find_by_id(id.to_owned())
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("project group {id} not found")))
}

fn valid_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(ApiError::BadRequest("name is between 1 and 100 characters".to_owned()));
    }
    Ok(name.to_owned())
}

fn valid_repository(raw: Option<String>) -> Result<Option<String>, ApiError> {
    match raw {
        None => Ok(None),
        Some(value) => {
            let value = value.trim().to_owned();
            if value.is_empty() {
                return Ok(None);
            }
            if !(value.contains("://") || value.starts_with("git@")) {
                return Err(ApiError::BadRequest(
                    "repository_url is a repository address".to_owned(),
                ));
            }
            Ok(Some(value))
        }
    }
}

fn valid_branch(raw: Option<String>) -> Result<Option<String>, ApiError> {
    match raw {
        None => Ok(None),
        Some(value) => {
            let value = value.trim().to_owned();
            if value.is_empty() {
                return Ok(None);
            }
            if value.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
                return Err(ApiError::BadRequest("branch holds no spaces".to_owned()));
            }
            Ok(Some(value))
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateGroupRequest {
    pub name: String,
    pub repository_url: Option<String>,
    pub branch: Option<String>,
    pub build_path: Option<String>,
}

/// POST /projects/{id}/project-groups: make a group in one project.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/projects/{id}/project-groups",
    params(("id" = String, Path)),
    operation_id = "project_groups_create",
    tag = "project",
    request_body = Object,
    responses((status = OK, body = ProjectGroupResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_group(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<CreateGroupRequest>,
) -> Result<Json<ProjectGroupResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Project)?;
    project::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::NotFound(format!("project {id} not found")))?;
    let name = valid_name(&body.name)?;
    let existing = project_group::Entity::find()
        .filter(project_group::Column::ProjectId.eq(id.clone()))
        .filter(project_group::Column::Name.eq(name.clone()))
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    if existing.is_some() {
        return Err(ApiError::Conflict(format!("the project already has a group named {name:?}")));
    }
    super::repo_paths::check_build_path("build_path", body.build_path.as_deref())?;
    let row = project_group::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        project_id: Set(id),
        name: Set(name),
        repository_url: Set(valid_repository(body.repository_url)?),
        branch: Set(valid_branch(body.branch)?),
        build_path: Set(body.build_path.filter(|value| !value.trim().is_empty())),
        created_at: Set(now()),
        updated_at: Set(now()),
    }
    .insert(&state.db)
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(group_response(row)))
}

/// GET /projects/{id}/project-groups: the groups of one project.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/projects/{id}/project-groups",
    params(("id" = String, Path)),
    operation_id = "project_groups_list",
    tag = "project",
    responses((status = OK, body = Vec<ProjectGroupResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_groups(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Vec<ProjectGroupResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    let rows = project_group::Entity::find()
        .filter(project_group::Column::ProjectId.eq(id))
        .order_by_asc(project_group::Column::Name)
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(rows.into_iter().map(group_response).collect()))
}

/// GET /project-groups/{id}
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/project-groups/{id}",
    params(("id" = String, Path)),
    operation_id = "project_groups_get",
    tag = "project",
    responses((status = OK, body = ProjectGroupResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_group(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<ProjectGroupResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    Ok(Json(group_response(load_group(&state, &id).await?)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateGroupRequest {
    pub name: Option<String>,
    pub repository_url: Option<String>,
    pub branch: Option<String>,
    pub build_path: Option<String>,
}

/// PATCH /project-groups/{id}
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/project-groups/{id}",
    params(("id" = String, Path)),
    operation_id = "project_groups_update",
    tag = "project",
    request_body = Object,
    responses((status = OK, body = ProjectGroupResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_group(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<UpdateGroupRequest>,
) -> Result<Json<ProjectGroupResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Project)?;
    let row = load_group(&state, &id).await?;
    let mut active = row.clone().into_active_model();
    if let Some(name) = &body.name {
        active.name = Set(valid_name(name)?);
    }
    if body.repository_url.is_some() {
        active.repository_url = Set(valid_repository(body.repository_url.clone())?);
    }
    if body.branch.is_some() {
        active.branch = Set(valid_branch(body.branch.clone())?);
    }
    super::repo_paths::check_build_path("build_path", body.build_path.as_deref())?;
    if body.build_path.is_some() {
        active.build_path = Set(body.build_path.clone().filter(|v| !v.trim().is_empty()));
    }
    active.updated_at = Set(now());
    let updated = active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(group_response(updated)))
}

/// DELETE /project-groups/{id}: the group, its memberships and its
/// variables go; its member applications stay, groupless.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/project-groups/{id}",
    params(("id" = String, Path)),
    operation_id = "project_groups_delete",
    tag = "project",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_group(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Project)?;
    let row = load_group(&state, &id).await?;
    let _ = project_group_member::Entity::delete_many()
        .filter(project_group_member::Column::GroupId.eq(id.clone()))
        .exec(&state.db)
        .await;
    let _ = oxploy_infra::db::entities::env_var::Entity::delete_many()
        .filter(
            oxploy_infra::db::entities::env_var::Column::ResourceType.eq(env_var::PROJECT_GROUP),
        )
        .filter(oxploy_infra::db::entities::env_var::Column::ResourceId.eq(id.clone()))
        .exec(&state.db)
        .await;
    project_group::Entity::delete_by_id(row.id)
        .exec(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "deleted": true })))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddMemberRequest {
    pub application_id: String,
    #[serde(default)]
    pub apply_repository: bool,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ProjectGroupMemberResponse {
    pub application_id: String,
    pub name: String,
    pub app_name: String,
}

/// POST /project-groups/{id}/members: add an application of the same
/// project to the group.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/project-groups/{id}/members",
    params(("id" = String, Path)),
    operation_id = "project_groups_add_member",
    tag = "project",
    request_body = Object,
    responses((status = OK, body = ProjectGroupMemberResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn add_member(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<AddMemberRequest>,
) -> Result<Json<ProjectGroupMemberResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Project)?;
    tenancy::require_application(&auth, &state.db, &body.application_id, Action::Update).await?;
    let group = load_group(&state, &id).await?;
    let app = application::Entity::find_by_id(body.application_id.clone())
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| {
            ApiError::NotFound(format!("application {} not found", body.application_id))
        })?;
    let env_row = environment::Entity::find_by_id(app.environment_id.clone())
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
        .ok_or_else(|| ApiError::Internal("the application has no environment".to_owned()))?;
    if env_row.project_id != group.project_id {
        return Err(ApiError::BadRequest(
            "the application belongs to another project than the group".to_owned(),
        ));
    }
    let existing = project_group_member::Entity::find()
        .filter(project_group_member::Column::ApplicationId.eq(body.application_id.clone()))
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    if let Some(member) = existing {
        if member.group_id == id {
            return Ok(Json(ProjectGroupMemberResponse {
                application_id: app.application_id.clone(),
                name: app.name.clone(),
                app_name: app.app_name.clone(),
            }));
        }
        return Err(ApiError::Conflict(
            "the application already belongs to another group".to_owned(),
        ));
    }
    project_group_member::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        group_id: Set(id.clone()),
        application_id: Set(body.application_id.clone()),
        created_at: Set(now()),
    }
    .insert(&state.db)
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    if body.apply_repository
        && let Some(repository) = &group.repository_url
    {
        let mut active = app.clone().into_active_model();
        active.repository = Set(Some(repository.clone()));
        if let Some(branch) = &group.branch {
            active.branch = Set(Some(branch.clone()));
        }
        if let Some(build_path) = &group.build_path {
            active.build_path = Set(Some(build_path.clone()));
        }
        active.update(&state.db).await.map_err(|e| ApiError::Internal(e.to_string()))?;
    }
    Ok(Json(ProjectGroupMemberResponse {
        application_id: app.application_id,
        name: app.name,
        app_name: app.app_name,
    }))
}

/// DELETE /project-groups/{id}/members/{application_id}
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/project-groups/{id}/members/{application_id}",
    params(("id" = String, Path), ("application_id" = String, Path)),
    operation_id = "project_groups_remove_member",
    tag = "project",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_member(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path((id, application_id)): axum::extract::Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Project)?;
    tenancy::require_application(&auth, &state.db, &application_id, Action::Update).await?;
    let _ = load_group(&state, &id).await?;
    let _ = project_group_member::Entity::delete_many()
        .filter(project_group_member::Column::GroupId.eq(id))
        .filter(project_group_member::Column::ApplicationId.eq(application_id))
        .exec(&state.db)
        .await;
    Ok(Json(serde_json::json!({ "removed": true })))
}

/// GET /project-groups/{id}/members
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/project-groups/{id}/members",
    params(("id" = String, Path)),
    operation_id = "project_groups_list_members",
    tag = "project",
    responses((status = OK, body = Vec<ProjectGroupMemberResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_members(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Vec<ProjectGroupMemberResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    let _ = load_group(&state, &id).await?;
    let members = project_group_member::Entity::find()
        .filter(project_group_member::Column::GroupId.eq(id))
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let allowed = auth.allowed_environment_ids(&state.db).await?;
    let mut out = Vec::new();
    for member in members {
        if let Ok(Some(app)) =
            application::Entity::find_by_id(member.application_id.clone()).one(&state.db).await
            && allowed.as_ref().is_none_or(|set| set.contains(&app.environment_id))
            && auth.can_access_service(&app.application_id)
        {
            out.push(ProjectGroupMemberResponse {
                application_id: app.application_id,
                name: app.name,
                app_name: app.app_name,
            });
        }
    }
    Ok(Json(out))
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GroupVarResponse {
    pub id: Option<String>,
    pub key: String,
    pub value: String,
    pub is_build_time: bool,
    pub is_runtime: bool,
    pub is_literal: bool,
    pub sort_order: i32,
}

fn var_response(record: &env_var::EnvVarRecord, masked: bool) -> GroupVarResponse {
    GroupVarResponse {
        id: record.id.clone(),
        key: record.key.clone(),
        value: if masked { "********".to_owned() } else { record.value.clone() },
        is_build_time: record.is_build_time,
        is_runtime: record.is_runtime,
        is_literal: record.is_literal,
        sort_order: record.sort_order,
    }
}

/// GET /project-groups/{id}/env-vars: the shared variables. Values are
/// masked unless the caller may read sensitive values.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/project-groups/{id}/env-vars",
    params(("id" = String, Path)),
    operation_id = "project_groups_list_vars",
    tag = "project",
    responses((status = OK, body = Vec<GroupVarResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_group_vars(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
) -> Result<Json<Vec<GroupVarResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    let _ = load_group(&state, &id).await?;
    let vars = env_var::variables(
        &state.db,
        state.encryption_key.as_deref().map(|bytes| bytes.as_slice()),
        env_var::PROJECT_GROUP,
        &id,
        false,
        None,
    )
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    let masked = !auth.can_read_sensitive();
    Ok(Json(vars.iter().map(|record| var_response(record, masked)).collect()))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupVarInput {
    pub id: Option<String>,
    pub key: String,
    pub value: String,
    #[serde(default)]
    pub build_time: Option<bool>,
    #[serde(default)]
    pub runtime: Option<bool>,
    #[serde(default)]
    pub literal: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulkGroupVarsRequest {
    pub variables: Vec<GroupVarInput>,
}

/// PUT /project-groups/{id}/env-vars: replace the shared variables, and
/// mark every member for a redeploy.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/project-groups/{id}/env-vars",
    params(("id" = String, Path)),
    operation_id = "project_groups_replace_vars",
    tag = "project",
    request_body = Object,
    responses((status = OK, body = Vec<GroupVarResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn replace_group_vars(
    auth: AuthUser,
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Path(id): axum::extract::Path<String>,
    Json(body): Json<BulkGroupVarsRequest>,
) -> Result<Json<Vec<GroupVarResponse>>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Project)?;
    auth.require_sensitive_access()?;
    let _ = load_group(&state, &id).await?;
    let mut inputs: Vec<EnvVarInput> = Vec::new();
    for variable in &body.variables {
        let key = variable.key.trim();
        if key.is_empty()
            || key.chars().count() > 255
            || key.chars().any(|ch| ch.is_whitespace() || ch.is_control() || ch == '=')
        {
            return Err(ApiError::BadRequest(format!(
                "variable name {:?} is not a name a deploy can carry",
                variable.key
            )));
        }
        inputs.push(EnvVarInput {
            id: variable.id.clone(),
            key: key.to_owned(),
            value: variable.value.clone(),
            is_build_time: variable.build_time.unwrap_or(true),
            is_runtime: variable.runtime.unwrap_or(true),
            is_literal: variable.literal.unwrap_or(false),
        });
    }
    let current = env_var::variables(
        &state.db,
        state.encryption_key.as_deref().map(|bytes| bytes.as_slice()),
        env_var::PROJECT_GROUP,
        &id,
        false,
        None,
    )
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    env_var::keep_masked(&mut inputs, &current);
    let stored = env_var::replace_all(
        &state.db,
        state.encryption_key.as_deref().map(|bytes| bytes.as_slice()),
        env_var::PROJECT_GROUP,
        &id,
        false,
        &inputs,
    )
    .await
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    let members = project_group_member::Entity::find()
        .filter(project_group_member::Column::GroupId.eq(id.clone()))
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let app_ids: Vec<String> = members.into_iter().map(|member| member.application_id).collect();
    if !app_ids.is_empty() {
        env_var::mark_for_redeploy(&state.db, &app_ids)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    }
    let masked = !auth.can_read_sensitive();
    Ok(Json(stored.iter().map(|record| var_response(record, masked)).collect()))
}

/// The routes of project groups.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/projects/{id}/project-groups", post(create_group).get(list_groups))
        .route("/project-groups/{id}", get(get_group).patch(update_group).delete(delete_group))
        .route("/project-groups/{id}/members", post(add_member).get(list_members))
        .route(
            "/project-groups/{id}/members/{application_id}",
            axum::routing::delete(remove_member),
        )
        .route("/project-groups/{id}/env-vars", get(list_group_vars).put(replace_group_vars))
}
