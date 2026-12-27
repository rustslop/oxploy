//! Application/compose patch endpoints.
//!
//! Maps to: dokploy/apps/dokploy/server/api/routers/patch.ts

#![allow(missing_docs)]
use std::collections::HashSet;
use std::path::{Path as FsPath, PathBuf};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::{PatchType, SourceType, SourceTypeCompose};
use oxploy_infra::db::entities::{application, bitbucket, compose, gitea, gitlab};
use oxploy_infra::error::InfraError;
use oxploy_infra::git::{
    CloneOptions, CloneResult, GitAuth, PatchEntityKind, RepoDirectoryEntry, clone_repository,
    contain_repo_file_path, list_repo_directory, normalize_patch_file_path, patch_repo_code_dir,
    patch_repo_entity_dir, patch_repos_root, read_repo_file_contained, same_http_host,
};
use sea_orm::{EntityTrait, Set};
use serde::{Deserialize, Serialize};
use tracing::{info, instrument, warn};

/// Response for patch resources.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PatchResponse {
    pub id: String,
    pub patch_type: String,
    pub file_path: String,
    pub content: String,
    pub enabled: bool,
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::patch::Model> for PatchResponse {
    fn from(m: oxploy_infra::db::entities::patch::Model) -> Self {
        Self {
            id: m.patch_id,
            patch_type: format!("{:?}", m.patch_type).to_lowercase(),
            file_path: m.file_path,
            content: m.content,
            enabled: m.enabled,
            application_id: m.application_id,
            compose_id: m.compose_id,
            created_at: m.created_at,
        }
    }
}

async fn patch_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<oxploy_infra::db::entities::patch::Model, ApiError> {
    let missing = || ApiError::NotFound(format!("patch {id} not found"));
    let patch =
        oxploy_infra::db::services::infra::find_patch_by_id(db, id).await?.ok_or_else(missing)?;
    let service = patch.application_id.as_deref().or(patch.compose_id.as_deref());
    let checked = match service {
        Some(service) => super::ownership::any_service(auth, db, service, action).await,
        None if super::ownership::instance_wide(auth) => Ok(()),
        None => Err(missing()),
    };
    checked.map_err(|error| match error {
        ApiError::NotFound(_) => missing(),
        other => other,
    })?;
    Ok(patch)
}

async fn require_target(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<(), ApiError> {
    if oxploy_infra::db::services::infra::find_patch_by_id(db, id).await?.is_some() {
        return patch_for(auth, db, id, action).await.map(drop);
    }
    super::ownership::any_service(auth, db, id, action).await
}

/// List patches.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/patches",
    operation_id = "patch_list_patches",
    tag = "patch",
    params(PaginationParams),
    responses((status = OK, body = PaginatedResponse<PatchResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_patches(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<PatchResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    if !visible.unrestricted() {
        let mine: Vec<PatchResponse> = oxploy_infra::db::entities::patch::Entity::find()
            .all(&state.db)
            .await?
            .into_iter()
            .filter(|patch| {
                patch
                    .application_id
                    .as_deref()
                    .or(patch.compose_id.as_deref())
                    .is_some_and(|id| visible.service(id))
            })
            .map(PatchResponse::from)
            .collect();
        let total = mine.len();
        return Ok(Json(PaginatedResponse::from_slice(mine, &params, total)));
    }
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::patch::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<PatchResponse> = result.data.into_iter().map(PatchResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

/// Request body for creating a patch.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreatePatchRequest {
    #[garde(length(min = 1, max = 255))]
    pub patch_type: String,
    #[garde(length(min = 1, max = 500))]
    pub file_path: String,
    #[garde(length(min = 1))]
    pub content: String,
    #[garde(skip)]
    pub enabled: Option<bool>,
    #[garde(skip)]
    pub application_id: Option<String>,
    #[garde(skip)]
    pub compose_id: Option<String>,
}

/// Validate and normalize a patch `file_path` at the handler boundary.
///
/// Rejects NUL bytes, path traversal (`..`), absolute paths, backslashes,
/// `.git` paths, and dot-only paths (`.`, `./`), returning HTTP 400.
fn validate_patch_file_path(file_path: &str) -> Result<String, ApiError> {
    normalize_patch_file_path(file_path).map_err(|_| {
        ApiError::BadRequest(format!(
            "invalid patch file_path '{file_path}': path must stay inside the repository and name a file"
        ))
    })
}

/// Create a new patch.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/patches",
    operation_id = "patch_create_patch",
    tag = "patch",
    request_body = CreatePatchRequest,
    responses((status = OK, body = PatchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePatchRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    if let Some(id) = body.application_id.as_deref() {
        super::ownership::application(&auth, &state.db, id, Action::Create).await?;
    }
    if let Some(id) = body.compose_id.as_deref() {
        super::ownership::compose(&auth, &state.db, id, Action::Create).await?;
    }
    body.validate()?;
    let file_path = validate_patch_file_path(&body.file_path)?;

    let patch_type = match body.patch_type.as_str() {
        "update" => PatchType::Update,
        "delete" => PatchType::Delete,
        _ => PatchType::Create,
    };

    let patch = oxploy_infra::db::services::infra::create_patch(
        &state.db,
        patch_type,
        file_path,
        body.content,
        body.enabled.unwrap_or(true),
        body.application_id,
        body.compose_id,
    )
    .await?;

    Ok(Json(PatchResponse::from(patch)))
}

/// Get a patch by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/patches/{id}",
    operation_id = "patch_get_patch",
    tag = "patch",
    params(("id" = String, Path)),
    responses((status = OK, body = PatchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let patch = patch_for(&auth, &state.db, &id, Action::Read).await?;
    Ok(Json(PatchResponse::from(patch)))
}

/// Delete a patch by ID.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/patches/{id}",
    operation_id = "patch_delete_patch",
    tag = "patch",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    patch_for(&auth, &state.db, &id, Action::Delete).await?;
    let res = oxploy_infra::db::services::infra::delete_patch(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("patch {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for updating a patch.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdatePatchRequest {
    #[garde(length(min = 1))]
    pub content: Option<String>,
    #[garde(skip)]
    pub enabled: Option<bool>,
    #[garde(length(max = 255))]
    pub patch_type: Option<String>,
}

/// Update a patch by ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/patches/{id}",
    operation_id = "patch_update_patch",
    tag = "patch",
    params(("id" = String, Path)),
    request_body = UpdatePatchRequest,
    responses((status = OK, body = PatchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdatePatchRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    body.validate()?;
    let existing = patch_for(&auth, &state.db, &id, Action::Update).await?;

    let mut active: oxploy_infra::db::entities::patch::ActiveModel = existing.into();
    if let Some(content) = body.content {
        active.content = Set(content);
    }
    if let Some(enabled) = body.enabled {
        active.enabled = Set(enabled);
    }
    if let Some(patch_type) = body.patch_type {
        let pt = match patch_type.as_str() {
            "update" => PatchType::Update,
            "delete" => PatchType::Delete,
            _ => PatchType::Create,
        };
        active.patch_type = Set(pt);
    }
    active.updated_at = Set(Some(chrono::Utc::now().to_rfc3339()));

    let updated = oxploy_infra::db::services::infra::update_patch(&state.db, active).await?;
    Ok(Json(PatchResponse::from(updated)))
}

/// Response for a single-patch apply operation.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ApplyPatchResponse {
    /// The patch ID that was applied.
    pub patch_id: String,
    /// The file path that was affected.
    pub file_path: String,
    /// The patch type that was applied (create, update, delete).
    pub patch_type: String,
    /// Human-readable status message.
    pub message: String,
}

/// Manually apply a single patch by ID.
///
/// Looks up the patch, determines the target repository path from the
/// associated application or compose entity, and writes/deletes the file
/// accordingly.
///
/// This is an administrative/debug endpoint -- patches are normally applied
/// automatically during the deploy pipeline.
#[instrument(skip(auth, state), fields(patch_id = %id))]
#[utoipa::path(
    post,
    path = "/patches/{id}/apply",
    operation_id = "patch_apply_single_patch",
    tag = "patch",
    params(("id" = String, Path)),
    responses((status = OK, body = ApplyPatchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn apply_single_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ApplyPatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;

    let patch = patch_for(&auth, &state.db, &id, Action::Update).await?;

    if !patch.enabled {
        return Err(ApiError::BadRequest(format!("patch {id} is disabled")));
    }

    let target_entity = resolve_target_from_patch(&state.db, &patch).await?;
    let entity_kind = target_entity.kind().as_str();
    let repo_path = target_entity.code_dir(&state.config.data_dir)?;

    let (_normalized, target) = contain_repo_file_path(&repo_path, &patch.file_path)
        .map_err(|e| ApiError::BadRequest(format!("invalid patch file path: {e}")))?;

    match patch.patch_type {
        PatchType::Create | PatchType::Update => {
            if let Some(parent) = target.parent() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| ApiError::Internal(format!("failed to create dirs: {e}")))?;
            }
            tokio::fs::write(&target, &patch.content)
                .await
                .map_err(|e| ApiError::Internal(format!("failed to write patch: {e}")))?;
            info!(
                patch_id = %patch.patch_id,
                file_path = %patch.file_path,
                entity_kind,
                "manually applied patch"
            );
        }
        PatchType::Delete => {
            if target.exists() {
                tokio::fs::remove_file(&target)
                    .await
                    .map_err(|e| ApiError::Internal(format!("failed to delete file: {e}")))?;
                info!(
                    patch_id = %patch.patch_id,
                    file_path = %patch.file_path,
                    entity_kind,
                    "manually deleted file via patch"
                );
            } else {
                return Err(ApiError::NotFound(format!(
                    "file {} does not exist in patch repo",
                    patch.file_path
                )));
            }
        }
    }

    Ok(Json(ApplyPatchResponse {
        patch_id: patch.patch_id,
        file_path: patch.file_path,
        patch_type: format!("{:?}", patch.patch_type).to_lowercase(),
        message: format!("patch applied successfully to {entity_kind}"),
    }))
}

// ---------------------------------------------------------------------------
// Entity target resolution and git clone spec helpers (P05.S10)
// ---------------------------------------------------------------------------

enum PatchTarget {
    Application(Box<application::Model>),
    Compose(Box<compose::Model>),
}

impl PatchTarget {
    fn entity_id(&self) -> &str {
        match self {
            Self::Application(app) => &app.application_id,
            Self::Compose(comp) => &comp.compose_id,
        }
    }

    const fn kind(&self) -> PatchEntityKind {
        match self {
            Self::Application(_) => PatchEntityKind::Application,
            Self::Compose(_) => PatchEntityKind::Compose,
        }
    }

    fn app_name(&self) -> &str {
        match self {
            Self::Application(app) => &app.app_name,
            Self::Compose(comp) => &comp.app_name,
        }
    }

    const fn is_compose(&self) -> bool {
        matches!(self, Self::Compose(_))
    }

    fn entity_dir(&self, data_dir: &str) -> Result<PathBuf, ApiError> {
        patch_repo_entity_dir(data_dir, self.kind(), self.app_name())
            .map_err(|e| ApiError::BadRequest(format!("invalid patch repository path: {e}")))
    }

    fn code_dir(&self, data_dir: &str) -> Result<PathBuf, ApiError> {
        patch_repo_code_dir(data_dir, self.kind(), self.app_name())
            .map_err(|e| ApiError::BadRequest(format!("invalid patch repository path: {e}")))
    }
}

async fn resolve_target_from_patch(
    db: &sea_orm::DatabaseConnection,
    patch: &oxploy_infra::db::entities::patch::Model,
) -> Result<PatchTarget, ApiError> {
    if let Some(ref app_id) = patch.application_id {
        resolve_application_target(db, app_id).await
    } else if let Some(ref compose_id) = patch.compose_id {
        resolve_compose_target(db, compose_id).await
    } else {
        Err(ApiError::BadRequest(
            "patch must be associated with an application or compose".to_owned(),
        ))
    }
}

async fn resolve_application_target(
    db: &sea_orm::DatabaseConnection,
    app_id: &str,
) -> Result<PatchTarget, ApiError> {
    let app = oxploy_infra::db::services::core::find_application_by_id(db, app_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {app_id} not found")))?;
    Ok(PatchTarget::Application(Box::new(app)))
}

async fn resolve_compose_target(
    db: &sea_orm::DatabaseConnection,
    compose_id: &str,
) -> Result<PatchTarget, ApiError> {
    let comp = oxploy_infra::db::services::core::find_compose_by_id(db, compose_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {compose_id} not found")))?;
    Ok(PatchTarget::Compose(Box::new(comp)))
}

/// Resolve an ID from `/patches/{id}/...`: accepts either an existing patch ID
/// (resolving its owning application or compose), an application ID, or a
/// compose ID.
async fn resolve_any_target(
    db: &sea_orm::DatabaseConnection,
    id: &str,
) -> Result<PatchTarget, ApiError> {
    if let Some(patch) = oxploy_infra::db::services::infra::find_patch_by_id(db, id).await? {
        return resolve_target_from_patch(db, &patch).await;
    }
    if let Some(app) = oxploy_infra::db::services::core::find_application_by_id(db, id).await? {
        return Ok(PatchTarget::Application(Box::new(app)));
    }
    if let Some(comp) = oxploy_infra::db::services::core::find_compose_by_id(db, id).await? {
        return Ok(PatchTarget::Compose(Box::new(comp)));
    }
    Err(ApiError::NotFound(format!("patch, application, or compose {id} not found")))
}

/// How the working copy of an application or a compose is cloned. The build
/// preset detection ([`super::preset`]) clones the same repository with it.
pub(crate) struct PatchCloneSpec {
    pub(crate) repo_url: String,
    pub(crate) auth: GitAuth,
    pub(crate) options: CloneOptions,
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|s| !s.is_empty())
}

/// The address a `git` application or compose is cloned from, as the deploy of
/// a `git` application reads it (GIT-063): the URL its `custom_git_url` holds
/// where that is not empty, and else the one its shared `repository` holds,
/// each as it is stored, taken only where it is one of its own
/// (`oxploy_jobs::deploy::is_own_url`), as `apply_custom_git` and
/// `build_git_url` read them. So a `file://` address is refused in either
/// column, and no clone of the API reads a path of the Oxploy host.
fn cloned_git_url(custom_git_url: Option<&str>, repository: Option<&str>) -> Option<String> {
    custom_git_url
        .filter(|url| !url.is_empty())
        .or(repository)
        .filter(|url| oxploy_jobs::deploy::is_own_url(url))
        .map(str::to_owned)
}

/// The address a repository of GitHub, GitLab, Gitea or Bitbucket is cloned
/// from (GIT-071, GIT-072): as it is written where it is a URL of its own
/// (`oxploy_jobs::deploy::is_own_url`), and else `{base}/{owner}/{repository}.git`,
/// as the deploy of an application answers it (`build_git_url`) and as the
/// worker builds the address of a compose (`build_compose_git_url`).
fn repository_url(base: &str, owner: &str, repository: &str) -> String {
    if oxploy_jobs::deploy::is_own_url(repository) {
        repository.to_owned()
    } else {
        format!("{}/{owner}/{repository}.git", base.trim_end_matches('/'))
    }
}

/// Whether a clone of `url` is on the GitLab or Gitea of an account: on the
/// host of its internal URL or of its URL, read as the credentials of a clone
/// read it (`same_http_host`), as the worker asks of a clone through an
/// account (`oxploy_jobs::deploy`, GIT-025). This is where the token of the
/// account may be given.
fn on_instance(url: &str, internal: Option<&str>, public: &str) -> bool {
    non_empty(internal).is_some_and(|internal| same_http_host(url, internal))
        || same_http_host(url, public)
}

async fn load_ssh_key_content(
    db: &sea_orm::DatabaseConnection,
    ssh_key_id: Option<&str>,
) -> Result<Option<String>, ApiError> {
    let Some(key_id) = non_empty(ssh_key_id) else {
        return Ok(None);
    };
    let key = oxploy_infra::db::services::infra::find_ssh_key_by_id(db, key_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("ssh key {key_id} not found")))?;
    Ok(Some(key.private_key))
}

async fn resolve_gitlab_auth_and_url(
    db: &sea_orm::DatabaseConnection,
    key: Option<&Vec<u8>>,
    gitlab_id: Option<&str>,
    owner: Option<&str>,
    repo: Option<&str>,
    entity_label: &str,
) -> Result<(String, GitAuth), ApiError> {
    let provider = match non_empty(gitlab_id) {
        Some(id) => gitlab::Entity::find_by_id(id.to_owned()).one(db).await?,
        None => None,
    };
    let base = provider
        .as_ref()
        .and_then(|p| non_empty(p.gitlab_internal_url.as_deref()).or(Some(&p.gitlab_url)))
        .unwrap_or("https://gitlab.com")
        .trim_end_matches('/');
    let owner =
        owner.ok_or_else(|| ApiError::BadRequest(format!("gitlab {entity_label} has no owner")))?;
    let repo = repo
        .ok_or_else(|| ApiError::BadRequest(format!("gitlab {entity_label} has no repository")))?;
    let url = repository_url(base, owner, repo);
    // The token is refreshed first when it is expired or close to be, one
    // refresh at a time for the account (P10.S03).
    let password = match provider {
        Some(ref row) => {
            match crate::routers::git_provider::usable_token(
                db,
                key.map(Vec::as_slice),
                oxploy_jobs::git_token::TokenHost::Gitlab,
                &row.gitlab_id,
            )
            .await
            {
                Ok(token) => Some(token),
                Err(ApiError::BadRequest(_)) => None,
                Err(error) => return Err(error),
            }
        }
        None => None,
    };
    // The token goes to a clone on the GitLab of the account alone: a
    // repository that is a URL of its own on another host is cloned from as it
    // is written and without it, as the worker clones it (GIT-025).
    let given = provider
        .as_ref()
        .is_some_and(|row| on_instance(&url, row.gitlab_internal_url.as_deref(), &row.gitlab_url));
    let password = password.filter(|_| given);
    let username =
        password.as_ref().map(|_| "oauth2".to_owned()).or_else(|| Some(owner.to_owned()));
    let auth = GitAuth { ssh_key_path: None, ssh_key_content: None, username, password };
    Ok((url, auth))
}

async fn resolve_gitea_auth_and_url(
    db: &sea_orm::DatabaseConnection,
    key: Option<&Vec<u8>>,
    gitea_id: Option<&str>,
    fallback_base: Option<&str>,
    owner: Option<&str>,
    repo: Option<&str>,
    entity_label: &str,
) -> Result<(String, GitAuth), ApiError> {
    let provider = match non_empty(gitea_id) {
        Some(id) => gitea::Entity::find_by_id(id.to_owned()).one(db).await?,
        None => None,
    };
    // A repository that is a URL of its own is cloned from as it is written
    // and is built on no base (GIT-071): the base is asked for a name alone.
    let own_url = repo.is_some_and(oxploy_jobs::deploy::is_own_url);
    let base = match provider.as_ref() {
        Some(account) => {
            non_empty(account.gitea_internal_url.as_deref()).unwrap_or(&account.gitea_url)
        }
        None if own_url => "",
        // Where it names no account, the base of the address is the one its
        // `custom_git_url` holds, taken only where it is a URL of its own
        // (`is_own_url`), as the deploy of a `git` application reads its
        // address: a `file://` one is refused, and no clone of the API reads a
        // path of the Oxploy host named as a Git URL (GIT-068).
        None => match non_empty(fallback_base) {
            Some(base) if oxploy_jobs::deploy::is_own_url(base) => base,
            Some(_) => {
                return Err(ApiError::BadRequest(format!(
                    "gitea {entity_label} has no Gitea account and its custom_git_url is not an http://, https://, ssh:// or git@ address"
                )));
            }
            None => "https://gitea.example.com",
        },
    }
    .trim_end_matches('/');
    let owner =
        owner.ok_or_else(|| ApiError::BadRequest(format!("gitea {entity_label} has no owner")))?;
    let repo = repo
        .ok_or_else(|| ApiError::BadRequest(format!("gitea {entity_label} has no repository")))?;
    let url = repository_url(base, owner, repo);
    // The token is refreshed first when it is expired or close to be, one
    // refresh at a time for the account (P10.S03).
    let password = match provider {
        Some(ref row) => {
            match crate::routers::git_provider::usable_token(
                db,
                key.map(Vec::as_slice),
                oxploy_jobs::git_token::TokenHost::Gitea,
                &row.gitea_id,
            )
            .await
            {
                Ok(token) => Some(token),
                Err(ApiError::BadRequest(_)) => None,
                Err(error) => return Err(error),
            }
        }
        None => None,
    };
    // The token goes to a clone on the Gitea of the account alone: a
    // repository that is a URL of its own on another host is cloned from as it
    // is written and without it, as the worker clones it (GIT-025).
    let given = provider
        .as_ref()
        .is_some_and(|row| on_instance(&url, row.gitea_internal_url.as_deref(), &row.gitea_url));
    let auth = GitAuth {
        ssh_key_path: None,
        ssh_key_content: None,
        username: Some(owner.to_owned()),
        password: password.filter(|_| given),
    };
    Ok((url, auth))
}

async fn resolve_azure_auth_and_url(
    db: &sea_orm::DatabaseConnection,
    key: Option<&Vec<u8>>,
    azure_devops_id: Option<&str>,
    project: Option<&str>,
    repo: Option<&str>,
    entity_label: &str,
) -> Result<(String, GitAuth), ApiError> {
    let account = match non_empty(azure_devops_id) {
        Some(id) => {
            oxploy_infra::db::entities::azure_devops::Entity::find_by_id(id.to_owned())
                .one(db)
                .await?
        }
        None => None,
    };
    let account = account.ok_or_else(|| {
        ApiError::BadRequest(format!("azure {entity_label} names no Azure DevOps account"))
    })?;
    let repo = repo
        .ok_or_else(|| ApiError::BadRequest(format!("azure {entity_label} has no repository")))?;
    let url = if oxploy_jobs::deploy::is_own_url(repo) {
        repo.to_owned()
    } else {
        let project = project
            .ok_or_else(|| ApiError::BadRequest(format!("azure {entity_label} has no project")))?;
        oxploy_providers::azure::clone_url(&account.organization_url, project, repo)
    };
    let token = if same_http_host(&url, &account.organization_url) {
        oxploy_jobs::git_token::azure_token(key.map(Vec::as_slice), &account)
            .map_err(|error| ApiError::Upstream(error.to_string()))?
    } else {
        None
    };
    let auth = GitAuth {
        ssh_key_path: None,
        ssh_key_content: None,
        username: token.as_ref().map(|_| oxploy_providers::azure::CLONE_TOKEN_USER.to_owned()),
        password: token,
    };
    Ok((url, auth))
}

async fn resolve_bitbucket_auth_and_url(
    db: &sea_orm::DatabaseConnection,
    key: Option<&Vec<u8>>,
    bitbucket_id: Option<&str>,
    owner: Option<&str>,
    repo: Option<&str>,
    entity_label: &str,
) -> Result<(String, GitAuth), ApiError> {
    let provider = match non_empty(bitbucket_id) {
        Some(id) => bitbucket::Entity::find_by_id(id.to_owned()).one(db).await?,
        None => None,
    };
    let owner = owner
        .ok_or_else(|| ApiError::BadRequest(format!("bitbucket {entity_label} has no owner")))?;
    let repo = repo.ok_or_else(|| {
        ApiError::BadRequest(format!("bitbucket {entity_label} has no repository"))
    })?;
    let url = repository_url("https://bitbucket.org", owner, repo);
    let username = provider
        .as_ref()
        .and_then(|p| p.bitbucket_username.clone())
        .or_else(|| Some(owner.to_owned()));
    // An API token clones as `x-bitbucket-api-token-auth`, as Bitbucket Cloud
    // reads it, and is preferred over the app password it is replacing
    // (P10.S03, GIT-012). An app password clones as the Bitbucket username.
    // Both are read back under the data key (P10.S06).
    let credentials = match provider.as_ref() {
        Some(account) => super::git_provider_account::bitbucket_credentials(key, account)?,
        None => super::git_provider_account::BitbucketCredentials::default(),
    };
    // The credential goes to a clone on bitbucket.org alone: a repository that
    // is a URL of its own on another host is cloned from as it is written and
    // without it, as the worker clones it (GIT-025).
    let given = same_http_host(&url, "https://bitbucket.org");
    let (username, password) = match credentials.api_token {
        Some(token) if given => (Some(oxploy_providers::CLONE_TOKEN_USER.to_owned()), Some(token)),
        _ => (username, credentials.app_password.filter(|_| given)),
    };
    let auth = GitAuth { ssh_key_path: None, ssh_key_content: None, username, password };
    Ok((url, auth))
}

/// Where a `github` application or compose is cloned from, and pushed to
/// (GIT-029).
///
/// The repository on the pages of the GitHub whose API the `github_url` of the
/// account `github_id` names, and github.com when no account is named or its
/// account is on GitHub's own. A repository that is a URL of its own is
/// answered as it is written, as the deploy of an application answers it
/// ([`repository_url`], GIT-072).
async fn resolve_github_auth_and_url(
    db: &sea_orm::DatabaseConnection,
    github_id: Option<&str>,
    owner: Option<&str>,
    repo: Option<&str>,
    entity_label: &str,
) -> Result<(String, GitAuth), ApiError> {
    let owner =
        owner.ok_or_else(|| ApiError::BadRequest(format!("github {entity_label} has no owner")))?;
    let repo = repo
        .ok_or_else(|| ApiError::BadRequest(format!("github {entity_label} has no repository")))?;
    let host = oxploy_jobs::deploy::github_clone_host(db, github_id).await?;
    let base = host.as_deref().unwrap_or("https://github.com");
    let auth = GitAuth {
        ssh_key_path: None,
        ssh_key_content: None,
        username: Some(owner.to_owned()),
        password: None,
    };
    Ok((repository_url(base, owner, repo), auth))
}

/// The credentials a GitHub compose or application is cloned with, and a
/// compose is pushed with: the username git takes for a GitHub App, and an
/// installation access token of the App its provider account is for. `None`
/// when the entity has no such account, and the repository is read without one.
///
/// `repo_url` is the URL about to be cloned. The token is asked for on the API
/// the account's `github_url` names, and is given only to a clone on the pages
/// of that GitHub (`oxploy_jobs::deploy::github_token_good_on`), so one on
/// github.com is given none minted on another API (GIT-029).
async fn github_app_credentials(
    db: &sea_orm::DatabaseConnection,
    github_id: Option<&str>,
    repo_url: &str,
) -> Result<Option<(String, String)>, ApiError> {
    let Some(github_id) = github_id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let Some(account) =
        oxploy_infra::db::entities::github::Entity::find_by_id(github_id.to_owned())
            .one(db)
            .await?
    else {
        return Ok(None);
    };
    let (Some(app_id), Some(stored_key), Some(installation)) =
        (account.github_app_id, account.github_private_key, account.github_installation_id)
    else {
        return Ok(None);
    };
    if !oxploy_jobs::deploy::github_token_good_on(repo_url, &account.github_url) {
        return Ok(None);
    }
    // The manifest flow stores the key encrypted; one stored before it is in the clear.
    let key = oxploy_jobs::secrets::decrypt_stored(&stored_key).map_err(|e| {
        ApiError::Upstream(format!(
            "the private key of the GitHub account {github_id} cannot be read: {e}"
        ))
    })?;
    let installation = installation.parse::<u64>().map_err(|_| {
        ApiError::Upstream(format!(
            "the GitHub account {github_id} holds an installation id that is not a number"
        ))
    })?;
    let token = oxploy_providers::github::installation_access_token(
        &account.github_url,
        i64::from(app_id),
        &key,
        installation,
    )
    .await
    .map_err(|e| ApiError::Upstream(format!("GitHub gave no installation token: {e}")))?;
    Ok(Some(("x-access-token".to_owned(), token)))
}

/// Where the working copy of an application is cloned from (GIT-069).
///
/// A `github` source reads its shared `owner` and `repository` as they are
/// stored, as it has no column of its host. A `gitlab`, `gitea` or `bitbucket`
/// source reads the columns of its host first, taken only where they hold
/// something but blanks, and else the shared `owner` and `repository` as they
/// are stored, the blanks around them included: as the clone of the worker
/// reads them (`oxploy_jobs::deploy::source_columns`) and `repo_url` of its
/// answer (`super::github::application_repo_url`), so that the two clones are
/// handed the same owner and the same repository. A repository that is a URL
/// of its own is cloned from as it is written, for a `github` source as for
/// one of GitLab, Gitea or Bitbucket, as its deploy is (`repository_url`,
/// GIT-071, GIT-072).
pub(crate) async fn resolve_app_clone_spec(
    db: &sea_orm::DatabaseConnection,
    key: Option<&Vec<u8>>,
    app: &application::Model,
) -> Result<PatchCloneSpec, ApiError> {
    let (repo_url, branch, auth) = match app.source_type {
        SourceType::Git => {
            let url = cloned_git_url(app.custom_git_url.as_deref(), app.repository.as_deref())
                .ok_or_else(|| {
                    ApiError::BadRequest(
                        "application has no git URL configured; set custom_git_url".to_owned(),
                    )
                })?;
            let ssh_key_content =
                load_ssh_key_content(db, app.custom_git_ssh_key_id.as_deref()).await?;
            let branch = oxploy_jobs::deploy::git_clone_branch(
                app.custom_git_branch.as_deref(),
                app.branch.as_deref(),
            );
            let auth = GitAuth {
                ssh_key_path: None,
                ssh_key_content,
                username: app.owner.clone(),
                password: None,
            };
            (url, branch, auth)
        }
        SourceType::Github => {
            let (url, mut auth) = resolve_github_auth_and_url(
                db,
                app.github_id.as_deref(),
                app.owner.as_deref(),
                app.repository.as_deref(),
                "application",
            )
            .await?;
            // An application of a GitHub App is cloned with an installation
            // token of that App, as a compose is, so a private repository is
            // read. Without an account the clone goes unauthenticated.
            if let Some((username, token)) =
                github_app_credentials(db, app.github_id.as_deref(), &url).await?
            {
                auth.username = Some(username);
                auth.password = Some(token);
            }
            (url, app.branch.clone(), auth)
        }
        SourceType::Gitlab => {
            let owner = non_empty(app.gitlab_path_namespace.as_deref())
                .or_else(|| non_empty(app.gitlab_owner.as_deref()))
                .or(app.owner.as_deref());
            let repo = non_empty(app.gitlab_repository.as_deref()).or(app.repository.as_deref());
            let (url, auth) = resolve_gitlab_auth_and_url(
                db,
                key,
                app.gitlab_id.as_deref(),
                owner,
                repo,
                "application",
            )
            .await?;
            let branch = non_empty(app.gitlab_branch.as_deref())
                .map(str::to_owned)
                .or_else(|| app.branch.clone());
            (url, branch, auth)
        }
        SourceType::Gitea => {
            let owner = non_empty(app.gitea_owner.as_deref()).or(app.owner.as_deref());
            let repo = non_empty(app.gitea_repository.as_deref()).or(app.repository.as_deref());
            let (url, auth) = resolve_gitea_auth_and_url(
                db,
                key,
                app.gitea_id.as_deref(),
                app.custom_git_url.as_deref(),
                owner,
                repo,
                "application",
            )
            .await?;
            let branch = non_empty(app.gitea_branch.as_deref())
                .map(str::to_owned)
                .or_else(|| app.branch.clone());
            (url, branch, auth)
        }
        SourceType::Bitbucket => {
            let owner = non_empty(app.bitbucket_owner.as_deref()).or(app.owner.as_deref());
            let repo = non_empty(app.bitbucket_repository_slug.as_deref())
                .or_else(|| non_empty(app.bitbucket_repository.as_deref()))
                .or(app.repository.as_deref());
            let (url, auth) = resolve_bitbucket_auth_and_url(
                db,
                key,
                app.bitbucket_id.as_deref(),
                owner,
                repo,
                "application",
            )
            .await?;
            let branch = non_empty(app.bitbucket_branch.as_deref())
                .map(str::to_owned)
                .or_else(|| app.branch.clone());
            (url, branch, auth)
        }
        SourceType::Azure => {
            let owner = non_empty(app.azure_project.as_deref()).or(app.owner.as_deref());
            let repo = non_empty(app.azure_repository.as_deref()).or(app.repository.as_deref());
            let (url, auth) = resolve_azure_auth_and_url(
                db,
                key,
                app.azure_devops_id.as_deref(),
                owner,
                repo,
                "application",
            )
            .await?;
            let branch = non_empty(app.azure_branch.as_deref())
                .map(str::to_owned)
                .or_else(|| app.branch.clone());
            (url, branch, auth)
        }
        SourceType::Docker | SourceType::Drop | SourceType::Dockerfile => {
            return Err(ApiError::BadRequest(format!(
                "patch repository is only supported for git-backed applications (source_type is {:?})",
                app.source_type
            )));
        }
    };

    let options = CloneOptions {
        branch,
        enable_submodules: app.enable_submodules,
        shallow: app.git_shallow_clone_enabled,
        git_lfs_enabled: app.git_lfs_enabled,
        commit_sha: app.git_commit_sha.clone(),
        commit_ref: None,
    };

    Ok(PatchCloneSpec { repo_url, auth, options })
}

/// Where the working copy of a compose is cloned from (GIT-069).
///
/// A `github` compose reads its shared `owner` and `repository` as they are
/// stored, as it has no column of its host. A `gitlab`, `gitea` or `bitbucket`
/// compose reads the columns of its host first, taken only where they hold
/// something but blanks, and else the shared `owner` and `repository` as they
/// are stored, the blanks around them included: as the clone of the worker
/// reads them (`oxploy_jobs::deploy::compose_source_columns`) and `repo_url` of
/// its answer (`super::github::compose_repo_url`), so that the clone made
/// before a deploy is queued and the clone of its worker are handed the same
/// owner and the same repository. A repository that is a URL of its own is
/// cloned from as it is written, for a `github` compose as for one of GitLab,
/// Gitea or Bitbucket, as its deploy is (`repository_url`, GIT-071, GIT-072).
pub(crate) async fn resolve_compose_clone_spec(
    db: &sea_orm::DatabaseConnection,
    key: Option<&Vec<u8>>,
    comp: &compose::Model,
) -> Result<PatchCloneSpec, ApiError> {
    let (repo_url, branch, auth) = match comp.source_type {
        SourceTypeCompose::Git => {
            let url = cloned_git_url(comp.custom_git_url.as_deref(), comp.repository.as_deref())
                .ok_or_else(|| {
                    ApiError::BadRequest(
                        "compose service has no git URL configured; set custom_git_url".to_owned(),
                    )
                })?;
            let ssh_key_content =
                load_ssh_key_content(db, comp.custom_git_ssh_key_id.as_deref()).await?;
            let branch = oxploy_jobs::deploy::git_clone_branch(
                comp.custom_git_branch.as_deref(),
                comp.branch.as_deref(),
            );
            let auth = GitAuth {
                ssh_key_path: None,
                ssh_key_content,
                username: comp.owner.clone(),
                password: None,
            };
            (url, branch, auth)
        }
        SourceTypeCompose::Github => {
            let (url, mut auth) = resolve_github_auth_and_url(
                db,
                comp.github_id.as_deref(),
                comp.owner.as_deref(),
                comp.repository.as_deref(),
                "compose",
            )
            .await?;
            // A compose of a GitHub App is cloned with an installation token
            // of that App, as its commit is pushed, so a private repository is
            // read. Without an account the clone goes unauthenticated.
            if let Some((username, token)) =
                github_app_credentials(db, comp.github_id.as_deref(), &url).await?
            {
                auth.username = Some(username);
                auth.password = Some(token);
            }
            (url, comp.branch.clone(), auth)
        }
        SourceTypeCompose::Gitlab => {
            let owner = non_empty(comp.gitlab_path_namespace.as_deref())
                .or_else(|| non_empty(comp.gitlab_owner.as_deref()))
                .or(comp.owner.as_deref());
            let repo = non_empty(comp.gitlab_repository.as_deref()).or(comp.repository.as_deref());
            let (url, auth) = resolve_gitlab_auth_and_url(
                db,
                key,
                comp.gitlab_id.as_deref(),
                owner,
                repo,
                "compose",
            )
            .await?;
            let branch = non_empty(comp.gitlab_branch.as_deref())
                .map(str::to_owned)
                .or_else(|| comp.branch.clone());
            (url, branch, auth)
        }
        SourceTypeCompose::Gitea => {
            let owner = non_empty(comp.gitea_owner.as_deref()).or(comp.owner.as_deref());
            let repo = non_empty(comp.gitea_repository.as_deref()).or(comp.repository.as_deref());
            let (url, auth) = resolve_gitea_auth_and_url(
                db,
                key,
                comp.gitea_id.as_deref(),
                comp.custom_git_url.as_deref(),
                owner,
                repo,
                "compose",
            )
            .await?;
            let branch = non_empty(comp.gitea_branch.as_deref())
                .map(str::to_owned)
                .or_else(|| comp.branch.clone());
            (url, branch, auth)
        }
        SourceTypeCompose::Bitbucket => {
            let owner = non_empty(comp.bitbucket_owner.as_deref()).or(comp.owner.as_deref());
            let repo = non_empty(comp.bitbucket_repository_slug.as_deref())
                .or_else(|| non_empty(comp.bitbucket_repository.as_deref()))
                .or(comp.repository.as_deref());
            let (url, auth) = resolve_bitbucket_auth_and_url(
                db,
                key,
                comp.bitbucket_id.as_deref(),
                owner,
                repo,
                "compose",
            )
            .await?;
            let branch = non_empty(comp.bitbucket_branch.as_deref())
                .map(str::to_owned)
                .or_else(|| comp.branch.clone());
            (url, branch, auth)
        }
        SourceTypeCompose::Azure => {
            let owner = non_empty(comp.azure_project.as_deref()).or(comp.owner.as_deref());
            let repo = non_empty(comp.azure_repository.as_deref()).or(comp.repository.as_deref());
            let (url, auth) = resolve_azure_auth_and_url(
                db,
                key,
                comp.azure_devops_id.as_deref(),
                owner,
                repo,
                "compose",
            )
            .await?;
            let branch = non_empty(comp.azure_branch.as_deref())
                .map(str::to_owned)
                .or_else(|| comp.branch.clone());
            (url, branch, auth)
        }
        SourceTypeCompose::Raw => {
            return Err(ApiError::BadRequest(
                "patch repository is only supported for git-backed compose services".to_owned(),
            ));
        }
    };

    let options = CloneOptions {
        branch,
        enable_submodules: comp.enable_submodules,
        shallow: true,
        git_lfs_enabled: false,
        commit_sha: None,
        commit_ref: None,
    };

    Ok(PatchCloneSpec { repo_url, auth, options })
}

async fn clone_working_copy(
    entity_dir: &FsPath,
    code_dir: &FsPath,
    spec: PatchCloneSpec,
) -> Result<CloneResult, ApiError> {
    tokio::fs::create_dir_all(entity_dir)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to create patch repo parent dir: {e}")))?;

    let staging_dir = entity_dir.join(format!(".staging-{}", ulid::Ulid::new()));
    let staging_clone = staging_dir.clone();

    let clone_res = tokio::task::spawn_blocking(move || {
        clone_repository(&spec.repo_url, &staging_clone, &spec.auth, &spec.options)
    })
    .await
    .map_err(|e| ApiError::Internal(format!("patch repo clone task failed: {e}")))?;

    let clone_result = match clone_res {
        Ok(res) => res,
        Err(err) => {
            let _ = tokio::fs::remove_dir_all(&staging_dir).await;
            return Err(ApiError::Upstream(format!("failed to clone patch repository: {err}")));
        }
    };

    // Swap the freshly cloned staging directory into `code_dir`, keeping any
    // previous working copy intact if the clone above failed.
    let backup_dir = entity_dir.join(format!(".previous-{}", ulid::Ulid::new()));
    let had_existing = code_dir.exists();
    if had_existing {
        tokio::fs::rename(code_dir, &backup_dir).await.map_err(|e| {
            ApiError::Internal(format!("failed to rotate existing patch repo: {e}"))
        })?;
    }
    if let Err(e) = tokio::fs::rename(&staging_dir, code_dir).await {
        if had_existing {
            let _ = tokio::fs::rename(&backup_dir, code_dir).await;
        }
        let _ = tokio::fs::remove_dir_all(&staging_dir).await;
        return Err(ApiError::Internal(format!("failed to activate patch repo: {e}")));
    }
    if had_existing {
        let _ = tokio::fs::remove_dir_all(&backup_dir).await;
    }

    Ok(clone_result)
}

// ---------------------------------------------------------------------------
// Patch editor routes: list by entity, toggle, ensure-repo, browse, read,
// save-file, mark-deletion, clean-repos (P05.S10, APP-015)
// ---------------------------------------------------------------------------

/// List all patches belonging to an application.
#[instrument(skip(auth, state), fields(application_id = %id))]
#[utoipa::path(
    get,
    path = "/applications/{id}/patches",
    operation_id = "patch_list_application_patches",
    tag = "patch",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<PatchResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_application_patches(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<PatchResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    super::ownership::application(&auth, &state.db, &id, Action::Read).await?;
    let _target = resolve_application_target(&state.db, &id).await?;
    let patches =
        oxploy_infra::db::services::infra::find_patches_by_application(&state.db, &id).await?;
    Ok(Json(patches.into_iter().map(PatchResponse::from).collect()))
}

/// List all patches belonging to a compose service.
#[instrument(skip(auth, state), fields(compose_id = %id))]
#[utoipa::path(
    get,
    path = "/compose/{id}/patches",
    operation_id = "patch_list_compose_patches",
    tag = "patch",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<PatchResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_compose_patches(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<PatchResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    super::ownership::compose(&auth, &state.db, &id, Action::Read).await?;
    let _target = resolve_compose_target(&state.db, &id).await?;
    let patches =
        oxploy_infra::db::services::infra::find_patches_by_compose(&state.db, &id).await?;
    Ok(Json(patches.into_iter().map(PatchResponse::from).collect()))
}

/// Optional request body for toggling a patch's enabled state.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TogglePatchRequest {
    /// Explicit target state. Omit (or send an empty body) to invert the current value.
    pub enabled: Option<bool>,
}

/// Toggle (or explicitly set) a patch's `enabled` state.
#[instrument(skip(auth, state, body), fields(patch_id = %id))]
#[utoipa::path(
    post,
    path = "/patches/{id}/toggle",
    operation_id = "patch_toggle_patch_enabled",
    tag = "patch",
    params(("id" = String, Path)),
    responses((status = OK, body = PatchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn toggle_patch_enabled(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;

    let req: TogglePatchRequest = if body.is_empty() {
        TogglePatchRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::BadRequest(format!("invalid toggle payload: {e}")))?
    };

    let patch = patch_for(&auth, &state.db, &id, Action::Update).await?;

    let next_enabled = req.enabled.unwrap_or(!patch.enabled);
    let mut active: oxploy_infra::db::entities::patch::ActiveModel = patch.into();
    active.enabled = Set(next_enabled);
    active.updated_at = Set(Some(chrono::Utc::now().to_rfc3339()));
    let updated = oxploy_infra::db::services::infra::update_patch(&state.db, active).await?;

    info!(patch_id = %id, enabled = next_enabled, "toggled patch enabled state");
    Ok(Json(PatchResponse::from(updated)))
}

/// Response returned after cloning or refreshing a patch working copy.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EnsureRepoResponse {
    pub ok: bool,
    pub entity_id: String,
    pub entity_type: String,
    pub branch: String,
    pub commit_sha: Option<String>,
}

async fn ensure_repo_for_target(
    state: &AppState,
    target: PatchTarget,
) -> Result<Json<EnsureRepoResponse>, ApiError> {
    let spec = match &target {
        PatchTarget::Application(app) => {
            resolve_app_clone_spec(&state.db, state.encryption_key.as_deref(), app).await?
        }
        PatchTarget::Compose(comp) => {
            resolve_compose_clone_spec(&state.db, state.encryption_key.as_deref(), comp).await?
        }
    };
    let entity_dir = target.entity_dir(&state.config.data_dir)?;
    let code_dir = target.code_dir(&state.config.data_dir)?;

    let clone_result = clone_working_copy(&entity_dir, &code_dir, spec).await?;

    info!(
        entity_id = %target.entity_id(),
        entity_type = target.kind().as_str(),
        branch = %clone_result.default_branch,
        commit_sha = ?clone_result.commit_sha,
        "ensured patch working copy"
    );

    Ok(Json(EnsureRepoResponse {
        ok: true,
        entity_id: target.entity_id().to_owned(),
        entity_type: target.kind().as_str().to_owned(),
        branch: clone_result.default_branch,
        commit_sha: clone_result.commit_sha,
    }))
}

/// Clone or refresh the working copy for an application's patch editor.
#[instrument(skip(auth, state), fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/applications/{id}/patches/ensure-repo",
    operation_id = "patch_ensure_application_repo",
    tag = "patch",
    params(("id" = String, Path)),
    responses((status = OK, body = EnsureRepoResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn ensure_application_repo(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<EnsureRepoResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    super::ownership::application(&auth, &state.db, &id, Action::Update).await?;
    let target = resolve_application_target(&state.db, &id).await?;
    ensure_repo_for_target(&state, target).await
}

/// Clone or refresh the working copy for a compose service's patch editor.
#[instrument(skip(auth, state), fields(compose_id = %id))]
#[utoipa::path(
    post,
    path = "/compose/{id}/patches/ensure-repo",
    operation_id = "patch_ensure_compose_repo",
    tag = "patch",
    params(("id" = String, Path)),
    responses((status = OK, body = EnsureRepoResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn ensure_compose_repo(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<EnsureRepoResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    super::ownership::compose(&auth, &state.db, &id, Action::Update).await?;
    let target = resolve_compose_target(&state.db, &id).await?;
    ensure_repo_for_target(&state, target).await
}

/// Clone or refresh the working copy addressed by patch, application, or compose ID.
#[instrument(skip(auth, state), fields(id = %id))]
#[utoipa::path(
    post,
    path = "/patches/{id}/ensure-repo",
    operation_id = "patch_ensure_repo",
    tag = "patch",
    params(("id" = String, Path)),
    responses((status = OK, body = EnsureRepoResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn ensure_repo(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<EnsureRepoResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    require_target(&auth, &state.db, &id, Action::Update).await?;
    let target = resolve_any_target(&state.db, &id).await?;
    ensure_repo_for_target(&state, target).await
}

/// Query parameters for browsing directories in a patch working copy.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct RepoDirectoriesQuery {
    pub path: Option<String>,
    pub recursive: Option<bool>,
}

/// Response for browsing a patch working copy directory.
#[derive(Debug, Serialize)]
pub struct RepoDirectoriesResponse {
    pub path: String,
    pub entries: Vec<RepoDirectoryEntry>,
}

async fn read_repo_directories_for_target(
    state: &AppState,
    target: PatchTarget,
    query: RepoDirectoriesQuery,
) -> Result<Json<RepoDirectoriesResponse>, ApiError> {
    let code_dir = target.code_dir(&state.config.data_dir)?;
    let sub_path = query.path;
    let recursive = query.recursive.unwrap_or(false);

    // Validate containment before checking repo existence so traversal always answers 400.
    let normalized = oxploy_infra::git::normalize_repo_dir_path(sub_path.as_deref())
        .map_err(|e| ApiError::BadRequest(format!("invalid directory path: {e}")))?;

    if !code_dir.is_dir() {
        return Err(ApiError::NotFound(
            "patch repository has not been initialized; call ensure-repo first".to_owned(),
        ));
    }

    let check_sub = if normalized.is_empty() { None } else { Some(normalized) };
    let joined = tokio::task::spawn_blocking(move || {
        list_repo_directory(&code_dir, check_sub.as_deref(), recursive)
    })
    .await
    .map_err(|e| ApiError::Internal(format!("directory listing task failed: {e}")))?;

    match joined {
        Ok((path, entries)) => Ok(Json(RepoDirectoriesResponse { path, entries })),
        Err(InfraError::InvalidPath(p)) => {
            Err(ApiError::BadRequest(format!("invalid directory path: {}", p.display())))
        }
        Err(InfraError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(ApiError::NotFound("directory not found in patch repository".to_owned()))
        }
        Err(e) => Err(ApiError::Internal(format!("failed to list patch repo directory: {e}"))),
    }
}

/// Browse directories in an application's patch working copy.
#[instrument(skip(auth, state), fields(application_id = %id))]
#[utoipa::path(
    get,
    path = "/applications/{id}/patches/repo-directories",
    operation_id = "patch_read_application_repo_directories",
    tag = "patch",
    params(("id" = String, Path), RepoDirectoriesQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_application_repo_directories(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoDirectoriesQuery>,
) -> Result<Json<RepoDirectoriesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    super::ownership::application(&auth, &state.db, &id, Action::Read).await?;
    let target = resolve_application_target(&state.db, &id).await?;
    read_repo_directories_for_target(&state, target, query).await
}

/// Browse directories in a compose service's patch working copy.
#[instrument(skip(auth, state), fields(compose_id = %id))]
#[utoipa::path(
    get,
    path = "/compose/{id}/patches/repo-directories",
    operation_id = "patch_read_compose_repo_directories",
    tag = "patch",
    params(("id" = String, Path), RepoDirectoriesQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_compose_repo_directories(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoDirectoriesQuery>,
) -> Result<Json<RepoDirectoriesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    super::ownership::compose(&auth, &state.db, &id, Action::Read).await?;
    let target = resolve_compose_target(&state.db, &id).await?;
    read_repo_directories_for_target(&state, target, query).await
}

/// Browse directories in a patch working copy addressed by patch, application, or compose ID.
#[instrument(skip(auth, state), fields(id = %id))]
#[utoipa::path(
    get,
    path = "/patches/{id}/repo-directories",
    operation_id = "patch_read_repo_directories",
    tag = "patch",
    params(("id" = String, Path), RepoDirectoriesQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_repo_directories(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoDirectoriesQuery>,
) -> Result<Json<RepoDirectoriesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    require_target(&auth, &state.db, &id, Action::Read).await?;
    let target = resolve_any_target(&state.db, &id).await?;
    read_repo_directories_for_target(&state, target, query).await
}

/// Query parameters for reading a file from a patch working copy.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct RepoFileQuery {
    pub path: String,
    pub raw: Option<bool>,
}

/// Response for reading a file from a patch working copy.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RepoFileResponse {
    pub path: String,
    pub content: String,
    pub patched: bool,
    pub patch_id: Option<String>,
    pub patch_type: Option<String>,
}

async fn read_repo_file_for_target(
    state: &AppState,
    target: PatchTarget,
    query: RepoFileQuery,
) -> Result<Json<RepoFileResponse>, ApiError> {
    let code_dir = target.code_dir(&state.config.data_dir)?;
    let (normalized, _contained) = contain_repo_file_path(&code_dir, &query.path)
        .map_err(|e| ApiError::BadRequest(format!("invalid file path: {e}")))?;

    let existing_patch = if query.raw.unwrap_or(false) {
        None
    } else {
        oxploy_infra::db::services::infra::find_patch_by_entity_and_file_path(
            &state.db,
            target.entity_id(),
            target.is_compose(),
            &normalized,
        )
        .await?
    };

    if let Some(ref patch) = existing_patch
        && !matches!(patch.patch_type, PatchType::Delete)
    {
        return Ok(Json(RepoFileResponse {
            path: normalized,
            content: patch.content.clone(),
            patched: true,
            patch_id: Some(patch.patch_id.clone()),
            patch_type: Some(format!("{:?}", patch.patch_type).to_lowercase()),
        }));
    }

    if !code_dir.is_dir() {
        if let Some(patch) = existing_patch {
            return Ok(Json(RepoFileResponse {
                path: normalized,
                content: String::new(),
                patched: true,
                patch_id: Some(patch.patch_id),
                patch_type: Some(format!("{:?}", patch.patch_type).to_lowercase()),
            }));
        }
        return Err(ApiError::NotFound(
            "patch repository has not been initialized; call ensure-repo first".to_owned(),
        ));
    }

    let path_for_read = normalized.clone();
    let read_res =
        tokio::task::spawn_blocking(move || read_repo_file_contained(&code_dir, &path_for_read))
            .await
            .map_err(|e| ApiError::Internal(format!("file read task failed: {e}")))?;

    match read_res {
        Ok(Some((path, content))) => Ok(Json(RepoFileResponse {
            path,
            content,
            patched: existing_patch.is_some(),
            patch_id: existing_patch.as_ref().map(|p| p.patch_id.clone()),
            patch_type: existing_patch
                .as_ref()
                .map(|p| format!("{:?}", p.patch_type).to_lowercase()),
        })),
        Ok(None) => {
            if let Some(patch) = existing_patch {
                return Ok(Json(RepoFileResponse {
                    path: normalized,
                    content: String::new(),
                    patched: true,
                    patch_id: Some(patch.patch_id),
                    patch_type: Some(format!("{:?}", patch.patch_type).to_lowercase()),
                }));
            }
            Err(ApiError::NotFound(format!("file {normalized} not found in patch repository")))
        }
        Err(InfraError::InvalidPath(p)) => {
            Err(ApiError::BadRequest(format!("invalid file path: {}", p.display())))
        }
        Err(InfraError::OperationFailed(msg)) => Err(ApiError::BadRequest(msg)),
        Err(e) => Err(ApiError::Internal(format!("failed to read patch repo file: {e}"))),
    }
}

/// Read a file from an application's patch working copy.
#[instrument(skip(auth, state), fields(application_id = %id))]
#[utoipa::path(
    get,
    path = "/applications/{id}/patches/repo-file",
    operation_id = "patch_read_application_repo_file",
    tag = "patch",
    params(("id" = String, Path), RepoFileQuery),
    responses((status = OK, body = RepoFileResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_application_repo_file(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoFileQuery>,
) -> Result<Json<RepoFileResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    super::ownership::application(&auth, &state.db, &id, Action::Read).await?;
    let target = resolve_application_target(&state.db, &id).await?;
    read_repo_file_for_target(&state, target, query).await
}

/// Read a file from a compose service's patch working copy.
#[instrument(skip(auth, state), fields(compose_id = %id))]
#[utoipa::path(
    get,
    path = "/compose/{id}/patches/repo-file",
    operation_id = "patch_read_compose_repo_file",
    tag = "patch",
    params(("id" = String, Path), RepoFileQuery),
    responses((status = OK, body = RepoFileResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_compose_repo_file(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoFileQuery>,
) -> Result<Json<RepoFileResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    super::ownership::compose(&auth, &state.db, &id, Action::Read).await?;
    let target = resolve_compose_target(&state.db, &id).await?;
    read_repo_file_for_target(&state, target, query).await
}

/// Read a file from a patch working copy addressed by patch, application, or compose ID.
#[instrument(skip(auth, state), fields(id = %id))]
#[utoipa::path(
    get,
    path = "/patches/{id}/repo-file",
    operation_id = "patch_read_repo_file",
    tag = "patch",
    params(("id" = String, Path), RepoFileQuery),
    responses((status = OK, body = RepoFileResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_repo_file(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<RepoFileQuery>,
) -> Result<Json<RepoFileResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    require_target(&auth, &state.db, &id, Action::Read).await?;
    let target = resolve_any_target(&state.db, &id).await?;
    read_repo_file_for_target(&state, target, query).await
}

/// Request body for saving an edited file as a patch.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SaveFileAsPatchRequest {
    #[garde(length(min = 1, max = 500))]
    pub file_path: String,
    #[garde(skip)]
    pub content: String,
    #[garde(skip)]
    pub patch_type: Option<String>,
}

async fn save_file_as_patch_for_target(
    state: &AppState,
    target: PatchTarget,
    body: SaveFileAsPatchRequest,
) -> Result<Json<PatchResponse>, ApiError> {
    body.validate()?;

    let code_dir = target.code_dir(&state.config.data_dir)?;
    let (normalized, resolved_file) = contain_repo_file_path(&code_dir, &body.file_path)
        .map_err(|e| ApiError::BadRequest(format!("invalid file path: {e}")))?;

    let patch_type = match body.patch_type.as_deref() {
        Some("create") => PatchType::Create,
        Some("update") => PatchType::Update,
        Some(other) => {
            return Err(ApiError::BadRequest(format!(
                "invalid patch_type '{other}': expected 'create' or 'update'"
            )));
        }
        None => {
            if code_dir.is_dir() && !resolved_file.exists() {
                PatchType::Create
            } else {
                PatchType::Update
            }
        }
    };

    // Keep the working copy synchronized when it is already materialized on disk.
    if code_dir.is_dir() {
        if let Some(parent) = resolved_file.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| ApiError::Internal(format!("failed to create dirs: {e}")))?;
        }
        tokio::fs::write(&resolved_file, &body.content)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to write working copy file: {e}")))?;
    }

    let existing = oxploy_infra::db::services::infra::find_patch_by_entity_and_file_path(
        &state.db,
        target.entity_id(),
        target.is_compose(),
        &normalized,
    )
    .await?;

    let saved = if let Some(existing_patch) = existing {
        let mut active: oxploy_infra::db::entities::patch::ActiveModel = existing_patch.into();
        active.patch_type = Set(patch_type);
        active.content = Set(body.content);
        active.updated_at = Set(Some(chrono::Utc::now().to_rfc3339()));
        oxploy_infra::db::services::infra::update_patch(&state.db, active).await?
    } else {
        let (application_id, compose_id) = match target {
            PatchTarget::Application(ref app) => (Some(app.application_id.clone()), None),
            PatchTarget::Compose(ref comp) => (None, Some(comp.compose_id.clone())),
        };
        oxploy_infra::db::services::infra::create_patch(
            &state.db,
            patch_type,
            normalized.clone(),
            body.content,
            true,
            application_id,
            compose_id,
        )
        .await?
    };

    info!(
        patch_id = %saved.patch_id,
        entity_id = %target.entity_id(),
        entity_type = target.kind().as_str(),
        file_path = %normalized,
        "saved file as patch"
    );

    Ok(Json(PatchResponse::from(saved)))
}

/// Save an edited file as a patch on an application.
#[instrument(skip(auth, state, body), fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/applications/{id}/patches/save-file",
    operation_id = "patch_save_application_file_as_patch",
    tag = "patch",
    params(("id" = String, Path)),
    request_body = SaveFileAsPatchRequest,
    responses((status = OK, body = PatchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_application_file_as_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveFileAsPatchRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    super::ownership::application(&auth, &state.db, &id, Action::Update).await?;
    let target = resolve_application_target(&state.db, &id).await?;
    save_file_as_patch_for_target(&state, target, body).await
}

/// Save an edited file as a patch on a compose service.
#[instrument(skip(auth, state, body), fields(compose_id = %id))]
#[utoipa::path(
    post,
    path = "/compose/{id}/patches/save-file",
    operation_id = "patch_save_compose_file_as_patch",
    tag = "patch",
    params(("id" = String, Path)),
    request_body = SaveFileAsPatchRequest,
    responses((status = OK, body = PatchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_compose_file_as_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveFileAsPatchRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    super::ownership::compose(&auth, &state.db, &id, Action::Update).await?;
    let target = resolve_compose_target(&state.db, &id).await?;
    save_file_as_patch_for_target(&state, target, body).await
}

/// Save an edited file as a patch addressed by patch, application, or compose ID.
#[instrument(skip(auth, state, body), fields(id = %id))]
#[utoipa::path(
    post,
    path = "/patches/{id}/save-file",
    operation_id = "patch_save_file_as_patch",
    tag = "patch",
    params(("id" = String, Path)),
    request_body = SaveFileAsPatchRequest,
    responses((status = OK, body = PatchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_file_as_patch(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveFileAsPatchRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    require_target(&auth, &state.db, &id, Action::Update).await?;
    let target = resolve_any_target(&state.db, &id).await?;
    save_file_as_patch_for_target(&state, target, body).await
}

/// Request body for marking a file for deletion as a patch.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct MarkFileForDeletionRequest {
    #[garde(length(min = 1, max = 500))]
    pub file_path: String,
}

async fn mark_file_for_deletion_for_target(
    state: &AppState,
    target: PatchTarget,
    body: MarkFileForDeletionRequest,
) -> Result<Json<PatchResponse>, ApiError> {
    body.validate()?;

    let code_dir = target.code_dir(&state.config.data_dir)?;
    let (normalized, _resolved) = contain_repo_file_path(&code_dir, &body.file_path)
        .map_err(|e| ApiError::BadRequest(format!("invalid file path: {e}")))?;

    let existing = oxploy_infra::db::services::infra::find_patch_by_entity_and_file_path(
        &state.db,
        target.entity_id(),
        target.is_compose(),
        &normalized,
    )
    .await?;

    let saved = if let Some(existing_patch) = existing {
        let mut active: oxploy_infra::db::entities::patch::ActiveModel = existing_patch.into();
        active.patch_type = Set(PatchType::Delete);
        active.content = Set(String::new());
        active.updated_at = Set(Some(chrono::Utc::now().to_rfc3339()));
        oxploy_infra::db::services::infra::update_patch(&state.db, active).await?
    } else {
        let (application_id, compose_id) = match target {
            PatchTarget::Application(ref app) => (Some(app.application_id.clone()), None),
            PatchTarget::Compose(ref comp) => (None, Some(comp.compose_id.clone())),
        };
        oxploy_infra::db::services::infra::create_patch(
            &state.db,
            PatchType::Delete,
            normalized.clone(),
            String::new(),
            true,
            application_id,
            compose_id,
        )
        .await?
    };

    info!(
        patch_id = %saved.patch_id,
        entity_id = %target.entity_id(),
        entity_type = target.kind().as_str(),
        file_path = %normalized,
        "marked file for deletion"
    );

    Ok(Json(PatchResponse::from(saved)))
}

/// Mark a file for deletion on an application.
#[instrument(skip(auth, state, body), fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/applications/{id}/patches/mark-deletion",
    operation_id = "patch_mark_application_file_for_deletion",
    tag = "patch",
    params(("id" = String, Path)),
    request_body = MarkFileForDeletionRequest,
    responses((status = OK, body = PatchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn mark_application_file_for_deletion(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MarkFileForDeletionRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    super::ownership::application(&auth, &state.db, &id, Action::Update).await?;
    let target = resolve_application_target(&state.db, &id).await?;
    mark_file_for_deletion_for_target(&state, target, body).await
}

/// Mark a file for deletion on a compose service.
#[instrument(skip(auth, state, body), fields(compose_id = %id))]
#[utoipa::path(
    post,
    path = "/compose/{id}/patches/mark-deletion",
    operation_id = "patch_mark_compose_file_for_deletion",
    tag = "patch",
    params(("id" = String, Path)),
    request_body = MarkFileForDeletionRequest,
    responses((status = OK, body = PatchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn mark_compose_file_for_deletion(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MarkFileForDeletionRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    super::ownership::compose(&auth, &state.db, &id, Action::Update).await?;
    let target = resolve_compose_target(&state.db, &id).await?;
    mark_file_for_deletion_for_target(&state, target, body).await
}

/// Mark a file for deletion addressed by patch, application, or compose ID.
#[instrument(skip(auth, state, body), fields(id = %id))]
#[utoipa::path(
    post,
    path = "/patches/{id}/mark-deletion",
    operation_id = "patch_mark_file_for_deletion",
    tag = "patch",
    params(("id" = String, Path)),
    request_body = MarkFileForDeletionRequest,
    responses((status = OK, body = PatchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn mark_file_for_deletion(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MarkFileForDeletionRequest>,
) -> Result<Json<PatchResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    require_target(&auth, &state.db, &id, Action::Update).await?;
    let target = resolve_any_target(&state.db, &id).await?;
    mark_file_for_deletion_for_target(&state, target, body).await
}

/// Optional request body for cleaning patch working copies.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CleanPatchReposRequest {
    /// When true, remove only working copies whose owning application or compose
    /// no longer exists in the database. Defaults to false (clean all).
    pub orphaned_only: Option<bool>,
    /// Clean only a specific application's working copy.
    pub application_id: Option<String>,
    /// Clean only a specific compose service's working copy.
    pub compose_id: Option<String>,
}

/// Response for cleaning patch working copies.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CleanPatchReposResponse {
    pub ok: bool,
    pub cleaned: usize,
}

async fn clean_kind_dir(
    kind_dir: &FsPath,
    keep_names: Option<&HashSet<String>>,
) -> Result<usize, ApiError> {
    if !kind_dir.is_dir() {
        return Ok(0);
    }
    let mut cleaned = 0usize;
    let mut entries = tokio::fs::read_dir(kind_dir)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to read patch repo dir: {e}")))?;

    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|e| ApiError::Internal(format!("failed to read patch repo entry: {e}")))?
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if keep_names.is_some_and(|keep| keep.contains(&name)) {
            continue;
        }
        let path = entry.path();
        let is_dir = entry.file_type().await.is_ok_and(|t| t.is_dir());
        let removed = if is_dir {
            tokio::fs::remove_dir_all(&path).await
        } else {
            tokio::fs::remove_file(&path).await
        };
        match removed {
            Ok(()) => {
                cleaned += 1;
                info!(path = %path.display(), "cleaned patch working copy");
            }
            Err(e) => {
                warn!(path = %path.display(), error = %e, "failed to clean patch working copy");
            }
        }
    }

    Ok(cleaned)
}

/// Clean cached patch working copies from disk (admin only).
///
/// Database patch records are preserved; the next `ensure-repo` call will
/// re-clone fresh working copies on demand.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/patches/clean-repos",
    operation_id = "patch_clean_patch_repos",
    tag = "patch",
    responses((status = OK, body = CleanPatchReposResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_patch_repos(
    auth: AuthUser,
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Json<CleanPatchReposResponse>, ApiError> {
    auth.require_admin()?;

    let req: CleanPatchReposRequest = if body.is_empty() {
        CleanPatchReposRequest::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| ApiError::BadRequest(format!("invalid clean-repos payload: {e}")))?
    };

    if req.application_id.is_some() && req.compose_id.is_some() {
        return Err(ApiError::BadRequest(
            "provide at most one of application_id or compose_id".to_owned(),
        ));
    }

    if let Some(ref app_id) = req.application_id {
        super::ownership::application(&auth, &state.db, app_id, Action::Delete).await?;
        let target = resolve_application_target(&state.db, app_id).await?;
        let dir = target.entity_dir(&state.config.data_dir)?;
        let cleaned = if dir.exists() {
            tokio::fs::remove_dir_all(&dir)
                .await
                .map_err(|e| ApiError::Internal(format!("failed to clean patch repo: {e}")))?;
            1
        } else {
            0
        };
        return Ok(Json(CleanPatchReposResponse { ok: true, cleaned }));
    }

    if let Some(ref compose_id) = req.compose_id {
        super::ownership::compose(&auth, &state.db, compose_id, Action::Delete).await?;
        let target = resolve_compose_target(&state.db, compose_id).await?;
        let dir = target.entity_dir(&state.config.data_dir)?;
        let cleaned = if dir.exists() {
            tokio::fs::remove_dir_all(&dir)
                .await
                .map_err(|e| ApiError::Internal(format!("failed to clean patch repo: {e}")))?;
            1
        } else {
            0
        };
        return Ok(Json(CleanPatchReposResponse { ok: true, cleaned }));
    }

    if !super::ownership::instance_wide(&auth) {
        return Err(ApiError::Forbidden(
            "only a platform administrator cleans every patch repository".to_owned(),
        ));
    }

    let root = patch_repos_root(&state.config.data_dir)
        .map_err(|e| ApiError::Internal(format!("invalid patch-repos root: {e}")))?;
    let orphaned_only = req.orphaned_only.unwrap_or(false);

    let (keep_apps, keep_composes) = if orphaned_only {
        let apps: HashSet<String> = application::Entity::find()
            .all(&state.db)
            .await?
            .into_iter()
            .map(|a| a.app_name)
            .collect();
        let composes: HashSet<String> =
            compose::Entity::find().all(&state.db).await?.into_iter().map(|c| c.app_name).collect();
        (Some(apps), Some(composes))
    } else {
        (None, None)
    };

    let mut cleaned = 0usize;
    cleaned +=
        clean_kind_dir(&root.join(PatchEntityKind::Application.as_str()), keep_apps.as_ref())
            .await?;
    cleaned +=
        clean_kind_dir(&root.join(PatchEntityKind::Compose.as_str()), keep_composes.as_ref())
            .await?;

    Ok(Json(CleanPatchReposResponse { ok: true, cleaned }))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- J-29/J-30: file_path validation at the handler boundary ----

    #[test]
    fn file_path_validation_rejects_dot_only_paths() {
        // J-29: a dot-only path resolves to the repo root itself; writing it
        // used to hit the tokio dir-write 500.
        for dot_only in [".", "./", "./.", "././."] {
            assert!(validate_patch_file_path(dot_only).is_err(), "'{dot_only}' must be rejected");
        }
    }

    #[test]
    fn file_path_validation_rejects_nul_bytes() {
        // J-30: a NUL byte used to reach Postgres and fail the insert with a
        // 500.
        assert!(validate_patch_file_path("a\0b").is_err());
        assert!(validate_patch_file_path("\0").is_err());
    }

    #[test]
    fn file_path_validation_accepts_regular_relative_paths() {
        for good in ["app.yml", "config/nginx.conf", "./nested/dir/file.txt", "a b/c.txt"] {
            assert!(validate_patch_file_path(good).is_ok(), "'{good}' must be accepted");
        }
    }

    #[test]
    fn create_patch_request_with_dot_only_path_fails_validation() {
        let req = CreatePatchRequest {
            patch_type: "update".into(),
            file_path: ".".into(),
            content: "data".into(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        // garde accepts it (length 1) — the handler-boundary check rejects it.
        assert!(req.validate().is_ok());
        assert!(validate_patch_file_path(&req.file_path).is_err());
    }

    // ---- PatchResponse (Serialize) ----

    #[test]
    fn test_patch_response_serialize_full_with_application() {
        let resp = PatchResponse {
            id: "patch-001".into(),
            patch_type: r#""update""#.into(),
            file_path: "config/nginx.conf".into(),
            content: "server { listen 80; }".into(),
            enabled: true,
            application_id: Some("app-42".into()),
            compose_id: None,
            created_at: "2025-06-15T10:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["id"], "patch-001");
        assert_eq!(json["patch_type"], r#""update""#);
        assert_eq!(json["file_path"], "config/nginx.conf");
        assert_eq!(json["content"], "server { listen 80; }");
        assert_eq!(json["enabled"], true);
        assert_eq!(json["application_id"], "app-42");
        assert_eq!(json["compose_id"], serde_json::Value::Null);
        assert_eq!(json["created_at"], "2025-06-15T10:00:00Z");
    }

    #[test]
    fn test_patch_response_serialize_full_with_compose() {
        let resp = PatchResponse {
            id: "patch-002".into(),
            patch_type: r#""create""#.into(),
            file_path: "docker-compose.override.yml".into(),
            content: "services:\n  app:\n    ports:\n      - 8080:80\n".into(),
            enabled: false,
            application_id: None,
            compose_id: Some("compose-99".into()),
            created_at: "2025-07-01T12:30:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["id"], "patch-002");
        assert_eq!(json["application_id"], serde_json::Value::Null);
        assert_eq!(json["compose_id"], "compose-99");
        assert_eq!(json["enabled"], false);
    }

    #[test]
    fn test_patch_response_serialize_minimal() {
        let resp = PatchResponse {
            id: "patch-003".into(),
            patch_type: r#""delete""#.into(),
            file_path: "old-file.txt".into(),
            content: String::new(),
            enabled: true,
            application_id: None,
            compose_id: None,
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["content"], "");
        assert_eq!(json["application_id"], serde_json::Value::Null);
        assert_eq!(json["compose_id"], serde_json::Value::Null);
    }

    // ---- CreatePatchRequest (Deserialize + Validate) ----

    #[test]
    fn test_create_patch_request_deserialize_minimal() {
        let raw = r#"{"patch_type":"update","file_path":"config/app.yml","content":"key: value"}"#;
        let req: CreatePatchRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.patch_type, "update");
        assert_eq!(req.file_path, "config/app.yml");
        assert_eq!(req.content, "key: value");
        assert!(req.enabled.is_none());
        assert!(req.application_id.is_none());
        assert!(req.compose_id.is_none());
    }

    #[test]
    fn test_create_patch_request_deserialize_full() {
        let raw = r#"{
            "patch_type":"delete",
            "file_path":"legacy.conf",
            "content":"",
            "enabled":false,
            "application_id":"app-1",
            "compose_id":"compose-1"
        }"#;
        let req: CreatePatchRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.patch_type, "delete");
        assert_eq!(req.enabled, Some(false));
        assert_eq!(req.application_id.as_deref(), Some("app-1"));
        assert_eq!(req.compose_id.as_deref(), Some("compose-1"));
    }

    #[test]
    fn test_create_patch_request_validate_valid() {
        let req = CreatePatchRequest {
            patch_type: "update".into(),
            file_path: "config/app.yml".into(),
            content: "some content".into(),
            enabled: Some(true),
            application_id: Some("app-1".into()),
            compose_id: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_patch_request_validate_empty_patch_type() {
        let req = CreatePatchRequest {
            patch_type: String::new(),
            file_path: "file.txt".into(),
            content: "data".into(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_patch_request_validate_empty_file_path() {
        let req = CreatePatchRequest {
            patch_type: "update".into(),
            file_path: String::new(),
            content: "data".into(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_patch_request_validate_empty_content() {
        let req = CreatePatchRequest {
            patch_type: "update".into(),
            file_path: "file.txt".into(),
            content: String::new(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_patch_request_validate_patch_type_too_long() {
        let req = CreatePatchRequest {
            patch_type: "a".repeat(256).into(),
            file_path: "file.txt".into(),
            content: "data".into(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_patch_request_validate_file_path_too_long() {
        let req = CreatePatchRequest {
            patch_type: "update".into(),
            file_path: "f".repeat(501).into(),
            content: "data".into(),
            enabled: None,
            application_id: None,
            compose_id: None,
        };
        assert!(req.validate().is_err());
    }

    // ---- UpdatePatchRequest (Deserialize + Validate) ----

    #[test]
    fn test_update_patch_request_deserialize_all_fields() {
        let raw = r#"{"content":"new content","enabled":true,"patch_type":"delete"}"#;
        let req: UpdatePatchRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.content.as_deref(), Some("new content"));
        assert_eq!(req.enabled, Some(true));
        assert_eq!(req.patch_type.as_deref(), Some("delete"));
    }

    #[test]
    fn test_update_patch_request_deserialize_partial() {
        let raw = r#"{"content":"updated file"}"#;
        let req: UpdatePatchRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.content.as_deref(), Some("updated file"));
        assert!(req.enabled.is_none());
        assert!(req.patch_type.is_none());
    }

    #[test]
    fn test_update_patch_request_deserialize_empty_object() {
        let raw = r#"{}"#;
        let req: UpdatePatchRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.content.is_none());
        assert!(req.enabled.is_none());
        assert!(req.patch_type.is_none());
    }

    #[test]
    fn test_update_patch_request_validate_valid() {
        let req = UpdatePatchRequest {
            content: Some("new content".into()),
            enabled: Some(true),
            patch_type: Some("update".into()),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_update_patch_request_validate_empty_content() {
        let req =
            UpdatePatchRequest { content: Some(String::new()), enabled: None, patch_type: None };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_update_patch_request_validate_patch_type_too_long() {
        let req = UpdatePatchRequest {
            content: None,
            enabled: None,
            patch_type: Some("a".repeat(256).into()),
        };
        assert!(req.validate().is_err());
    }

    // ---- ApplyPatchResponse (Serialize) ----

    #[test]
    fn test_apply_patch_response_serialize() {
        let resp = ApplyPatchResponse {
            patch_id: "patch-100".into(),
            file_path: "config/app.yml".into(),
            patch_type: r#""update""#.into(),
            message: "patch applied successfully to application".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["patch_id"], "patch-100");
        assert_eq!(json["file_path"], "config/app.yml");
        assert_eq!(json["patch_type"], r#""update""#);
        assert_eq!(json["message"], "patch applied successfully to application");
    }

    #[test]
    fn test_apply_patch_response_serialize_delete() {
        let resp = ApplyPatchResponse {
            patch_id: "patch-200".into(),
            file_path: "old-file.txt".into(),
            patch_type: r#""delete""#.into(),
            message: "patch applied successfully to compose".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["patch_type"], r#""delete""#);
        assert_eq!(json["message"], "patch applied successfully to compose");
    }
    /// P10.S39 (GIT-055): the clone spec of the API hands a git source the
    /// branch as the worker reads it: custom_git_branch as stored
    /// ("main" followed by a blank) before the shared branch.
    #[tokio::test]
    async fn clone_spec_branch_as_worker_reads() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use sea_orm::{ActiveModelTrait, EntityTrait, Set};

        let db = oxploy_test_support::db::create_test_db().await;
        let now = chrono::Utc::now().naive_utc();
        let stamp = now.format("%Y-%m-%dT%H:%M:%S%.fZ").to_string();
        oxploy_infra::db::entities::user::ActiveModel {
            id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_owned()),
            first_name: Set("Test".to_owned()),
            last_name: Set("Patch".to_owned()),
            is_registered: Set(true),
            expiration_date: Set("2099-12-31".to_owned()),
            created_at_text: Set(now.to_string()),
            created_at_ts: Set(now),
            two_factor_enabled: Set(None),
            email: Set("patch@api.test".to_owned()),
            email_verified: Set(true),
            image: Set(None),
            banned: Set(None),
            ban_expires: Set(None),
            ban_reason: Set(None),
            updated_at: Set(now),
            role: Set("admin".to_owned()),
            enable_paid_features: Set(false),
            allow_impersonation: Set(false),
            enable_enterprise_features: Set(false),
            license_key: Set(None),
            is_valid_enterprise_license: Set(false),
            stripe_customer_id: Set(None),
            stripe_subscription_id: Set(None),
            servers_quantity: Set(0),
            send_invoice_notifications: Set(false),
            is_enterprise_cloud: Set(false),
            bookmarked_templates: Set(None),
            onboarding_completed_at: Set(None),
            force_password_reset: Set(false),
        }
        .insert(&db)
        .await
        .unwrap();
        oxploy_infra::db::entities::organization::ActiveModel {
            id: Set("org-patch39".to_owned()),
            name: Set("Patch Org".to_owned()),
            slug: Set(None),
            logo: Set(None),
            created_at: Set(now),
            metadata: Set(None),
            owner_id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_owned()),
            default_role: Set(None),
        }
        .insert(&db)
        .await
        .unwrap();
        oxploy_infra::db::entities::project::ActiveModel {
            project_id: Set("prj-patch39".to_owned()),
            name: Set("Patch Project".to_owned()),
            description: Set(None),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp.clone()),
            organization_id: Set("org-patch39".to_owned()),
            env: Set(String::new()),
        }
        .insert(&db)
        .await
        .unwrap();
        oxploy_infra::db::entities::environment::ActiveModel {
            environment_id: Set("env-patch39".to_owned()),
            name: Set("production".to_owned()),
            description: Set(None),
            created_at: Set(stamp.clone()),
            env: Set(String::new()),
            project_id: Set("prj-patch39".to_owned()),
            is_default: Set(true),
        }
        .insert(&db)
        .await
        .unwrap();

        use oxploy_infra::db::entities::enums::{
            ApplicationStatus, BuildType, CertificateType, ComposeType, SourceType,
            SourceTypeCompose,
        };
        oxploy_infra::db::entities::application::ActiveModel {
            application_id: Set("app-patch39".to_owned()),
            name: Set("patch39-app".to_owned()),
            app_name: Set("patch39-app".to_owned()),
            source_type: Set(SourceType::Git),
            build_type: Set(BuildType::Nixpacks),
            application_status: Set(ApplicationStatus::Idle),
            preview_certificate_type: Set(CertificateType::None),
            replicas: Set(1),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp.clone()),
            environment_id: Set("env-patch39".to_owned()),
            custom_git_url: Set(Some("https://git.example.com/acme/api.git".to_owned())),
            custom_git_branch: Set(Some("main ".to_owned())),
            branch: Set(Some("dev".to_owned())),
            ..Default::default()
        }
        .insert(&db)
        .await
        .unwrap();
        let app = oxploy_infra::db::entities::application::Entity::find_by_id("app-patch39")
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        let spec = resolve_app_clone_spec(&db, None, &app).await.unwrap();
        assert_eq!(spec.options.branch.as_deref(), Some("main "));

        oxploy_infra::db::entities::compose::ActiveModel {
            compose_id: Set("cmp-patch39".to_owned()),
            name: Set("patch39-compose".to_owned()),
            app_name: Set("patch39-compose".to_owned()),
            compose_file: Set(String::new()),
            source_type: Set(SourceTypeCompose::Git),
            compose_type: Set(ComposeType::DockerCompose),
            compose_status: Set(ApplicationStatus::Idle),
            environment_id: Set("env-patch39".to_owned()),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp),
            command: Set(String::new()),
            compose_path: Set(String::new()),
            suffix: Set(String::new()),
            custom_git_url: Set(Some("https://git.example.com/acme/api.git".to_owned())),
            custom_git_branch: Set(Some("main ".to_owned())),
            branch: Set(Some("dev".to_owned())),
            ..Default::default()
        }
        .insert(&db)
        .await
        .unwrap();
        let compose = oxploy_infra::db::entities::compose::Entity::find_by_id("cmp-patch39")
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        let spec = resolve_compose_clone_spec(&db, None, &compose).await.unwrap();
        assert_eq!(spec.options.branch.as_deref(), Some("main "));
    }
    async fn seed_patch_git(
        db: &sea_orm::DatabaseConnection,
        source: oxploy_infra::db::entities::enums::SourceType,
        custom_url: Option<&str>,
        repository: Option<&str>,
        custom_branch: Option<&str>,
        branch: Option<&str>,
        gitlab_branch: Option<&str>,
    ) -> oxploy_infra::db::entities::application::Model {
        use oxploy_infra::db::entities::{
            application,
            enums::{ApplicationStatus, BuildType, CertificateType},
            environment, organization, project,
        };
        use sea_orm::{ActiveModelTrait, Set};
        let now = chrono::Utc::now().naive_utc();
        let stamp = now.format("%Y-%m-%dT%H:%M:%S%.fZ").to_string();
        organization::ActiveModel {
            id: Set("org-patch47".to_owned()),
            name: Set("Patch Org".to_owned()),
            slug: Set(None),
            logo: Set(None),
            created_at: Set(now),
            metadata: Set(None),
            owner_id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_owned()),
            default_role: Set(None),
        }
        .insert(db)
        .await
        .unwrap();
        project::ActiveModel {
            project_id: Set("prj-patch47".to_owned()),
            name: Set("Patch Project".to_owned()),
            description: Set(None),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp.clone()),
            organization_id: Set("org-patch47".to_owned()),
            env: Set(String::new()),
        }
        .insert(db)
        .await
        .unwrap();
        environment::ActiveModel {
            environment_id: Set("env-patch47".to_owned()),
            name: Set("production".to_owned()),
            description: Set(None),
            created_at: Set(stamp.clone()),
            env: Set(String::new()),
            project_id: Set("prj-patch47".to_owned()),
            is_default: Set(true),
        }
        .insert(db)
        .await
        .unwrap();
        application::ActiveModel {
            application_id: Set("app-patch47".to_owned()),
            name: Set("patch47-app".to_owned()),
            app_name: Set("patch47-app".to_owned()),
            source_type: Set(source),
            build_type: Set(BuildType::Nixpacks),
            application_status: Set(ApplicationStatus::Idle),
            preview_certificate_type: Set(CertificateType::None),
            replicas: Set(1),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp),
            environment_id: Set("env-patch47".to_owned()),
            owner: Set(Some("acme".to_owned())),
            custom_git_url: Set(custom_url.map(str::to_owned)),
            repository: Set(repository.map(str::to_owned)),
            custom_git_branch: Set(custom_branch.map(str::to_owned)),
            branch: Set(branch.map(str::to_owned)),
            gitlab_branch: Set(gitlab_branch.map(str::to_owned)),
            ..Default::default()
        }
        .insert(db)
        .await
        .unwrap()
    }

    async fn seed_patch_user(db: &sea_orm::DatabaseConnection) {
        use oxploy_infra::db::entities::user;
        use sea_orm::{ActiveModelTrait, Set};
        let now = chrono::Utc::now().naive_utc();
        user::ActiveModel {
            id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_owned()),
            first_name: Set("Test".to_owned()),
            last_name: Set("Patch".to_owned()),
            is_registered: Set(true),
            expiration_date: Set("2099-12-31".to_owned()),
            created_at_text: Set(now.to_string()),
            created_at_ts: Set(now),
            two_factor_enabled: Set(None),
            email: Set("patch47@api.test".to_owned()),
            email_verified: Set(true),
            image: Set(None),
            banned: Set(None),
            ban_expires: Set(None),
            ban_reason: Set(None),
            updated_at: Set(now),
            role: Set("admin".to_owned()),
            enable_paid_features: Set(false),
            allow_impersonation: Set(false),
            enable_enterprise_features: Set(false),
            license_key: Set(None),
            is_valid_enterprise_license: Set(false),
            stripe_customer_id: Set(None),
            stripe_subscription_id: Set(None),
            servers_quantity: Set(0),
            send_invoice_notifications: Set(false),
            is_enterprise_cloud: Set(false),
            bookmarked_templates: Set(None),
            onboarding_completed_at: Set(None),
            force_password_reset: Set(false),
        }
        .insert(db)
        .await
        .unwrap();
    }

    /// P10.S47 (GIT-063): the clone spec refuses a file:// address in
    /// custom_git_url or in the shared repository (400), hands an ssh://
    /// custom URL through, and a non-empty file:// custom URL wins over a
    /// shared repository naming its own address.
    #[tokio::test]
    async fn clone_spec_refuses_file_url() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use oxploy_infra::db::entities::enums::SourceType;

        let db = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db).await;

        let app = seed_patch_git(
            &db,
            SourceType::Git,
            Some("file:///srv/git/project.git"),
            None,
            None,
            Some("main"),
            None,
        )
        .await;
        let err = resolve_app_clone_spec(&db, None, &app)
            .await
            .err()
            .expect("clone spec should refuse the file:// URL");
        assert!(matches!(err, ApiError::BadRequest(_)), "{err:?}");

        let db2 = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db2).await;
        let app = seed_patch_git(
            &db2,
            SourceType::Git,
            None,
            Some("file:///srv/git/project.git"),
            None,
            Some("main"),
            None,
        )
        .await;
        let err = resolve_app_clone_spec(&db2, None, &app)
            .await
            .err()
            .expect("clone spec should refuse the file:// URL");
        assert!(matches!(err, ApiError::BadRequest(_)), "{err:?}");

        let db3 = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db3).await;
        let app = seed_patch_git(
            &db3,
            SourceType::Git,
            Some("ssh://git@git.example.com/group/project.git"),
            None,
            None,
            Some("main"),
            None,
        )
        .await;
        let spec = resolve_app_clone_spec(&db3, None, &app).await.unwrap();
        assert_eq!(spec.repo_url, "ssh://git@git.example.com/group/project.git");

        let db4 = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db4).await;
        let app = seed_patch_git(
            &db4,
            SourceType::Git,
            Some("file:///srv/git/project.git"),
            Some("https://github.com/acme/api.git"),
            None,
            Some("main"),
            None,
        )
        .await;
        let err = resolve_app_clone_spec(&db4, None, &app)
            .await
            .err()
            .expect("clone spec should refuse the file:// URL");
        assert!(matches!(err, ApiError::BadRequest(_)), "{err:?}");
    }

    /// P10.S48 (GIT-064): the clone spec hands the shared branch of a
    /// host source as stored ("dev" followed by a blank) where the
    /// column of its host holds nothing, a host branch trimmed where it
    /// holds something, and a github source reads its branch as stored.
    #[tokio::test]
    async fn clone_spec_shared_branch_as_worker_reads() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use oxploy_infra::db::entities::enums::SourceType;

        let db = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db).await;
        let app = seed_patch_git(
            &db,
            SourceType::Gitlab,
            None,
            Some("api"),
            None,
            Some("dev "),
            Some(""),
        )
        .await;
        let spec = resolve_app_clone_spec(&db, None, &app).await.unwrap();
        assert_eq!(spec.options.branch.as_deref(), Some("dev "));

        let db2 = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db2).await;
        let app = seed_patch_git(
            &db2,
            SourceType::Gitlab,
            None,
            Some("api"),
            None,
            Some("main"),
            Some("devx "),
        )
        .await;
        let spec = resolve_app_clone_spec(&db2, None, &app).await.unwrap();
        assert_eq!(spec.options.branch.as_deref(), Some("devx"));

        let db3 = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db3).await;
        let mut app =
            seed_patch_git(&db3, SourceType::Github, None, Some("api"), None, Some("main "), None)
                .await;
        app.owner = Some("acme".to_owned());
        let spec = resolve_app_clone_spec(&db3, None, &app).await.unwrap();
        assert_eq!(spec.options.branch.as_deref(), Some("main "));
    }
    /// P10.S52 (GIT-068): the clone spec refuses a file:// base in the
    /// custom_git_url of a gitea application or compose naming no
    /// account, hands an https:// base through as the address base, and
    /// clones from the account's Gitea where one is named whatever the
    /// custom_git_url holds.
    #[tokio::test]
    async fn clone_spec_refuses_file_gitea_base() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use oxploy_infra::db::entities::enums::{ComposeType, SourceType, SourceTypeCompose};
        use sea_orm::{ActiveModelTrait, Set};

        let db = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db).await;
        let app = seed_patch_git(
            &db,
            SourceType::Gitea,
            Some("file:///srv/git"),
            Some("api"),
            None,
            Some("main"),
            None,
        )
        .await;
        let err = resolve_app_clone_spec(&db, None, &app)
            .await
            .err()
            .expect("file:// gitea base accepted");
        assert!(matches!(err, ApiError::BadRequest(_)), "{err:?}");

        // https base handed through (app mutated, no DB write needed).
        let mut app = app.clone();
        app.custom_git_url = Some("https://gitea.example.com".to_owned());
        let spec = resolve_app_clone_spec(&db, None, &app).await.unwrap();
        assert_eq!(spec.repo_url, "https://gitea.example.com/acme/api.git");

        // Empty base: the same default address as before.
        app.custom_git_url = None;
        let spec = resolve_app_clone_spec(&db, None, &app).await.unwrap();
        assert_eq!(spec.repo_url, "https://gitea.example.com/acme/api.git");

        // Naming an account: cloned from that Gitea whatever the base holds.
        let future: i32 = (chrono::Utc::now().timestamp() + 3600).try_into().unwrap();
        oxploy_infra::db::entities::git_provider::ActiveModel {
            git_provider_id: Set("gp-patch47".to_owned()),
            name: Set("gp-patch47".to_owned()),
            provider_type: Set(oxploy_infra::db::entities::enums::GitProviderType::Gitea),
            created_at: Set(chrono::Utc::now().to_rfc3339()),
            organization_id: Set("org-patch47".to_owned()),
            user_id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_owned()),
            shared_with_organization: Set(false),
            broken_reason: Set(None),
            broken_at: Set(None),
        }
        .insert(&db)
        .await
        .unwrap();
        oxploy_infra::db::entities::gitea::ActiveModel {
            gitea_id: Set("gt-s52".to_owned()),
            gitea_url: Set("https://gitea.example.com".to_owned()),
            gitea_internal_url: Set(None),
            redirect_uri: Set(None),
            client_id: Set(None),
            client_secret: Set(None),
            git_provider_id: Set("gp-patch47".to_owned()),
            access_token: Set(Some("gt-s52-token".to_owned())),
            refresh_token: Set(None),
            expires_at: Set(Some(future)),
            scopes: Set(None),
            last_authenticated_at: Set(None),
        }
        .insert(&db)
        .await
        .unwrap();
        app.custom_git_url = Some("file:///srv/git".to_owned());
        app.gitea_id = Some("gt-s52".to_owned());
        let spec = resolve_app_clone_spec(&db, None, &app).await.unwrap();
        assert_eq!(spec.repo_url, "https://gitea.example.com/acme/api.git");

        // A gitea compose naming no account is refused the same way.
        let stamp = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.fZ").to_string();
        oxploy_infra::db::entities::compose::ActiveModel {
            compose_id: Set("cmp-s52".to_owned()),
            name: Set("s52-compose".to_owned()),
            app_name: Set("s52-compose".to_owned()),
            compose_file: Set(String::new()),
            source_type: Set(SourceTypeCompose::Gitea),
            compose_type: Set(ComposeType::DockerCompose),
            compose_status: Set(oxploy_infra::db::entities::enums::ApplicationStatus::Idle),
            environment_id: Set("env-patch47".to_owned()),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp),
            command: Set(String::new()),
            compose_path: Set(String::new()),
            suffix: Set(String::new()),
            custom_git_url: Set(Some("file:///srv/git".to_owned())),
            owner: Set(Some("acme".to_owned())),
            repository: Set(Some("api".to_owned())),
            branch: Set(Some("main".to_owned())),
            ..Default::default()
        }
        .insert(&db)
        .await
        .unwrap();
        let compose = oxploy_infra::db::entities::compose::Entity::find_by_id("cmp-s52")
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        let err = resolve_compose_clone_spec(&db, None, &compose)
            .await
            .err()
            .expect("file:// gitea compose base accepted");
        assert!(matches!(err, ApiError::BadRequest(_)), "{err:?}");
    }
    /// P10.S53 (GIT-069): the clone spec hands a host source the shared
    /// owner and repository as stored (blanks kept) where the columns of
    /// its host hold nothing, and a column of the host trimmed where it
    /// holds something. A github source reads its shared two as stored.
    #[tokio::test]
    async fn clone_spec_shared_owner_as_worker_reads() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use oxploy_infra::db::entities::enums::SourceType;

        let db = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db).await;
        let mut app =
            seed_patch_git(&db, SourceType::Gitlab, None, Some(" api "), None, Some("main"), None)
                .await;
        app.owner = Some("acme ".to_owned());
        let spec = resolve_app_clone_spec(&db, None, &app).await.unwrap();
        assert_eq!(
            spec.repo_url, "https://gitlab.com/acme / api .git",
            "shared owner/repository not read as stored"
        );

        // A column of the host that holds something wins, trimmed.
        app.gitlab_path_namespace = Some("group ".to_owned());
        app.gitlab_repository = Some("proj ".to_owned());
        let spec = resolve_app_clone_spec(&db, None, &app).await.unwrap();
        assert_eq!(spec.repo_url, "https://gitlab.com/group/proj.git");

        // Github reads its shared owner and repository as stored, in
        // the address and in the username alike.
        let db2 = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db2).await;
        let mut app =
            seed_patch_git(&db2, SourceType::Github, None, Some(" api "), None, Some("main"), None)
                .await;
        app.owner = Some("acme ".to_owned());
        let spec = resolve_app_clone_spec(&db2, None, &app).await.unwrap();
        assert_eq!(spec.repo_url, "https://github.com/acme / api .git");
        assert_eq!(spec.auth.username.as_deref(), Some("acme "));
    }

    /// P10.S55 (GIT-071, API half): the clone spec of a gitlab compose
    /// whose repository is a URL of its own hands that address, with
    /// the account token where it stands on the account's GitLab and
    /// without it on another host; a plain name builds on the instance.
    #[tokio::test]
    async fn compose_clone_spec_own_repository() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use oxploy_infra::db::entities::enums::{ComposeType, GitProviderType, SourceTypeCompose};
        use sea_orm::{ActiveModelTrait, Set};

        let db = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db).await;
        let mut app = seed_patch_git(
            &db,
            oxploy_infra::db::entities::enums::SourceType::Gitlab,
            None,
            Some("api"),
            None,
            Some("main"),
            None,
        )
        .await;
        app.owner = Some("acme".to_owned());
        // The application seed made the org/project/env; compose below
        // hangs off the same environment.
        oxploy_infra::db::entities::git_provider::ActiveModel {
            git_provider_id: Set("gp-s55".to_owned()),
            name: Set("gp-s55".to_owned()),
            provider_type: Set(GitProviderType::Gitlab),
            created_at: Set(chrono::Utc::now().to_rfc3339()),
            organization_id: Set("org-patch47".to_owned()),
            user_id: Set("01ARZ3NDEKTSV4RRFFQ69G5FAV".to_owned()),
            shared_with_organization: Set(false),
            broken_reason: Set(None),
            broken_at: Set(None),
        }
        .insert(&db)
        .await
        .unwrap();
        let future: i32 = (chrono::Utc::now().timestamp() + 3600).try_into().unwrap();
        oxploy_infra::db::entities::gitlab::ActiveModel {
            gitlab_id: Set("gl-s55".to_owned()),
            gitlab_url: Set("https://gitlab.example.com".to_owned()),
            gitlab_internal_url: Set(None),
            application_id: Set(None),
            redirect_uri: Set(None),
            secret: Set(None),
            access_token: Set(Some("gl-s55-token".to_owned())),
            refresh_token: Set(None),
            group_name: Set(None),
            expires_at: Set(Some(future)),
            git_provider_id: Set("gp-s55".to_owned()),
        }
        .insert(&db)
        .await
        .unwrap();

        let stamp = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.fZ").to_string();
        let make_compose = |repository: String| oxploy_infra::db::entities::compose::ActiveModel {
            compose_id: Set("cmp-s55".to_owned()),
            name: Set("s55-compose".to_owned()),
            app_name: Set("s55-compose".to_owned()),
            compose_file: Set(String::new()),
            source_type: Set(SourceTypeCompose::Gitlab),
            compose_type: Set(ComposeType::DockerCompose),
            compose_status: Set(oxploy_infra::db::entities::enums::ApplicationStatus::Idle),
            environment_id: Set("env-patch47".to_owned()),
            created_at: Set(stamp.clone()),
            updated_at: Set(stamp.clone()),
            command: Set(String::new()),
            compose_path: Set(String::new()),
            suffix: Set(String::new()),
            gitlab_repository: Set(Some(repository)),
            gitlab_id: Set(Some("gl-s55".to_owned())),
            owner: Set(Some("group".to_owned())),
            ..Default::default()
        };
        let compose = make_compose("https://git.example.com/group/project.git".to_owned())
            .insert(&db)
            .await
            .unwrap();
        let spec = resolve_compose_clone_spec(&db, None, &compose).await.unwrap();
        assert_eq!(spec.repo_url, "https://git.example.com/group/project.git");
        assert_eq!(spec.auth.password, None, "token given to a clone on another host");

        let mut compose = compose.clone();
        compose.gitlab_repository = Some("https://gitlab.example.com/group/project.git".to_owned());
        let spec = resolve_compose_clone_spec(&db, None, &compose).await.unwrap();
        assert_eq!(spec.repo_url, "https://gitlab.example.com/group/project.git");
        assert_eq!(spec.auth.password.as_deref(), Some("gl-s55-token"));

        compose.gitlab_repository = Some("project".to_owned());
        compose.gitlab_path_namespace = Some("group".to_owned());
        let spec = resolve_compose_clone_spec(&db, None, &compose).await.unwrap();
        assert_eq!(spec.repo_url, "https://gitlab.example.com/group/project.git");
        assert_eq!(spec.auth.password.as_deref(), Some("gl-s55-token"));
    }
    /// P10.S56 (GIT-072, API half): the clone spec of a github
    /// application whose repository is a URL of its own hands that
    /// address; a plain name builds on github.com.
    #[tokio::test]
    async fn github_clone_spec_own_repository() {
        if oxploy_test_support::skip_without_database().await {
            return;
        }
        use oxploy_infra::db::entities::enums::SourceType;

        let db = oxploy_test_support::db::create_test_db().await;
        seed_patch_user(&db).await;
        let mut app = seed_patch_git(
            &db,
            SourceType::Github,
            None,
            Some("https://github.com/acme/api.git"),
            None,
            Some("main"),
            None,
        )
        .await;
        app.owner = Some("acme".to_owned());
        let spec = resolve_app_clone_spec(&db, None, &app).await.unwrap();
        assert_eq!(spec.repo_url, "https://github.com/acme/api.git");

        app.repository = Some("api".to_owned());
        let spec = resolve_app_clone_spec(&db, None, &app).await.unwrap();
        assert_eq!(spec.repo_url, "https://github.com/acme/api.git");
    }
}
