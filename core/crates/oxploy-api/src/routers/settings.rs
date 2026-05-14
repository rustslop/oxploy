//! Platform settings endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]
use axum::{extract::State, Json};
use garde::Validate;
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Response for platform settings.
#[derive(Debug, Serialize)]
pub struct SettingsResponse {
    pub server_ip: Option<String>,
    pub host: Option<String>,
    pub https: bool,
    pub lets_encrypt_email: Option<String>,
    pub enable_docker_cleanup: bool,
    pub traefik_dashboard: Option<bool>,
}

/// Request body for updating platform settings.
#[derive(Debug, Deserialize, Validate)]
pub struct UpdateSettingsRequest {
    #[garde(skip)]
    pub registry_url: Option<String>,
    #[garde(skip)]
    pub docker_socket: Option<String>,
    #[garde(skip)]
    pub data_dir: Option<String>,
    #[garde(skip)]
    pub traefik_dashboard: Option<bool>,
    #[garde(skip)]
    pub server_ip: Option<String>,
    #[garde(url)]
    pub host: Option<String>,
    #[garde(skip)]
    pub https: Option<bool>,
    #[garde(email)]
    pub lets_encrypt_email: Option<String>,
    #[garde(skip)]
    pub enable_docker_cleanup: Option<bool>,
}

/// Get platform settings.
pub async fn get_settings(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<SettingsResponse>, ApiError> {
    if !auth.is_admin {
        return Err(ApiError::Forbidden("Admin access required".into()));
    }

    let model = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await
        .unwrap_or(None);

    match model {
        Some(m) => Ok(Json(SettingsResponse {
            server_ip: m.server_ip,
            host: m.host,
            https: m.https,
            lets_encrypt_email: m.lets_encrypt_email,
            enable_docker_cleanup: m.enable_docker_cleanup,
            traefik_dashboard: None,
        })),
        None => Ok(Json(SettingsResponse {
            server_ip: None,
            host: None,
            https: false,
            lets_encrypt_email: None,
            enable_docker_cleanup: false,
            traefik_dashboard: None,
        })),
    }
}

/// Update platform settings.
pub async fn update_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateSettingsRequest>,
) -> Result<Json<SettingsResponse>, ApiError> {
    if !auth.is_admin {
        return Err(ApiError::Forbidden("Admin access required".into()));
    }

    body.validate()?;

    let existing = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .ok_or_else(|| ApiError::NotFound("platform settings not found (initialize first)".into()))?;

    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = existing.into();
    if let Some(server_ip) = body.server_ip {
        active.server_ip = Set(Some(server_ip));
    }
    if let Some(host) = body.host {
        active.host = Set(Some(host));
    }
    if let Some(https) = body.https {
        active.https = Set(https);
    }
    if let Some(lets_encrypt_email) = body.lets_encrypt_email {
        active.lets_encrypt_email = Set(Some(lets_encrypt_email));
    }
    if let Some(enable_docker_cleanup) = body.enable_docker_cleanup {
        active.enable_docker_cleanup = Set(enable_docker_cleanup);
    }

    let updated = oxploy_infra::db::services::core::update_web_server_settings(&state.db, active)
        .await?;

    Ok(Json(SettingsResponse {
        server_ip: updated.server_ip,
        host: updated.host,
        https: updated.https,
        lets_encrypt_email: updated.lets_encrypt_email,
        enable_docker_cleanup: updated.enable_docker_cleanup,
        traefik_dashboard: None,
    }))
}

/// Response listing supported build types.
#[derive(Debug, Serialize)]
pub struct BuildTypesResponse {
    pub supported: Vec<String>,
    pub unsupported: Vec<String>,
}

/// List supported and unsupported build types.
///
/// The admin UI can use this to show which build types are available
/// for selection, and to display "coming soon" labels on others.
pub async fn list_build_types(
    _auth: AuthUser,
) -> Result<Json<BuildTypesResponse>, ApiError> {
    use oxploy_domain::types::BuildType;

    let all_types = [
        BuildType::Dockerfile,
        BuildType::Nixpacks,
        BuildType::Static,
        BuildType::Railpack,
        BuildType::HerokuBuildpacks,
        BuildType::PaketoBuildpacks,
    ];

    let mut supported = Vec::new();
    let mut unsupported = Vec::new();

    for bt in &all_types {
        let name = format!("{bt:?}");
        if oxploy_jobs::build::is_build_type_supported(bt) {
            supported.push(name);
        } else {
            unsupported.push(name);
        }
    }

    Ok(Json(BuildTypesResponse {
        supported,
        unsupported,
    }))
}
