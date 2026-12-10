//! Build presets (BLD-024, P05.S15): what a repository says about how to
//! build the application in it.
//!
//! The detection clones the application's repository, as the patch editor
//! clones it, into a directory that is removed afterwards, and reads the
//! small files that name a framework. What it answers is the settings to
//! prefill the application's build form with; nothing is saved until the
//! application is updated with them.
//!
//! `POST /applications/{id}/env-vars/prefill` and
//! `POST /compose/{id}/env-vars/prefill` read the example environment of the
//! repository (P15.S06, ENV-012): the `.env.example`-style file directly
//! inside the directory of the resource. They answer its names, with the
//! value the file holds and its comment, to prefill the form of the
//! variables; nothing is stored until the variables are saved.

#![allow(missing_docs)]

use std::path::Path as FsPath;

use axum::{
    Json,
    extract::{Path, State},
};
use oxploy_domain::build_preset::BuildPreset;
use oxploy_domain::env_example::EnvExample;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::git::clone_repository;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::patch::{PatchCloneSpec, resolve_app_clone_spec, resolve_compose_clone_spec};
use crate::state::AppState;

/// The body of `POST /applications/{id}/detect-preset`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DetectPresetRequest {
    /// The directory to detect in, relative to the root of the repository;
    /// the application's `buildPath` when left out.
    pub build_path: Option<String>,
}

/// `POST /applications/{id}/detect-preset`: detect the framework and the
/// layout of the application's repository.
///
/// Answers the builder, the commands and the build path to prefill. The
/// clone is removed whatever happens. Only a git-backed application can be
/// detected: an application that runs an image or an uploaded archive has
/// no repository to read, which is a `400`.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/applications/{id}/detect-preset",
    operation_id = "preset_detect_preset",
    tag = "preset",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn detect_preset(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<DetectPresetRequest>>,
) -> Result<Json<BuildPreset>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let application = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    let spec =
        resolve_app_clone_spec(&state.db, state.encryption_key.as_deref(), &application).await?;
    let build_path =
        body.and_then(|Json(body)| body.build_path).or(application.build_path).unwrap_or_default();

    let checkout = tempfile::Builder::new().prefix("oxploy-preset-").tempdir().map_err(|e| {
        ApiError::Internal(format!("failed to make a directory for the detection: {e}"))
    })?;
    let preset = detect_in(checkout.path(), spec, &build_path).await;
    drop(checkout);
    preset.map(Json)
}

/// Clone the repository of `spec` into `dir`.
async fn clone_into(dir: &FsPath, spec: PatchCloneSpec) -> Result<(), ApiError> {
    let clone_dir = dir.join("repo");
    let options = spec.options;
    let (repo_url, auth) = (spec.repo_url, spec.auth);
    tokio::task::spawn_blocking(move || clone_repository(&repo_url, &clone_dir, &auth, &options))
        .await
        .map_err(|e| ApiError::Internal(format!("detection clone task failed: {e}")))?
        .map_err(|e| ApiError::Upstream(format!("failed to clone the repository: {e}")))
        .map(|_| ())
}

/// Clone into `dir` and detect in `build_path` of the clone.
async fn detect_in(
    dir: &FsPath,
    spec: PatchCloneSpec,
    build_path: &str,
) -> Result<BuildPreset, ApiError> {
    clone_into(dir, spec).await?;

    let root = dir.join("repo");
    let build_path = build_path.to_owned();
    tokio::task::spawn_blocking(move || oxploy_jobs::preset::detect_repo(&root, &build_path))
        .await
        .map_err(|e| ApiError::Internal(format!("detection task failed: {e}")))?
        .map_err(|e| ApiError::BadRequest(e.to_string()))
}

/// One variable of the example environment, as the prefill answers it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PrefillEnvVariable {
    /// Variable name.
    pub key: String,
    /// The value the file holds: a placeholder or a default, often empty.
    pub value: String,
    /// The comment lines written right above the variable in the file.
    pub description: Option<String>,
    /// The resource already has a variable of that name: the value it has is
    /// kept where the prefilled one is not saved over it.
    pub exists: bool,
}

/// The answer of the prefill routes.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PrefillEnvResponse {
    /// The file the names were read from, relative to the root of the
    /// repository; `null` when the directory has none.
    pub file: Option<String>,
    /// The variables, in the order of the file. Empty when there is no file.
    pub variables: Vec<PrefillEnvVariable>,
}

/// The body of the prefill route of an application.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PrefillEnvRequest {
    /// The directory to read, relative to the root of the repository; the
    /// application's `buildPath` when left out.
    pub build_path: Option<String>,
}

/// Clone into `dir` and read the example environment of `app_dir` of the
/// clone.
async fn env_example_in(
    dir: &FsPath,
    spec: PatchCloneSpec,
    app_dir: &str,
) -> Result<Option<EnvExample>, ApiError> {
    clone_into(dir, spec).await?;
    let root = dir.join("repo");
    let app_dir = app_dir.to_owned();
    tokio::task::spawn_blocking(move || oxploy_jobs::preset::env_example_in(&root, &app_dir))
        .await
        .map_err(|e| ApiError::Internal(format!("prefill task failed: {e}")))
}

/// The answer of a prefill: the variables of the file, each with whether the
/// resource has one of that name already.
fn prefill_answer(
    example: Option<EnvExample>,
    existing: impl IntoIterator<Item = String>,
) -> PrefillEnvResponse {
    let existing: Vec<String> = existing.into_iter().collect();
    let Some(example) = example else {
        return PrefillEnvResponse { file: None, variables: Vec::new() };
    };
    let variables = example
        .variables
        .into_iter()
        .map(|variable| PrefillEnvVariable {
            exists: existing.contains(&variable.key),
            key: variable.key,
            value: variable.value,
            description: variable.description,
        })
        .collect();
    PrefillEnvResponse { file: Some(example.path), variables }
}

/// A directory for a clone, which is removed with it.
fn checkout() -> Result<tempfile::TempDir, ApiError> {
    tempfile::Builder::new()
        .prefix("oxploy-prefill-")
        .tempdir()
        .map_err(|e| ApiError::Internal(format!("failed to make a directory for the prefill: {e}")))
}

/// `POST /applications/{id}/env-vars/prefill`: the names of the example
/// environment of the application's repository, to prefill its variables.
///
/// The file is the one directly inside `buildPath` of the clone, or of the
/// root of the repository when the application has none. A repository without
/// one answers no file and no variable. The clone is removed whatever
/// happens, and nothing is stored.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/applications/{id}/env-vars/prefill",
    operation_id = "preset_prefill_application_env",
    tag = "preset",
    params(("id" = String, Path)),
    responses((status = OK, body = PrefillEnvResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn prefill_application_env(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<PrefillEnvRequest>>,
) -> Result<Json<PrefillEnvResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let application = oxploy_infra::db::services::core::find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    let spec =
        resolve_app_clone_spec(&state.db, state.encryption_key.as_deref(), &application).await?;
    let dir =
        body.and_then(|Json(body)| body.build_path).or(application.build_path).unwrap_or_default();

    let checkout = checkout()?;
    let example = env_example_in(checkout.path(), spec, &dir).await;
    drop(checkout);
    let example = example?;
    let resource = super::env_vars::Resource::Application;
    let blob = variables_of(&state, resource, &id).await?;
    let existing = super::env_vars::current(&state, resource, &id, false, blob.as_deref()).await?;
    let names = existing.into_iter().map(|record| record.key);
    Ok(Json(prefill_answer(example, names)))
}

/// The `env` blob of the variables of the resource.
async fn variables_of(
    state: &AppState,
    resource: super::env_vars::Resource,
    id: &str,
) -> Result<Option<String>, ApiError> {
    super::env_vars::load(state, resource, id).await.map(|(_, blob)| blob)
}

/// `POST /compose/{id}/env-vars/prefill`: the names of the example
/// environment of the compose's repository, to prefill its variables.
///
/// The file is the one directly inside the directory of the compose file, or
/// of the root of the repository when the compose file is there.
#[instrument(skip_all, fields(compose_id = %id))]
#[utoipa::path(
    post,
    path = "/compose/{id}/env-vars/prefill",
    operation_id = "preset_prefill_compose_env",
    tag = "preset",
    params(("id" = String, Path)),
    responses((status = OK, body = PrefillEnvResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn prefill_compose_env(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<PrefillEnvResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let compose = oxploy_infra::db::services::core::find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
    let spec =
        resolve_compose_clone_spec(&state.db, state.encryption_key.as_deref(), &compose).await?;
    let dir = FsPath::new(&compose.compose_file)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(String::new, |parent| parent.to_string_lossy().into_owned());

    let checkout = checkout()?;
    let example = env_example_in(checkout.path(), spec, &dir).await;
    drop(checkout);
    let example = example?;
    let resource = super::env_vars::Resource::Compose;
    let blob = variables_of(&state, resource, &id).await?;
    let existing = super::env_vars::current(&state, resource, &id, false, blob.as_deref()).await?;
    let names = existing.into_iter().map(|record| record.key);
    Ok(Json(prefill_answer(example, names)))
}
