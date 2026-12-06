//! Build presets (BLD-024, P05.S15): what a repository says about how to
//! build the application in it.
//!
//! The detection clones the application's repository, as the patch editor
//! clones it, into a directory that is removed afterwards, and reads the
//! small files that name a framework. What it answers is the settings to
//! prefill the application's build form with; nothing is saved until the
//! application is updated with them.

#![allow(missing_docs)]

use std::path::Path as FsPath;

use axum::{
    Json,
    extract::{Path, State},
};
use oxploy_domain::build_preset::BuildPreset;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::git::clone_repository;
use serde::Deserialize;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::patch::{PatchCloneSpec, resolve_app_clone_spec};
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

/// Clone into `dir` and detect in `build_path` of the clone.
async fn detect_in(
    dir: &FsPath,
    spec: PatchCloneSpec,
    build_path: &str,
) -> Result<BuildPreset, ApiError> {
    let clone_dir = dir.join("repo");
    let options = spec.options;
    let (repo_url, auth) = (spec.repo_url, spec.auth);
    tokio::task::spawn_blocking(move || clone_repository(&repo_url, &clone_dir, &auth, &options))
        .await
        .map_err(|e| ApiError::Internal(format!("detection clone task failed: {e}")))?
        .map_err(|e| ApiError::Upstream(format!("failed to clone the repository: {e}")))?;

    let root = dir.join("repo");
    let build_path = build_path.to_owned();
    tokio::task::spawn_blocking(move || oxploy_jobs::preset::detect_repo(&root, &build_path))
        .await
        .map_err(|e| ApiError::Internal(format!("detection task failed: {e}")))?
        .map_err(|e| ApiError::BadRequest(e.to_string()))
}
