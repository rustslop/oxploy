//! The secrets, configs and stacks of a Swarm, and what is read and removed
//! of its services and tasks (DCK-019, DCK-020).
//!
//! Every route asks the daemon of the server `server_id` names through
//! `ServerContext`: the session of a remote server, or the daemon of the
//! panel host when no server is given.
//!
//! Docker does not let a secret or a config change. A rotation is the
//! procedure of Docker's documentation, done in one request: a temporary one
//! carries the new data, the services that used the old one are moved onto
//! it, the old one is removed and made again under its name, the services are
//! moved back, and the temporary one is removed.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

use axum::Json;
use axum::extract::{Path, Query, State};
use base64::Engine as _;
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::docker::{DockerClient, STACK_NAMESPACE_LABEL, SwarmResourceError};
use oxploy_infra::error::InfraError;
use sea_orm::DatabaseConnection;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::field_validation_error;
use super::registry::PullCredentials;
use crate::error::{ApiError, swarm_required_error};
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::routers::docker::ServerQuery;
use crate::routers::swarm::SwarmListQuery;
use crate::state::AppState;

/// The most a secret holds once decoded, as Docker limits it.
const SECRET_MAX_BYTES: usize = 500 * 1024;

/// The most a config holds once decoded, as Docker limits it.
const CONFIG_MAX_BYTES: usize = 1000 * 1024;

/// What a route asks of the daemon of a server.
type Ask<'a, T> = Pin<Box<dyn Future<Output = Result<T, ApiError>> + Send + 'a>>;

/// The parameters of a route that removes something: the server, and the
/// `confirm` the request has to carry.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RemoveQuery {
    /// Target server ID (`None`, empty, or `"local"` selects the local daemon).
    #[serde(default)]
    pub server_id: Option<String>,
    /// For a removal: has to be `true`.
    #[serde(default)]
    pub confirm: Option<bool>,
}

impl RemoveQuery {
    /// The `422` for a removal the request did not confirm.
    fn confirmed(&self, what: &str) -> Result<(), ApiError> {
        if self.confirm == Some(true) {
            return Ok(());
        }
        Err(field_validation_error(
            "confirm",
            format!("must be true: {what} is removed and Docker does not bring it back"),
        ))
    }
}

/// Ask the daemon of the server `server_id` names through `ServerContext`,
/// and close the context after, whatever came of it.
async fn on_server<T>(
    state: &AppState,
    server_id: Option<&str>,
    ask: impl for<'a> FnOnce(&'a AppState, &'a DockerClient) -> Ask<'a, T>,
) -> Result<T, ApiError> {
    let ctx = state.resolve_server(server_id).await?;
    let answer = ask(state, ctx.docker()).await;
    ctx.close().await;
    answer
}

/// A Docker error as a Docker route answers it: `404` where Docker has no
/// such object, `503` where the daemon is no manager, and `502` otherwise.
pub(crate) fn docker_error(error: InfraError) -> ApiError {
    if let InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
        status_code: 404,
        message,
    }) = &error
    {
        return ApiError::NotFound(message.trim().to_owned());
    }
    swarm_required_error(error)
}

/// The error of a rotation as the route answers it: the `409` of a rotation
/// that did not finish before, and the `502` of one that stopped now, saying
/// at which step.
fn rotation_error(error: SwarmResourceError) -> ApiError {
    match error {
        SwarmResourceError::UnfinishedRotation { .. } => ApiError::Conflict(error.to_string()),
        SwarmResourceError::Rotation { .. } => ApiError::Upstream(error.to_string()),
        SwarmResourceError::Infra(error) => docker_error(error),
    }
}

/// Check that `data` is base64 and holds at most `max` bytes once decoded.
fn decoded_size(data: &str, max: usize, kind: &str) -> Result<usize, ApiError> {
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| field_validation_error("data", format!("is not base64: {e}")))?;
    if decoded.len() > max {
        return Err(field_validation_error(
            "data",
            format!("holds {} bytes once decoded; a {kind} holds at most {max}", decoded.len()),
        ));
    }
    Ok(decoded.len())
}

/// Check a name or an id a path gives before Docker sees it: not empty, not
/// long, and made of what Docker makes its names of.
fn check_name(kind: &str, name: &str) -> Result<(), ApiError> {
    if name.is_empty() || name.len() > 255 {
        return Err(ApiError::BadRequest(format!(
            "{kind} name must hold 1 to 255 characters: {name:?}"
        )));
    }
    if name.contains(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-' | '.' | ':')) {
        return Err(ApiError::BadRequest(format!(
            "{kind} name holds characters Docker does not allow: {name:?}"
        )));
    }
    Ok(())
}

/// Check the key and the value of a label before Docker sees them.
pub(crate) fn check_label(key: &str, value: &str) -> Result<(), ApiError> {
    if key.is_empty()
        || key.len() > 255
        || key.contains(|c: char| !c.is_alphanumeric() && !matches!(c, '.' | '-' | '_' | '/'))
    {
        return Err(ApiError::BadRequest(format!(
            "label key must hold 1 to 255 letters, digits, dots, hyphens, underscores or slashes: {key:?}"
        )));
    }
    if value.len() > 255 || value.contains('\0') {
        return Err(ApiError::BadRequest(format!(
            "label value must hold at most 255 characters and no null byte: {key}={value:?}"
        )));
    }
    Ok(())
}

fn check_labels(labels: &BTreeMap<String, String>) -> Result<(), ApiError> {
    labels.iter().try_for_each(|(key, value)| check_label(key, value))
}

/// The labels of an object of Docker, by key.
fn labels_of(
    labels: Option<&std::collections::HashMap<String, String>>,
) -> BTreeMap<String, String> {
    labels.cloned().map_or_default(BTreeMap::from_iter)
}

/// A date of Docker's as text, in either form bollard's types compile to.
fn date_of(date: Option<&bollard::models::BollardDate>) -> Option<String> {
    date.map(ToString::to_string)
}

/// A page of `items` as the list routes of the Swarm answer it.
fn page_of<T>(items: Vec<T>, query: &SwarmListQuery) -> Json<PaginatedResponse<T>> {
    let total = items.len();
    Json(PaginatedResponse::from_slice(items, &query.pagination(), total))
}

/// The name of the compose of Oxploy whose stack or services are `app_name`,
/// where there is one: what Oxploy deploys is not removed from under it.
async fn compose_named(
    db: &DatabaseConnection,
    app_name: &str,
) -> Result<Option<String>, ApiError> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let compose = oxploy_infra::db::entities::compose::Entity::find()
        .filter(oxploy_infra::db::entities::compose::Column::AppName.eq(app_name))
        .one(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to look up compose {app_name}: {e}")))?;
    Ok(compose.map(|compose| compose.name))
}

/// The name of the application of Oxploy with the `app_name`, where there is one.
async fn application_named(
    db: &DatabaseConnection,
    app_name: &str,
) -> Result<Option<String>, ApiError> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let application = oxploy_infra::db::entities::application::Entity::find()
        .filter(oxploy_infra::db::entities::application::Column::AppName.eq(app_name))
        .one(db)
        .await
        .map_err(|e| {
            ApiError::Internal(format!("failed to look up application {app_name}: {e}"))
        })?;
    Ok(application.map(|application| application.name))
}

// ============================================================================
// Secrets
// ============================================================================

/// A Swarm secret as the panel shows it. Docker never gives the data of a
/// secret back, so no route of the panel does.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SecretSummary {
    /// The id of the secret.
    pub id: String,
    /// The version index Docker holds for it.
    pub version: Option<u64>,
    /// Its name.
    pub name: String,
    /// Its labels.
    pub labels: BTreeMap<String, String>,
    /// When Docker made it.
    pub created_at: Option<String>,
    /// When it was last changed.
    pub updated_at: Option<String>,
}

fn secret_summary(secret: &bollard::models::Secret) -> SecretSummary {
    SecretSummary {
        id: secret.id.clone().unwrap_or_default(),
        version: secret.version.as_ref().and_then(|version| version.index),
        name: secret
            .spec
            .as_ref()
            .and_then(|spec| spec.name.clone())
            .or_else(|| secret.id.clone())
            .unwrap_or_default(),
        labels: labels_of(secret.spec.as_ref().and_then(|spec| spec.labels.as_ref())),
        created_at: date_of(secret.created_at.as_ref()),
        updated_at: date_of(secret.updated_at.as_ref()),
    }
}

/// The body of `POST /swarm/secrets`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateSecretRequest {
    /// The name of the secret, unique in the Swarm.
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    /// The data, base64-encoded; at most 500 KiB once decoded.
    #[garde(length(min = 1))]
    pub data: String,
    /// The labels to give it.
    #[garde(skip)]
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

/// The body of `PATCH /swarm/secrets/{id}`: the labels, replacing the old ones.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateSecretRequest {
    /// The labels of the secret from now on; a label left out is removed.
    #[garde(skip)]
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

/// The body of `POST /swarm/secrets/{id}/rotate`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RotateSecretRequest {
    /// The new data, base64-encoded; at most 500 KiB once decoded.
    #[garde(length(min = 1))]
    pub data: String,
}

/// What rotating a secret did.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SecretRotationResponse {
    /// The name the secret keeps.
    pub name: String,
    /// The id it has now, which holds the new data.
    pub new_id: String,
    /// The id it had, which is gone.
    pub old_id: String,
    /// The services that were moved onto the new data, by name.
    pub services: Vec<String>,
}

/// `GET /swarm/secrets`: the secrets of the Swarm.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/secrets",
    operation_id = "swarm_resources_list_secrets",
    tag = "swarm_resources",
    params(SwarmListQuery),
    responses((status = OK, body = PaginatedResponse<SecretSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_secrets(
    auth: AuthUser,
    Query(query): Query<SwarmListQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<SecretSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, query.server_id.as_deref()).await?;
    let secrets = on_server(&state, query.server_id.as_deref(), |_, docker| {
        Box::pin(async move { docker.list_secrets(None).await.map_err(docker_error) })
    })
    .await?;
    Ok(page_of(secrets.iter().map(secret_summary).collect(), &query))
}

/// `POST /swarm/secrets`: make a secret.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/swarm/secrets",
    operation_id = "swarm_resources_create_secret",
    tag = "swarm_resources",
    params(ServerQuery),
    request_body = CreateSecretRequest,
    responses((status = OK, body = SecretSummary)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_secret(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Json(body): Json<CreateSecretRequest>,
) -> Result<Json<SecretSummary>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    body.validate()?;
    check_name("secret", &body.name)?;
    check_labels(&body.labels)?;
    decoded_size(&body.data, SECRET_MAX_BYTES, "secret")?;

    let summary = on_server(&state, server.server_id.as_deref(), |_, docker| {
        Box::pin(async move {
            let spec = bollard::models::SecretSpec {
                name: Some(body.name.clone()),
                data: Some(body.data.clone()),
                labels: (!body.labels.is_empty())
                    .then(|| body.labels.clone().into_iter().collect()),
                driver: None,
                templating: None,
            };
            let made = docker.create_secret(spec).await.map_err(docker_error)?;
            docker.inspect_secret(&made.id).await.map_err(docker_error).map(|s| secret_summary(&s))
        })
    })
    .await?;
    tracing::info!(secret_id = %summary.id, secret_name = %summary.name, "created Docker Swarm secret");
    Ok(Json(summary))
}

/// `GET /swarm/secrets/{id}`: one secret, by id or by name.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/secrets/{id}",
    operation_id = "swarm_resources_inspect_secret",
    tag = "swarm_resources",
    params(("id" = String, Path), ServerQuery),
    responses((status = OK, body = SecretSummary)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn inspect_secret(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<SecretSummary>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    check_name("secret", &id)?;
    let summary = on_server(&state, server.server_id.as_deref(), |_, docker| {
        Box::pin(async move {
            docker.inspect_secret(&id).await.map(|s| secret_summary(&s)).map_err(docker_error)
        })
    })
    .await?;
    Ok(Json(summary))
}

/// `DELETE /swarm/secrets/{id}`: remove a secret nothing uses.
///
/// A secret a service takes is refused with `409`, naming the services:
/// rotate it to change its data, or change the services first.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/swarm/secrets/{id}",
    operation_id = "swarm_resources_delete_secret",
    tag = "swarm_resources",
    params(("id" = String, Path), RemoveQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_secret(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<RemoveQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;
    check_name("secret", &id)?;
    params.confirmed("the secret")?;
    let target = id.clone();
    on_server(&state, params.server_id.as_deref(), |_, docker| {
        Box::pin(async move {
            let secret = docker.inspect_secret(&target).await.map_err(docker_error)?;
            let secret_id = secret.id.clone().unwrap_or_default();
            let users = docker.services_using_secret(&secret_id).await.map_err(docker_error)?;
            if !users.is_empty() {
                let names: Vec<String> = users.iter().map(service_name_of).collect();
                return Err(ApiError::Conflict(format!(
                    "secret {} is used by the services {}; rotate it instead, or change the services first",
                    secret_summary(&secret).name,
                    names.join(", ")
                )));
            }
            docker.delete_secret(&secret_id).await.map_err(docker_error)
        })
    })
    .await?;
    tracing::info!(secret_id = %id, "removed Docker Swarm secret");
    Ok(Json(serde_json::json!({ "ok": true, "removed": id })))
}

/// `PATCH /swarm/secrets/{id}`: change the labels of a secret. Its data
/// cannot change; rotate it for that.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/swarm/secrets/{id}",
    operation_id = "swarm_resources_update_secret",
    tag = "swarm_resources",
    params(("id" = String, Path), ServerQuery),
    request_body = UpdateSecretRequest,
    responses((status = OK, body = SecretSummary)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_secret(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
    Json(body): Json<UpdateSecretRequest>,
) -> Result<Json<SecretSummary>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    body.validate()?;
    check_name("secret", &id)?;
    check_labels(&body.labels)?;
    let summary = on_server(&state, server.server_id.as_deref(), |_, docker| {
        Box::pin(async move {
            let existing = docker.inspect_secret(&id).await.map_err(docker_error)?;
            let spec = existing.spec.clone().ok_or_else(|| {
                ApiError::Upstream(format!("Docker gave no spec for secret {id}"))
            })?;
            let version =
                existing.version.as_ref().and_then(|version| version.index).ok_or_else(|| {
                    ApiError::Upstream(format!("Docker gave no version for secret {id}"))
                })?;
            let labels: std::collections::HashMap<String, String> =
                body.labels.clone().into_iter().collect();
            let spec = bollard::models::SecretSpec {
                labels: (!labels.is_empty()).then_some(labels),
                data: None,
                ..spec
            };
            docker.update_secret(&id, spec, version).await.map_err(docker_error)?;
            docker.inspect_secret(&id).await.map(|s| secret_summary(&s)).map_err(docker_error)
        })
    })
    .await?;
    Ok(Json(summary))
}

/// `POST /swarm/secrets/{id}/rotate`: give the secret new data under its
/// name and move the services that use it onto it, in one request.
///
/// Nothing else of the secret changes. Where no service uses it, it is
/// removed and made again. The answer names the id it has now and the id
/// that is gone. A secret whose data comes from a driver is refused: there is
/// nothing to rotate here.
///
/// Each move starts a new task, which goes with the registry credentials of
/// the image of its service, so that a node which lacks the image pulls it
/// (DCK-022).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/swarm/secrets/{id}/rotate",
    operation_id = "swarm_resources_rotate_secret",
    tag = "swarm_resources",
    params(("id" = String, Path), ServerQuery),
    request_body = RotateSecretRequest,
    responses((status = OK, body = SecretRotationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn rotate_secret(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
    Json(body): Json<RotateSecretRequest>,
) -> Result<Json<SecretRotationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    body.validate()?;
    check_name("secret", &id)?;
    decoded_size(&body.data, SECRET_MAX_BYTES, "secret")?;
    let server_id = server.server_id.clone();
    let rotation = on_server(&state, server.server_id.as_deref(), move |state, docker| {
        Box::pin(async move {
            let existing = docker.inspect_secret(&id).await.map_err(docker_error)?;
            if existing.spec.as_ref().and_then(|spec| spec.driver.as_ref()).is_some() {
                return Err(field_validation_error(
                    "data",
                    "the secret has a driver, which holds its data; there is nothing to rotate here"
                        .to_owned(),
                ));
            }
            let name = secret_summary(&existing).name;
            let secret_id = existing.id.clone().unwrap_or_default();
            let users = docker.services_using_secret(&secret_id).await.map_err(docker_error)?;
            let pull = PullCredentials::of_services(state, server_id.as_deref(), &users).await?;
            docker
                .rotate_secret(&name, &body.data, &|service: &bollard::models::Service| {
                    pull.get(&service_name_of(service)).and_then(|of| of.of_service(service))
                })
                .await
                .map_err(rotation_error)
        })
    })
    .await?;
    tracing::info!(
        secret = %rotation.name,
        old_id = %rotation.old_id,
        new_id = %rotation.new_id,
        services = rotation.services.len(),
        "rotated Docker Swarm secret"
    );
    Ok(Json(SecretRotationResponse {
        name: rotation.name,
        new_id: rotation.new_id,
        old_id: rotation.old_id,
        services: rotation.services,
    }))
}

/// The name of a service, falling back to its id.
fn service_name_of(service: &bollard::models::Service) -> String {
    service
        .spec
        .as_ref()
        .and_then(|spec| spec.name.clone())
        .or_else(|| service.id.clone())
        .unwrap_or_default()
}

// ============================================================================
// Configs
// ============================================================================

/// A Swarm config as the panel shows it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ConfigSummary {
    /// The id of the config.
    pub id: String,
    /// The version index Docker holds for it.
    pub version: Option<u64>,
    /// Its name.
    pub name: String,
    /// Its labels.
    pub labels: BTreeMap<String, String>,
    /// When Docker made it.
    pub created_at: Option<String>,
    /// When it was last changed.
    pub updated_at: Option<String>,
}

fn config_summary(config: &bollard::models::Config) -> ConfigSummary {
    ConfigSummary {
        id: config.id.clone().unwrap_or_default(),
        version: config.version.as_ref().and_then(|version| version.index),
        name: config
            .spec
            .as_ref()
            .and_then(|spec| spec.name.clone())
            .or_else(|| config.id.clone())
            .unwrap_or_default(),
        labels: labels_of(config.spec.as_ref().and_then(|spec| spec.labels.as_ref())),
        created_at: date_of(config.created_at.as_ref()),
        updated_at: date_of(config.updated_at.as_ref()),
    }
}

/// The body of `POST /swarm/configs`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateConfigRequest {
    /// The name of the config, unique in the Swarm.
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    /// The data, base64-encoded; at most 1000 KiB once decoded.
    #[garde(length(min = 1))]
    pub data: String,
    /// The labels to give it.
    #[garde(skip)]
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

/// The body of `PATCH /swarm/configs/{id}`: the labels, replacing the old ones.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateConfigRequest {
    /// The labels of the config from now on; a label left out is removed.
    #[garde(skip)]
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

/// The body of `POST /swarm/configs/{id}/rotate`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RotateConfigRequest {
    /// The new data, base64-encoded; at most 1000 KiB once decoded.
    #[garde(length(min = 1))]
    pub data: String,
}

/// What rotating a config did.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ConfigRotationResponse {
    /// The name the config keeps.
    pub name: String,
    /// The id it has now, which holds the new data.
    pub new_id: String,
    /// The id it had, which is gone.
    pub old_id: String,
    /// The services that were moved onto the new data, by name.
    pub services: Vec<String>,
}

/// `GET /swarm/configs`: the configs of the Swarm.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/configs",
    operation_id = "swarm_resources_list_configs",
    tag = "swarm_resources",
    params(SwarmListQuery),
    responses((status = OK, body = PaginatedResponse<ConfigSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_configs(
    auth: AuthUser,
    Query(query): Query<SwarmListQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<ConfigSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, query.server_id.as_deref()).await?;
    let configs = on_server(&state, query.server_id.as_deref(), |_, docker| {
        Box::pin(async move { docker.list_configs(None).await.map_err(docker_error) })
    })
    .await?;
    Ok(page_of(configs.iter().map(config_summary).collect(), &query))
}

/// `POST /swarm/configs`: make a config.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/swarm/configs",
    operation_id = "swarm_resources_create_config",
    tag = "swarm_resources",
    params(ServerQuery),
    request_body = CreateConfigRequest,
    responses((status = OK, body = ConfigSummary)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_config(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Json(body): Json<CreateConfigRequest>,
) -> Result<Json<ConfigSummary>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    body.validate()?;
    check_name("config", &body.name)?;
    check_labels(&body.labels)?;
    decoded_size(&body.data, CONFIG_MAX_BYTES, "config")?;

    let summary = on_server(&state, server.server_id.as_deref(), |_, docker| {
        Box::pin(async move {
            let spec = bollard::models::ConfigSpec {
                name: Some(body.name.clone()),
                data: Some(body.data.clone()),
                labels: (!body.labels.is_empty())
                    .then(|| body.labels.clone().into_iter().collect()),
                templating: None,
            };
            let made = docker.create_config(spec).await.map_err(docker_error)?;
            docker.inspect_config(&made.id).await.map_err(docker_error).map(|c| config_summary(&c))
        })
    })
    .await?;
    tracing::info!(config_id = %summary.id, config_name = %summary.name, "created Docker Swarm config");
    Ok(Json(summary))
}

/// `GET /swarm/configs/{id}`: one config, by id or by name.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/configs/{id}",
    operation_id = "swarm_resources_inspect_config",
    tag = "swarm_resources",
    params(("id" = String, Path), ServerQuery),
    responses((status = OK, body = ConfigSummary)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn inspect_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<ConfigSummary>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    check_name("config", &id)?;
    let summary = on_server(&state, server.server_id.as_deref(), |_, docker| {
        Box::pin(async move {
            docker.inspect_config(&id).await.map(|c| config_summary(&c)).map_err(docker_error)
        })
    })
    .await?;
    Ok(Json(summary))
}

/// `DELETE /swarm/configs/{id}`: remove a config nothing uses.
///
/// A config a service takes is refused with `409`, naming the services.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/swarm/configs/{id}",
    operation_id = "swarm_resources_delete_config",
    tag = "swarm_resources",
    params(("id" = String, Path), RemoveQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<RemoveQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;
    check_name("config", &id)?;
    params.confirmed("the config")?;
    let target = id.clone();
    on_server(&state, params.server_id.as_deref(), |_, docker| {
        Box::pin(async move {
            let config = docker.inspect_config(&target).await.map_err(docker_error)?;
            let config_id = config.id.clone().unwrap_or_default();
            let users = docker.services_using_config(&config_id).await.map_err(docker_error)?;
            if !users.is_empty() {
                let names: Vec<String> = users.iter().map(service_name_of).collect();
                return Err(ApiError::Conflict(format!(
                    "config {} is used by the services {}; rotate it instead, or change the services first",
                    config_summary(&config).name,
                    names.join(", ")
                )));
            }
            docker.delete_config(&config_id).await.map_err(docker_error)
        })
    })
    .await?;
    tracing::info!(config_id = %id, "removed Docker Swarm config");
    Ok(Json(serde_json::json!({ "ok": true, "removed": id })))
}

/// `PATCH /swarm/configs/{id}`: change the labels of a config. Its data
/// cannot change; rotate it for that.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/swarm/configs/{id}",
    operation_id = "swarm_resources_update_config",
    tag = "swarm_resources",
    params(("id" = String, Path), ServerQuery),
    request_body = UpdateConfigRequest,
    responses((status = OK, body = ConfigSummary)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
    Json(body): Json<UpdateConfigRequest>,
) -> Result<Json<ConfigSummary>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    body.validate()?;
    check_name("config", &id)?;
    check_labels(&body.labels)?;
    let summary = on_server(&state, server.server_id.as_deref(), |_, docker| {
        Box::pin(async move {
            let existing = docker.inspect_config(&id).await.map_err(docker_error)?;
            let spec = existing.spec.clone().ok_or_else(|| {
                ApiError::Upstream(format!("Docker gave no spec for config {id}"))
            })?;
            let version =
                existing.version.as_ref().and_then(|version| version.index).ok_or_else(|| {
                    ApiError::Upstream(format!("Docker gave no version for config {id}"))
                })?;
            let labels: std::collections::HashMap<String, String> =
                body.labels.clone().into_iter().collect();
            let spec = bollard::models::ConfigSpec {
                labels: (!labels.is_empty()).then_some(labels),
                data: None,
                ..spec
            };
            docker.update_config(&id, spec, version).await.map_err(docker_error)?;
            docker.inspect_config(&id).await.map(|c| config_summary(&c)).map_err(docker_error)
        })
    })
    .await?;
    Ok(Json(summary))
}

/// `POST /swarm/configs/{id}/rotate`: give the config new data under its
/// name and move the services that use it onto it, as
/// [`rotate_secret`] does for a secret.
///
/// Each move starts a new task, which goes with the registry credentials of
/// the image of its service, so that a node which lacks the image pulls it
/// (DCK-022).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/swarm/configs/{id}/rotate",
    operation_id = "swarm_resources_rotate_config",
    tag = "swarm_resources",
    params(("id" = String, Path), ServerQuery),
    request_body = RotateConfigRequest,
    responses((status = OK, body = ConfigRotationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn rotate_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
    Json(body): Json<RotateConfigRequest>,
) -> Result<Json<ConfigRotationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    body.validate()?;
    check_name("config", &id)?;
    decoded_size(&body.data, CONFIG_MAX_BYTES, "config")?;
    let server_id = server.server_id.clone();
    let rotation = on_server(&state, server.server_id.as_deref(), move |state, docker| {
        Box::pin(async move {
            let existing = docker.inspect_config(&id).await.map_err(docker_error)?;
            let name = config_summary(&existing).name;
            let config_id = existing.id.clone().unwrap_or_default();
            let users = docker.services_using_config(&config_id).await.map_err(docker_error)?;
            let pull = PullCredentials::of_services(state, server_id.as_deref(), &users).await?;
            docker
                .rotate_config(&name, &body.data, &|service: &bollard::models::Service| {
                    pull.get(&service_name_of(service)).and_then(|of| of.of_service(service))
                })
                .await
                .map_err(rotation_error)
        })
    })
    .await?;
    tracing::info!(
        config = %rotation.name,
        old_id = %rotation.old_id,
        new_id = %rotation.new_id,
        services = rotation.services.len(),
        "rotated Docker Swarm config"
    );
    Ok(Json(ConfigRotationResponse {
        name: rotation.name,
        new_id: rotation.new_id,
        old_id: rotation.old_id,
        services: rotation.services,
    }))
}

// ============================================================================
// Stacks
// ============================================================================

/// A service of a stack.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StackService {
    /// The id of the service.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The image it runs.
    pub image: Option<String>,
    /// `replicated` or `global`.
    pub mode: Option<String>,
    /// How many tasks it wants; `None` for a global service.
    pub replicas: Option<i64>,
}

/// What a stack holds.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StackResponse {
    /// The name of the stack.
    pub name: String,
    /// Its services.
    pub services: Vec<StackService>,
    /// Its networks, by name.
    pub networks: Vec<String>,
    /// Its secrets, by name.
    pub secrets: Vec<String>,
    /// Its configs, by name.
    pub configs: Vec<String>,
}

fn stack_response(stack: &oxploy_infra::docker::Stack) -> StackResponse {
    StackResponse {
        name: stack.name.clone(),
        services: stack
            .services
            .iter()
            .map(|service| {
                let spec = service.spec.as_ref();
                let container = spec
                    .and_then(|spec| spec.task_template.as_ref())
                    .and_then(|t| t.container_spec.as_ref());
                let mode = spec.and_then(|spec| spec.mode.as_ref());
                StackService {
                    id: service.id.clone().unwrap_or_default(),
                    name: service_name_of(service),
                    image: container.and_then(|c| c.image.clone()),
                    mode: mode.map(|mode| {
                        if mode.replicated.is_some() {
                            "replicated"
                        } else if mode.global.is_some() {
                            "global"
                        } else {
                            "job"
                        }
                        .to_owned()
                    }),
                    replicas: mode
                        .and_then(|mode| mode.replicated.as_ref())
                        .and_then(|replicated| replicated.replicas),
                }
            })
            .collect(),
        networks: stack.networks.clone(),
        secrets: stack.secrets.clone(),
        configs: stack.configs.clone(),
    }
}

/// A stack as `docker stack ls` lists it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StackListItem {
    /// The name of the stack.
    pub name: String,
    /// How many services it has.
    pub services: usize,
    /// How many networks it has.
    pub networks: usize,
    /// How many secrets it has.
    pub secrets: usize,
    /// How many configs it has.
    pub configs: usize,
}

/// The body of `DELETE /swarm/stacks/{name}`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct RemoveStackRequest {
    /// Has to be `true`.
    #[garde(skip)]
    pub confirm: bool,
    /// Not to wait for the tasks of the stack to end before its networks,
    /// secrets and configs are removed; `false` when left out.
    #[serde(default)]
    #[garde(skip)]
    pub detach: bool,
}

/// What removing a stack did.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StackRemovalResponse {
    /// The name of the stack.
    pub name: String,
    /// The services that were removed, by name.
    pub services: Vec<String>,
    /// The networks that were removed, by name.
    pub networks: Vec<String>,
    /// The secrets that were removed, by name.
    pub secrets: Vec<String>,
    /// The configs that were removed, by name.
    pub configs: Vec<String>,
    /// What was left, each with the reason.
    pub not_removed: Vec<String>,
}

/// `GET /swarm/stacks`: the stacks of the Swarm.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/stacks",
    operation_id = "swarm_resources_list_stacks",
    tag = "swarm_resources",
    params(SwarmListQuery),
    responses((status = OK, body = PaginatedResponse<StackListItem>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_stacks(
    auth: AuthUser,
    Query(query): Query<SwarmListQuery>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<StackListItem>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, query.server_id.as_deref()).await?;
    let stacks = on_server(&state, query.server_id.as_deref(), |_, docker| {
        Box::pin(async move { docker.list_stacks().await.map_err(docker_error) })
    })
    .await?;
    let items = stacks
        .into_iter()
        .map(|stack| StackListItem {
            name: stack.name,
            services: stack.services,
            networks: stack.networks,
            secrets: stack.secrets,
            configs: stack.configs,
        })
        .collect();
    Ok(page_of(items, &query))
}

/// `GET /swarm/stacks/{name}`: what the stack holds.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/stacks/{name}",
    operation_id = "swarm_resources_inspect_stack",
    tag = "swarm_resources",
    params(("name" = String, Path), ServerQuery),
    responses((status = OK, body = StackResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn inspect_stack(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<StackResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    check_name("stack", &name)?;
    let target = name.clone();
    let stack = on_server(&state, server.server_id.as_deref(), |_, docker| {
        Box::pin(async move { docker.stack(&target).await.map_err(docker_error) })
    })
    .await?;
    if stack.is_empty() {
        return Err(ApiError::NotFound(format!("stack {name} not found")));
    }
    Ok(Json(stack_response(&stack)))
}

/// `DELETE /swarm/stacks/{name}`: remove a stack as `docker stack rm` does.
///
/// The services go first, then, once the tasks they ran have ended or a
/// minute has passed, the networks, secrets and configs. A stack Oxploy
/// deploys for one of its composes is refused with `409`: it is removed with
/// the compose.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/swarm/stacks/{name}",
    operation_id = "swarm_resources_remove_stack",
    tag = "swarm_resources",
    params(("name" = String, Path), ServerQuery),
    responses((status = OK, body = StackRemovalResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_stack(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(server): Query<ServerQuery>,
    body: Option<Json<RemoveStackRequest>>,
) -> Result<Json<StackRemovalResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    check_name("stack", &name)?;
    let body = body.ok_or_else(|| {
        field_validation_error(
            "confirm",
            "must be true: the stack is removed and Docker does not bring it back".to_owned(),
        )
    })?;
    body.validate()?;
    if !body.confirm {
        return Err(field_validation_error(
            "confirm",
            "must be true: the stack is removed and Docker does not bring it back".to_owned(),
        ));
    }
    if let Some(compose) = compose_named(&state.db, &name).await? {
        return Err(ApiError::Conflict(format!(
            "stack {name} is what Oxploy deploys for the compose {compose}: delete the compose"
        )));
    }
    let detach = body.detach;
    let target = name.clone();
    let removal = on_server(&state, server.server_id.as_deref(), |_, docker| {
        Box::pin(async move { docker.remove_stack(&target, detach).await.map_err(docker_error) })
    })
    .await?
    .ok_or_else(|| ApiError::NotFound(format!("stack {name} not found")))?;
    tracing::info!(
        stack = %name,
        services = removal.services.len(),
        networks = removal.networks.len(),
        not_removed = removal.not_removed.len(),
        "removed Docker Swarm stack"
    );
    Ok(Json(StackRemovalResponse {
        name,
        services: removal.services,
        networks: removal.networks,
        secrets: removal.secrets,
        configs: removal.configs,
        not_removed: removal.not_removed,
    }))
}

// ============================================================================
// Services
// ============================================================================

/// A Swarm service as the panel shows it on its own.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServiceDetail {
    /// The id of the service.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The image it runs.
    pub image: Option<String>,
    /// `replicated` or `global`.
    pub mode: Option<String>,
    /// How many tasks it wants; `None` for a global service.
    pub replicas: Option<i64>,
    /// Where its last change stands.
    pub update_status: Option<String>,
    /// When Docker made it.
    pub created_at: Option<String>,
    /// When it was last changed.
    pub updated_at: Option<String>,
    /// Its labels.
    pub labels: BTreeMap<String, String>,
}

impl ServiceDetail {
    fn of(service: &bollard::models::Service) -> Self {
        let spec = service.spec.as_ref();
        let container = spec
            .and_then(|spec| spec.task_template.as_ref())
            .and_then(|t| t.container_spec.as_ref());
        let mode = spec.and_then(|spec| spec.mode.as_ref());
        Self {
            id: service.id.clone().unwrap_or_default(),
            name: service_name_of(service),
            image: container.and_then(|c| c.image.clone()),
            mode: mode.map(|mode| {
                if mode.replicated.is_some() { "replicated" } else { "global" }.to_owned()
            }),
            replicas: mode
                .and_then(|mode| mode.replicated.as_ref())
                .and_then(|replicated| replicated.replicas),
            update_status: service.update_status.as_ref().map(|status| {
                let state = status
                    .state
                    .map_or_else(|| "unknown".to_owned(), |s| format!("{s:?}").to_lowercase());
                format!(
                    "{} (started: {})",
                    state,
                    date_of(status.started_at.as_ref()).as_deref().unwrap_or("unknown")
                )
            }),
            created_at: date_of(service.created_at.as_ref()),
            updated_at: date_of(service.updated_at.as_ref()),
            labels: labels_of(spec.and_then(|spec| spec.labels.as_ref())),
        }
    }
}

/// What makes a service one Oxploy deploys, where it is one: the message of
/// the `409` that keeps it from being removed from under its application or
/// compose.
async fn oxploy_owner_of(
    db: &DatabaseConnection,
    service: &bollard::models::Service,
) -> Result<Option<String>, ApiError> {
    let name = service_name_of(service);
    if let Some(app_name) = name.strip_prefix("oxploy-")
        && let Some(application) = application_named(db, app_name).await?
    {
        return Ok(Some(format!(
            "service {name} is what Oxploy runs for the application {application}: remove the application"
        )));
    }
    let namespace = service
        .spec
        .as_ref()
        .and_then(|spec| spec.labels.as_ref())
        .and_then(|labels| labels.get(STACK_NAMESPACE_LABEL));
    if let Some(namespace) = namespace
        && let Some(compose) = compose_named(db, namespace).await?
    {
        return Ok(Some(format!(
            "service {name} belongs to stack {namespace}, which Oxploy deploys for the compose {compose}: remove the compose"
        )));
    }
    Ok(None)
}

/// `GET /swarm/services/{name}`: one service, by name or by id.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/services/{name}",
    operation_id = "swarm_resources_inspect_service",
    tag = "swarm_resources",
    params(("name" = String, Path), ServerQuery),
    responses((status = OK, body = ServiceDetail)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn inspect_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<ServiceDetail>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    check_name("service", &name)?;
    let detail = on_server(&state, server.server_id.as_deref(), |_, docker| {
        Box::pin(async move {
            docker.inspect_service(&name).await.map(|s| ServiceDetail::of(&s)).map_err(docker_error)
        })
    })
    .await?;
    Ok(Json(detail))
}

/// `DELETE /swarm/services/{name}`: remove a service.
///
/// A service Oxploy runs for an application, or one of the stack of a
/// compose, is refused with `409` naming it: those are removed with what
/// Oxploy holds of them.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/swarm/services/{name}",
    operation_id = "swarm_resources_remove_service",
    tag = "swarm_resources",
    params(("name" = String, Path), RemoveQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_service(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(params): Query<RemoveQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, params.server_id.as_deref()).await?;
    check_name("service", &name)?;
    params.confirmed("the service")?;
    let target = name.clone();
    on_server(&state, params.server_id.as_deref(), |state, docker| {
        Box::pin(async move {
            let service = docker.inspect_service(&target).await.map_err(docker_error)?;
            if let Some(owner) = oxploy_owner_of(&state.db, &service).await? {
                return Err(ApiError::Conflict(owner));
            }
            docker.remove_service(&target).await.map_err(docker_error)
        })
    })
    .await?;
    tracing::info!(service = %name, "removed Docker Swarm service");
    Ok(Json(serde_json::json!({ "ok": true, "removed": name })))
}

// ============================================================================
// Tasks
// ============================================================================

/// A task of the Swarm: one slot of a service, on one node.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TaskDetail {
    /// The id of the task.
    pub id: String,
    /// Its name, as `web.1`.
    pub name: Option<String>,
    /// The service it is a slot of.
    pub service_id: Option<String>,
    /// The node it was given to.
    pub node_id: Option<String>,
    /// The slot, for a replicated service.
    pub slot: Option<i64>,
    /// The state the scheduler wants it in.
    pub desired_state: Option<String>,
    /// The state it is in.
    pub state: Option<String>,
    /// What Docker says of it.
    pub status_message: Option<String>,
    /// Why it failed, where it did.
    pub error: Option<String>,
    /// The container it runs, where it runs one.
    pub container_id: Option<String>,
    /// The pid of that container.
    pub container_pid: Option<i64>,
    /// The exit code it ended with, where it ended.
    pub container_exit_code: Option<i64>,
    /// Its labels.
    pub labels: BTreeMap<String, String>,
    /// The version index Docker holds for it.
    pub version: Option<i64>,
    /// When Docker made it.
    pub created_at: Option<String>,
    /// When it was last changed.
    pub updated_at: Option<String>,
}

fn task_detail(task: &bollard::models::Task) -> TaskDetail {
    let status = task.status.as_ref();
    let container = status.and_then(|status| status.container_status.as_ref());
    TaskDetail {
        id: task.id.clone().unwrap_or_default(),
        name: task.name.clone(),
        service_id: task.service_id.clone(),
        node_id: task.node_id.clone(),
        slot: task.slot,
        desired_state: task.desired_state.map(|state| state.to_string()),
        state: status.and_then(|status| status.state).map(|state| state.to_string()),
        status_message: status.and_then(|status| status.message.clone()),
        error: status.and_then(|status| status.err.clone()),
        container_id: container.and_then(|container| container.container_id.clone()),
        container_pid: container.and_then(|container| container.pid),
        container_exit_code: container.and_then(|container| container.exit_code),
        labels: labels_of(task.labels.as_ref()),
        version: task
            .version
            .as_ref()
            .and_then(|version| version.index)
            .and_then(|index| i64::try_from(index).ok()),
        created_at: date_of(task.created_at.as_ref()),
        updated_at: date_of(task.updated_at.as_ref()),
    }
}

/// The filters of `GET /swarm/tasks`.
#[derive(Debug, Default, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListTasksQuery {
    /// Target server ID (`None`, empty, or `"local"` selects the local daemon).
    #[garde(skip)]
    #[serde(default)]
    pub server_id: Option<String>,
    /// Page number (1-based).
    #[garde(skip)]
    #[serde(default)]
    pub page: Option<usize>,
    /// Items per page.
    #[garde(skip)]
    #[serde(default)]
    pub per_page: Option<usize>,
    /// Only the tasks of this service.
    #[garde(skip)]
    #[serde(default)]
    pub service: Option<String>,
    /// Only the tasks on this node.
    #[garde(skip)]
    #[serde(default)]
    pub node: Option<String>,
    /// Only the tasks the scheduler wants in this state, as `running`.
    #[garde(length(min = 1, max = 32))]
    #[serde(default)]
    pub desired_state: Option<String>,
}

/// `GET /swarm/tasks`: the tasks of the Swarm, narrowed by service, node or
/// desired state.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/tasks",
    operation_id = "swarm_resources_list_tasks",
    tag = "swarm_resources",
    params(ListTasksQuery),
    responses((status = OK, body = PaginatedResponse<TaskDetail>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_tasks(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListTasksQuery>,
) -> Result<Json<PaginatedResponse<TaskDetail>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, query.server_id.as_deref()).await?;
    query.validate()?;
    let mut filters = std::collections::HashMap::new();
    if let Some(service) = query.service.as_deref().filter(|s| !s.is_empty()) {
        filters.insert("service".to_owned(), vec![service.to_owned()]);
    }
    if let Some(node) = query.node.as_deref().filter(|n| !n.is_empty()) {
        filters.insert("node".to_owned(), vec![node.to_owned()]);
    }
    if let Some(desired_state) = query.desired_state.as_deref() {
        filters.insert("desired-state".to_owned(), vec![desired_state.to_owned()]);
    }
    let tasks = on_server(&state, query.server_id.as_deref(), |_, docker| {
        Box::pin(async move { docker.list_tasks(Some(filters)).await.map_err(docker_error) })
    })
    .await?;
    let params = PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };
    let total = tasks.len();
    let items = tasks.iter().map(task_detail).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// `GET /swarm/tasks/{id}`: one task.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/tasks/{id}",
    operation_id = "swarm_resources_inspect_task",
    tag = "swarm_resources",
    params(("id" = String, Path), ServerQuery),
    responses((status = OK, body = TaskDetail)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn inspect_task(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(server): Query<ServerQuery>,
) -> Result<Json<TaskDetail>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    check_name("task", &id)?;
    let detail = on_server(&state, server.server_id.as_deref(), |_, docker| {
        Box::pin(async move {
            docker.inspect_task(&id).await.map(|t| task_detail(&t)).map_err(docker_error)
        })
    })
    .await?;
    Ok(Json(detail))
}

/// The query of `GET /swarm/services/{name}/tasks`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ServiceTasksQuery {
    /// Target server ID (`None`, empty, or `"local"` selects the local daemon).
    #[serde(default)]
    pub server_id: Option<String>,
    /// Page number (1-based).
    #[serde(default)]
    pub page: Option<usize>,
    /// Items per page.
    #[serde(default)]
    pub per_page: Option<usize>,
}

/// `GET /swarm/services/{name}/tasks`: the tasks of one service.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/swarm/services/{name}/tasks",
    operation_id = "swarm_resources_list_service_tasks",
    tag = "swarm_resources",
    params(("name" = String, Path), ServiceTasksQuery),
    responses((status = OK, body = PaginatedResponse<TaskDetail>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_service_tasks(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Query(query): Query<ServiceTasksQuery>,
) -> Result<Json<PaginatedResponse<TaskDetail>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    crate::tenancy::require_host(&auth, &state.db, query.server_id.as_deref()).await?;
    check_name("service", &name)?;
    let tasks = on_server(&state, query.server_id.as_deref(), |_, docker| {
        Box::pin(async move { docker.list_service_tasks(&name, None).await.map_err(docker_error) })
    })
    .await?;
    let params = PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };
    let total = tasks.len();
    let items = tasks.iter().map(task_detail).collect();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_validation() {
        assert!(check_label("com.docker.stack.namespace", "myapp").is_ok());
        assert!(check_label("env", "prod").is_ok());
        assert!(check_label("", "x").is_err());
        assert!(check_label("bad key!", "x").is_err());
        assert!(check_label("key", &"v".repeat(256)).is_err());
        assert!(check_label("key", "a\0b").is_err());
        assert!(check_label(&"k".repeat(256), "x").is_err());
    }
}
