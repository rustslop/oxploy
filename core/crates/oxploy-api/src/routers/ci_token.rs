//! CI tokens (BLD-026, P05.S15).
//!
//! A CI token is the credential an external CI uses to register an
//! already-built image against one application. The token is scoped to that
//! application and to nothing else: the route that takes a token carries no
//! application id, so a token cannot name another application, let alone
//! touch it.
//!
//! Making and revoking tokens needs the application's permissions. The token
//! itself is answered once, when it is made; only its hash is stored.

#![allow(missing_docs)]

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_domain::validate::validate_docker_image;
use oxploy_infra::db::entities::ci_token;
use oxploy_infra::db::entities::enums::SourceType;
use oxploy_jobs::queue::Actor;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, Set};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::{AuthUser, CI_TOKEN_PREFIX, CiToken};
use crate::routers::application::enqueue_application_deploy;
use crate::routers::field_validation_error;
use crate::state::AppState;

/// A CI token as the API shows it. Never the token.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(utoipa::ToSchema)]
pub struct CiTokenResponse {
    pub id: String,
    pub application_id: String,
    pub name: String,
    /// The start of the token, to tell one from another.
    pub prefix: String,
    pub created_by: Option<String>,
    pub created_at: String,
    pub last_used_at: Option<String>,
    pub expires_at: Option<String>,
    pub revoked_at: Option<String>,
}

impl From<ci_token::Model> for CiTokenResponse {
    fn from(m: ci_token::Model) -> Self {
        Self {
            id: m.ci_token_id,
            application_id: m.application_id,
            name: m.name,
            prefix: m.prefix,
            created_by: m.created_by,
            created_at: rfc3339(m.created_at),
            last_used_at: m.last_used_at.map(rfc3339),
            expires_at: m.expires_at.map(rfc3339),
            revoked_at: m.revoked_at.map(rfc3339),
        }
    }
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}

/// What making a token answers: the token, once.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(utoipa::ToSchema)]
pub struct CreateCiTokenResponse {
    pub id: String,
    pub application_id: String,
    pub name: String,
    /// The token for the pipeline. It is not shown again.
    pub token: String,
    pub prefix: String,
    pub created_at: String,
    pub expires_at: Option<String>,
}

/// The body of `POST /applications/{id}/ci-tokens`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateCiTokenRequest {
    pub name: String,
    /// How many days the token lasts; it lasts until revoked when left out.
    pub expires_in_days: Option<i32>,
}

/// The body of `POST /ci/images`: an image a pipeline built.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RegisterImageRequest {
    /// The image reference to run, as `registry/name:tag`.
    pub image: String,
    /// The registry to pull it from, when it needs credentials.
    pub registry_id: Option<String>,
    /// Whether to deploy the application now that it runs this image.
    #[serde(default)]
    pub deploy: bool,
}

/// What registering an image answers.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(utoipa::ToSchema)]
pub struct RegisterImageResponse {
    pub application_id: String,
    pub image: String,
    /// The deployment the image is deployed under; `None` when none was asked.
    pub deployment_id: Option<String>,
}

async fn find_application(
    state: &AppState,
    id: &str,
) -> Result<oxploy_infra::db::entities::application::Model, ApiError> {
    oxploy_infra::db::services::core::find_application_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))
}

/// `GET /applications/{id}/ci-tokens`: the application's tokens, newest first.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    get,
    path = "/applications/{id}/ci-tokens",
    operation_id = "ci_token_list_ci_tokens",
    tag = "ci_token",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<CiTokenResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_ci_tokens(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<CiTokenResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    find_application(&state, &id).await?;
    let rows = ci_token::Entity::find()
        .filter(ci_token::Column::ApplicationId.eq(id))
        .order_by_desc(ci_token::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(rows.into_iter().map(CiTokenResponse::from).collect()))
}

/// `POST /applications/{id}/ci-tokens`: make a token for the application.
///
/// The token is answered once. Only its hash is stored, so a lost token is
/// revoked and replaced, never recovered.
#[instrument(skip_all, fields(application_id = %id, name = %body.name))]
#[utoipa::path(
    post,
    path = "/applications/{id}/ci-tokens",
    operation_id = "ci_token_create_ci_token",
    tag = "ci_token",
    params(("id" = String, Path)),
    request_body = CreateCiTokenRequest,
    responses((status = CREATED, body = CreateCiTokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_ci_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateCiTokenRequest>,
) -> Result<(StatusCode, Json<CreateCiTokenResponse>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    let application = find_application(&state, &id).await?;
    let name = body.name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(field_validation_error(
            "name",
            "a CI token needs a name of at most 100 characters".to_owned(),
        ));
    }
    if body.expires_in_days.is_some_and(|days| days <= 0) {
        return Err(field_validation_error(
            "expires_in_days",
            "expires_in_days must be positive".to_owned(),
        ));
    }
    let token = oxploy_auth::api_key::generate_api_key(CI_TOKEN_PREFIX.trim_end_matches('_'))
        .map_err(|e| ApiError::Internal(format!("failed to generate CI token: {e}")))?;
    let now = OffsetDateTime::now_utc();
    let saved = ci_token::ActiveModel {
        ci_token_id: Set(oxploy_infra::db::services::core::generate_id()),
        application_id: Set(application.application_id),
        name: Set(name.to_owned()),
        token_hash: Set(oxploy_auth::api_key::hash_api_key(&token)),
        prefix: Set(token.chars().take(CI_TOKEN_PREFIX.len() + 6).collect()),
        created_by: Set(Some(auth.user_id())),
        created_at: Set(now),
        updated_at: Set(now),
        last_used_at: Set(None),
        expires_at: Set(body.expires_in_days.and_then(|days| {
            Some(i64::from(days)).and_then(|days| now.checked_add(time::Duration::days(days)))
        })),
        revoked_at: Set(None),
    }
    .insert(&state.db)
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(CreateCiTokenResponse {
            id: saved.ci_token_id,
            application_id: saved.application_id,
            name: saved.name,
            token,
            prefix: saved.prefix,
            created_at: rfc3339(saved.created_at),
            expires_at: saved.expires_at.map(rfc3339),
        }),
    ))
}

/// `DELETE /applications/{id}/ci-tokens/{token_id}`: revoke a token.
///
/// The row stays, with the time it was revoked; a revoked token
/// authenticates nothing from then on.
#[instrument(skip_all, fields(application_id = %id, ci_token_id = %token_id))]
#[utoipa::path(
    delete,
    path = "/applications/{id}/ci-tokens/{token_id}",
    operation_id = "ci_token_revoke_ci_token",
    tag = "ci_token",
    params(("id" = String, Path), ("token_id" = String, Path)),
    responses((status = OK, body = CiTokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn revoke_ci_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, token_id)): Path<(String, String)>,
) -> Result<Json<CiTokenResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    find_application(&state, &id).await?;
    let row = ci_token::Entity::find_by_id(token_id.as_str())
        .one(&state.db)
        .await?
        .filter(|row| row.application_id == id)
        .ok_or_else(|| ApiError::NotFound(format!("CI token {token_id} not found")))?;
    // Whether the token already stands revoked, read on the model: an
    // ActiveModel converted from it has every field set, so asking the
    // active model would always say it is.
    let already_revoked = row.revoked_at.is_some();
    let mut active: ci_token::ActiveModel = row.into();
    if !already_revoked {
        active.revoked_at = Set(Some(OffsetDateTime::now_utc()));
    }
    active.updated_at = Set(OffsetDateTime::now_utc());
    let saved = active.update(&state.db).await?;
    Ok(Json(saved.into()))
}

async fn application_organization(
    db: &sea_orm::DatabaseConnection,
    environment_id: &str,
) -> Result<Option<String>, ApiError> {
    let Some(environment) =
        oxploy_infra::db::services::core::find_environment_by_id(db, environment_id).await?
    else {
        return Ok(None);
    };
    Ok(oxploy_infra::db::services::core::find_project_by_id(db, &environment.project_id)
        .await?
        .map(|project| project.organization_id))
}

/// `POST /ci/images`: register an image a pipeline built against the
/// application of the token.
///
/// The application becomes one that runs that image, as a Docker image
/// source does: its deploys pull the image and build nothing, so it stops
/// following a build. `deploy` asks for a deploy of it now, which answers
/// the deployment's id. The image is validated as a reference, and nothing of
/// the token is written to any log.
#[instrument(skip_all, fields(application_id = %token.application_id(), ci_token_id = %token.ci_token_id()))]
#[utoipa::path(
    post,
    path = "/ci/images",
    operation_id = "ci_token_register_image",
    tag = "ci_token",
    request_body = RegisterImageRequest,
    responses((status = OK, body = RegisterImageResponse)),
)]
pub async fn register_image(
    token: CiToken,
    State(state): State<AppState>,
    Json(body): Json<RegisterImageRequest>,
) -> Result<Json<RegisterImageResponse>, ApiError> {
    let image = body.image.trim().to_owned();
    if let Err(e) = validate_docker_image(&image) {
        return Err(field_validation_error("image", e.to_string()));
    }
    let application = find_application(&state, token.application_id()).await?;
    let registry_id = match body.registry_id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
        Some(registry_id) => {
            let owner = application_organization(&state.db, &application.environment_id).await?;
            if oxploy_infra::db::entities::registry::Entity::find_by_id(registry_id)
                .one(&state.db)
                .await?
                .is_none_or(|row| Some(row.organization_id) != owner)
            {
                return Err(field_validation_error(
                    "registry_id",
                    format!("registry {registry_id} not found"),
                ));
            }
            Some(registry_id.to_owned())
        }
        None => None,
    };

    let mut active: oxploy_infra::db::entities::application::ActiveModel = application.into();
    active.source_type = Set(SourceType::Docker);
    active.docker_image = Set(Some(image.clone()));
    // An application that follows a build deploys the build's newest version
    // and builds nothing, so an image registered here would never run.
    active.build_id = Set(None);
    if registry_id.is_some() {
        active.registry_id = Set(registry_id);
    }
    let application = active.update(&state.db).await?;
    tracing::info!(
        application_id = %application.application_id,
        ci_token_id = %token.ci_token_id(),
        image = %image,
        "a CI token registered an image"
    );

    let deployment_id = if body.deploy {
        Some(
            enqueue_application_deploy(
                &state,
                &application,
                Actor::DeployToken(application.application_id.clone()),
            )
            .await?
            .deployment_id,
        )
    } else {
        None
    };
    Ok(Json(RegisterImageResponse {
        application_id: application.application_id,
        image,
        deployment_id,
    }))
}
