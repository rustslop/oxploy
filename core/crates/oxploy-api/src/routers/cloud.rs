//! Cloud providers (CLD-001 to CLD-007; P11.S07, P11.S08): the tokens that
//! reach an account, the cloud-init scripts a new server runs as it starts,
//! and the servers made at a provider.
//!
//! The providers are Hetzner, Vultr, DigitalOcean and Hostinger, each behind
//! the `CloudProvider` enum of `oxploy_cloud` and asked through the same
//! routes. What differs is known to the crate and to the job: Hostinger runs
//! a shell script alone, and it deletes a server only by not renewing it.
//!
//! A token and a script are stored `enc:`-encrypted, and a token is never
//! sent in an answer. A token is asked of its provider before it is stored.
//!
//! A server is made as a job, `oxploy_jobs::cloud_provision`: the request
//! writes the row of the server first, so that the panel knows of the server
//! before the provider does, and answers `202`. The job asks the provider
//! with the key of Oxploy and the cloud-init script, waits for the server to
//! run and to answer on SSH, runs the provisioning of P11.S02, and marks it
//! ready. What the provider says of it is kept on the row, read every two
//! minutes and on `GET /servers/{id}/cloud`.
//!
//! The provider is asked to delete a server by `DELETE /servers/{id}` alone,
//! where the request says `delete_cloud_server: true`
//! ([`crate::routers::server::delete_server`]).

#![allow(missing_docs)]

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use crate::tenancy;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use oxploy_cloud::{CloudClient, CloudError, CloudProvider, LABEL_SERVER_ID};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::cloud_init_script as script;
use oxploy_infra::db::entities::cloud_provider_token as token;
use oxploy_infra::db::entities::enums::{JobKind, ServerTypeEnum};
use oxploy_infra::db::entities::{server, ssh_key};
use oxploy_infra::db::services::core::{create_server, find_server_by_id};
use oxploy_jobs::cloud_provision::{self, CloudProvisionJob, STATUS_CREATING, STATUS_FAILED};
use oxploy_jobs::queue::find_job;
use oxploy_jobs::server_patching::JobLog;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::server_security::JobLogResponse;

/// The most names a refusal lists.
const NAMED_AT_MOST: usize = 30;

/// The most a cloud-init script may hold, before it is encoded for the
/// provider: the least the providers take, which is Hetzner's and Vultr's
/// 32 KiB.
const SCRIPT_MAX_BYTES: usize = 32 * 1024;

/// A token, as an answer sends it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TokenResponse {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub organization_id: String,
    pub created_at: String,
    /// When the provider last accepted the token; `None` until the first
    /// time it did.
    pub validated_at: Option<String>,
}

impl From<token::Model> for TokenResponse {
    fn from(m: token::Model) -> Self {
        Self {
            id: m.cloud_provider_token_id,
            name: m.name,
            provider: m.provider,
            organization_id: m.organization_id,
            created_at: m.created_at,
            validated_at: m.validated_at,
        }
    }
}

/// A cloud-init script, as a list sends it: without the script.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ScriptSummary {
    pub id: String,
    pub name: String,
    pub organization_id: String,
    pub created_at: String,
}

/// A cloud-init script, as it is read alone: with the script.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ScriptResponse {
    pub id: String,
    pub name: String,
    pub organization_id: String,
    pub script: String,
    pub created_at: String,
}

/// What deleting a cloud provider token answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CloudTokenDeleteResponse {
    pub ok: bool,
}

/// What asking the provider about a token answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CloudTokenValidationResponse {
    pub id: String,
    pub provider: String,
    pub valid: bool,
}

/// What deleting a cloud-init script answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CloudInitScriptDeleteResponse {
    pub ok: bool,
}

/// What making a server at a cloud provider answers: the job and its row.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CreateCloudServerResponse {
    pub job_id: String,
    pub server: super::server::ServerResponse,
}

/// What starting provisioning of a server again answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CloudProvisionRetryResponse {
    pub job_id: String,
}

/// What the provider says of a server, and how making it one of Oxploy's goes.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServerCloudResponse {
    pub server_id: String,
    pub provider: Option<String>,
    pub provider_server_id: Option<String>,
    pub region: Option<String>,
    pub size: Option<String>,
    pub image: Option<String>,
    pub cloud_init_script_id: Option<String>,
    pub provision_status: Option<String>,
    pub provision_error: Option<String>,
    pub status: Option<String>,
    pub status_checked_at: Option<i64>,
    pub name_at_provider: Option<String>,
    pub ipv4: Option<String>,
    pub created_at_provider: Option<String>,
    pub check_error: Option<String>,
}

fn refuse(field: &str, why: &str) -> ApiError {
    ApiError::Validation {
        fields: std::collections::HashMap::from([(field.to_owned(), vec![why.to_owned()])]),
    }
}

fn internal(error: impl std::fmt::Display) -> ApiError {
    ApiError::Internal(error.to_string())
}

/// A field of a request that must hold something.
fn required<'a>(value: &'a str, field: &str) -> Result<&'a str, ApiError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(refuse(field, "is required"));
    }
    Ok(trimmed)
}

/// The key a token is encrypted with. A token is never stored in the clear:
/// without `OXPLOY_DATA_KEY` the write is refused.
fn require_encryption(state: &AppState) -> Result<&Vec<u8>, ApiError> {
    state.encryption_key.as_deref().ok_or_else(|| {
        ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not set, so a cloud provider token cannot be stored encrypted"
                .into(),
        )
    })
}

fn providers_named() -> String {
    CloudProvider::ALL.iter().map(|provider| provider.as_str()).collect::<Vec<_>>().join(" | ")
}

fn parse_provider(raw: &str) -> Result<CloudProvider, ApiError> {
    CloudProvider::parse(raw)
        .ok_or_else(|| refuse("provider", &format!("must be one of: {}", providers_named())))
}

/// What the provider did not do, as a request answers it. The token is never
/// in it: the provider's answer does not hold it either.
fn cloud_error(error: CloudError) -> ApiError {
    ApiError::Upstream(error.to_string())
}

/// A token the provider did not accept, as the field it belongs to.
fn token_refused(error: CloudError) -> ApiError {
    if matches!(error, CloudError::Unauthorized { .. }) {
        return refuse("token", &error.to_string());
    }
    cloud_error(error)
}

/// The client of the account a stored token reaches.
fn client_for(state: &AppState, row: &token::Model) -> Result<CloudClient, ApiError> {
    let provider = parse_provider(&row.provider)?;
    let plain =
        crypto::decrypt_value(state.encryption_key.as_deref(), &row.token).map_err(internal)?;
    provider.client(plain).map_err(internal)
}

/// The stored token `id`, and its client.
fn listed_for(auth: &AuthUser, asked: Option<&str>, owner: &str) -> bool {
    tenancy::sees_org(auth, Some(owner))
        && asked
            .map(str::trim)
            .filter(|org| !org.is_empty() && *org != "default")
            .is_none_or(|org| org == owner)
}

async fn token_by_id(state: &AppState, id: &str) -> Result<(token::Model, CloudClient), ApiError> {
    let row = token::Entity::find_by_id(id.to_owned())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("cloud provider token {id} not found")))?;
    let client = client_for(state, &row)?;
    Ok((row, client))
}

/// The client of the provider that made `server`, through the token its row
/// names.
async fn client_for_server(
    state: &AppState,
    server: &server::Model,
) -> Result<CloudClient, ApiError> {
    let Some(id) = server.cloud_provider_token_id.as_deref() else {
        return Err(ApiError::Conflict(
            "the row of this server names no cloud provider token, so its provider cannot be \
             reached"
                .to_owned(),
        ));
    };
    let row = token::Entity::find_by_id(id.to_owned())
        .one(&state.db)
        .await
        .map_err(internal)?
        .ok_or_else(|| {
            ApiError::Conflict(format!(
                "the cloud provider token {id} that made this server was removed: delete the \
                 server at {provider} by hand, then delete the row saying that it is not to be \
                 deleted there",
                provider = server.cloud_provider.as_deref().unwrap_or("the provider")
            ))
        })?;
    client_for(state, &row)
}

/// Keep when the provider last accepted the token.
async fn mark_validated(state: &AppState, id: &str) -> Result<(), ApiError> {
    let mut row =
        token::ActiveModel { cloud_provider_token_id: Set(id.to_owned()), ..Default::default() };
    row.validated_at = Set(Some(chrono::Utc::now().to_rfc3339()));
    row.update(&state.db).await.map_err(internal)?;
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateTokenRequest {
    pub name: String,
    pub provider: String,
    pub token: String,
    pub organization_id: String,
}

/// `POST /cloud-providers/tokens`: store a token, after its provider said it
/// reaches an account.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/cloud-providers/tokens",
    operation_id = "cloud_create_token",
    tag = "cloud",
    request_body = CreateTokenRequest,
    responses((status = OK, body = TokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateTokenRequest>,
) -> Result<Json<TokenResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;
    let provider = parse_provider(&body.provider)?;
    let plain = required(&body.token, "token")?;
    let name = required(&body.name, "name")?;
    let organization_id = required(&body.organization_id, "organization_id")?;
    let organization_id = tenancy::target_org(&auth, &state.db, Some(organization_id)).await?;
    let client = provider.client(plain.to_owned()).map_err(internal)?;
    client.validate().await.map_err(token_refused)?;
    let encrypted =
        crypto::encrypt_value(Some(require_encryption(&state)?), plain).map_err(internal)?;
    let created = token::ActiveModel {
        cloud_provider_token_id: Set(ulid::Ulid::new().to_string()),
        name: Set(name.to_owned()),
        provider: Set(provider.as_str().to_owned()),
        token: Set(encrypted),
        organization_id: Set(organization_id),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
        validated_at: Set(Some(chrono::Utc::now().to_rfc3339())),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(TokenResponse::from(created)))
}

#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListTokensQuery {
    pub organization_id: Option<String>,
}

/// `GET /cloud-providers/tokens`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/cloud-providers/tokens",
    operation_id = "cloud_list_tokens",
    tag = "cloud",
    params(ListTokensQuery),
    responses((status = OK, body = Vec<TokenResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_tokens(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListTokensQuery>,
) -> Result<Json<Vec<TokenResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let mut listed = token::Entity::find().all(&state.db).await?;
    listed.retain(|row| listed_for(&auth, query.organization_id.as_deref(), &row.organization_id));
    Ok(Json(listed.into_iter().map(TokenResponse::from).collect()))
}

/// `GET /cloud-providers/tokens/{id}`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/cloud-providers/tokens/{id}",
    operation_id = "cloud_get_token",
    tag = "cloud",
    params(("id" = String, Path)),
    responses((status = OK, body = TokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TokenResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let row = token::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("cloud provider token {id} not found")))?;
    Ok(Json(TokenResponse::from(row)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateTokenRequest {
    pub name: Option<String>,
    /// A new token, replacing the one stored. Its provider is asked of it
    /// first, as on creation.
    pub token: Option<String>,
}

/// `PATCH /cloud-providers/tokens/{id}`: the name, the token, or both.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/cloud-providers/tokens/{id}",
    operation_id = "cloud_update_token",
    tag = "cloud",
    params(("id" = String, Path)),
    request_body = UpdateTokenRequest,
    responses((status = OK, body = TokenResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateTokenRequest>,
) -> Result<Json<TokenResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    let (existing, client) = token_by_id(&state, &id).await?;
    let mut active: token::ActiveModel = existing.into();
    if let Some(name) = body.name.as_deref() {
        active.name = Set(required(name, "name")?.to_owned());
    }
    if let Some(given) = body.token.as_deref() {
        let plain = required(given, "token")?;
        client
            .provider()
            .client(plain.to_owned())
            .map_err(internal)?
            .validate()
            .await
            .map_err(token_refused)?;
        active.token =
            Set(crypto::encrypt_value(Some(require_encryption(&state)?), plain)
                .map_err(internal)?);
        active.validated_at = Set(Some(chrono::Utc::now().to_rfc3339()));
    }
    let updated = active.update(&state.db).await?;
    Ok(Json(TokenResponse::from(updated)))
}

/// `DELETE /cloud-providers/tokens/{id}`.
///
/// A token that made a server is kept: that server is deleted at its
/// provider through it.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/cloud-providers/tokens/{id}",
    operation_id = "cloud_delete_token",
    tag = "cloud",
    params(("id" = String, Path)),
    responses((status = OK, body = CloudTokenDeleteResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CloudTokenDeleteResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;
    let existing = token::Entity::find_by_id(id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("cloud provider token {id} not found")))?;
    let made = server::Entity::find()
        .filter(server::Column::CloudProviderTokenId.eq(&existing.cloud_provider_token_id))
        .count(&state.db)
        .await?;
    if made > 0 {
        return Err(ApiError::Conflict(format!(
            "{made} server(s) were made through this token and would have no way left to be \
             deleted at {provider}: delete those servers first",
            provider = existing.provider
        )));
    }
    token::Entity::delete_by_id(existing.cloud_provider_token_id).exec(&state.db).await?;
    Ok(Json(CloudTokenDeleteResponse { ok: true }))
}

/// `POST /cloud-providers/tokens/{id}/validate`: ask the provider whether
/// the token still reaches the account.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/cloud-providers/tokens/{id}/validate",
    operation_id = "cloud_validate_token",
    tag = "cloud",
    params(("id" = String, Path)),
    responses((status = OK, body = CloudTokenValidationResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn validate_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CloudTokenValidationResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let (row, client) = token_by_id(&state, &id).await?;
    client.validate().await.map_err(cloud_error)?;
    mark_validated(&state, &row.cloud_provider_token_id).await?;
    Ok(Json(CloudTokenValidationResponse {
        id: row.cloud_provider_token_id,
        provider: row.provider,
        valid: true,
    }))
}

/// `GET /cloud-providers/tokens/{id}/regions`: where a server can be made.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/cloud-providers/tokens/{id}/regions",
    operation_id = "cloud_list_regions",
    tag = "cloud",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<oxploy_cloud::Region>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_regions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<oxploy_cloud::Region>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let (_, client) = token_by_id(&state, &id).await?;
    Ok(Json(client.regions().await.map_err(cloud_error)?))
}

#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct SizesQuery {
    /// Keep the sizes that can be ordered in this region alone.
    pub region: Option<String>,
}

/// `GET /cloud-providers/tokens/{id}/sizes`: the sizes that can be ordered.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/cloud-providers/tokens/{id}/sizes",
    operation_id = "cloud_list_sizes",
    tag = "cloud",
    params(("id" = String, Path), SizesQuery),
    responses((status = OK, body = Vec<oxploy_cloud::ServerSize>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_sizes(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<SizesQuery>,
) -> Result<Json<Vec<oxploy_cloud::ServerSize>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let (_, client) = token_by_id(&state, &id).await?;
    let region = query.region.as_deref().map(str::trim).filter(|region| !region.is_empty());
    Ok(Json(client.sizes(region).await.map_err(cloud_error)?))
}

/// `GET /cloud-providers/tokens/{id}/images`: the systems a server starts from.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/cloud-providers/tokens/{id}/images",
    operation_id = "cloud_list_images",
    tag = "cloud",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<oxploy_cloud::Image>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_images(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<oxploy_cloud::Image>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let (_, client) = token_by_id(&state, &id).await?;
    Ok(Json(client.images().await.map_err(cloud_error)?))
}

/// `GET /cloud-providers/tokens/{id}/ssh-keys`: the keys of the account.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/cloud-providers/tokens/{id}/ssh-keys",
    operation_id = "cloud_list_ssh_keys",
    tag = "cloud",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<oxploy_cloud::SshKeyRef>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_ssh_keys(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<oxploy_cloud::SshKeyRef>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let (_, client) = token_by_id(&state, &id).await?;
    Ok(Json(client.ssh_keys().await.map_err(cloud_error)?))
}

/// Why `script` is not one cloud-init runs, where it is not: it is a script
/// that starts with `#!`, or a cloud-config, with or without its first line,
/// in YAML that reads.
pub(crate) fn cloud_init_fault(script: &str) -> Option<String> {
    if script.trim().is_empty() {
        return Some("is empty".to_owned());
    }
    if script.len() > SCRIPT_MAX_BYTES {
        return Some(format!("is larger than {SCRIPT_MAX_BYTES} bytes"));
    }
    let text = script.trim();
    if text.starts_with("#!") {
        return None;
    }
    let yaml = text.strip_prefix("#cloud-config").unwrap_or(text);
    serde_yaml::from_str::<serde_yaml::Value>(yaml)
        .map(|_| ())
        .map_err(|error| {
            format!(
                "is neither a script starting with #! nor a cloud-config in valid YAML: {error}"
            )
        })
        .err()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateInitScriptRequest {
    pub name: String,
    /// The script: `#cloud-config` with YAML under it, or a script that
    /// starts with `#!`.
    pub script: String,
    pub organization_id: String,
}

/// `POST /cloud-init-scripts`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/cloud-init-scripts",
    operation_id = "cloud_create_init_script",
    tag = "cloud",
    request_body = CreateInitScriptRequest,
    responses((status = OK, body = ScriptResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_init_script(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateInitScriptRequest>,
) -> Result<Json<ScriptResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;
    let name = required(&body.name, "name")?;
    let organization_id = required(&body.organization_id, "organization_id")?;
    let organization_id = tenancy::target_org(&auth, &state.db, Some(organization_id)).await?;
    let plain = encrypted_script(&state, &body.script)?;
    let created = script::ActiveModel {
        cloud_init_script_id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(organization_id),
        name: Set(name.to_owned()),
        script: Set(plain),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(script_of(&created, &state)?))
}

/// A cloud-init script, checked and encrypted for storage. The script is
/// never stored in the clear.
fn encrypted_script(state: &AppState, text: &str) -> Result<String, ApiError> {
    if let Some(fault) = cloud_init_fault(text) {
        return Err(refuse("script", &fault));
    }
    crypto::encrypt_value(Some(require_encryption(state)?), text.trim()).map_err(internal)
}

fn script_of(row: &script::Model, state: &AppState) -> Result<ScriptResponse, ApiError> {
    Ok(ScriptResponse {
        id: row.cloud_init_script_id.clone(),
        name: row.name.clone(),
        organization_id: row.organization_id.clone(),
        script: crypto::decrypt_value(state.encryption_key.as_deref(), &row.script)
            .map_err(internal)?,
        created_at: row.created_at.clone(),
    })
}

#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListScriptsQuery {
    pub organization_id: Option<String>,
}

/// `GET /cloud-init-scripts`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/cloud-init-scripts",
    operation_id = "cloud_list_init_scripts",
    tag = "cloud",
    params(ListScriptsQuery),
    responses((status = OK, body = Vec<ScriptSummary>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_init_scripts(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListScriptsQuery>,
) -> Result<Json<Vec<ScriptSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let mut listed = script::Entity::find().all(&state.db).await?;
    listed.retain(|row| listed_for(&auth, query.organization_id.as_deref(), &row.organization_id));
    Ok(Json(
        listed
            .into_iter()
            .map(|row| ScriptSummary {
                id: row.cloud_init_script_id,
                name: row.name,
                organization_id: row.organization_id,
                created_at: row.created_at,
            })
            .collect(),
    ))
}

/// `GET /cloud-init-scripts/{id}`: with the script, for the form that
/// edits it.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/cloud-init-scripts/{id}",
    operation_id = "cloud_get_init_script",
    tag = "cloud",
    params(("id" = String, Path)),
    responses((status = OK, body = ScriptResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_init_script(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ScriptResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let row = script_by_id(&state, &id).await?;
    if !auth.can_read_sensitive() {
        return Ok(Json(ScriptResponse {
            id: row.cloud_init_script_id,
            name: row.name,
            organization_id: row.organization_id,
            script: oxploy_domain::permissions::SECRET_MASK.to_owned(),
            created_at: row.created_at,
        }));
    }
    Ok(Json(script_of(&row, &state)?))
}

async fn script_by_id(state: &AppState, id: &str) -> Result<script::Model, ApiError> {
    script::Entity::find_by_id(id.to_owned())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("cloud-init script {id} not found")))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateInitScriptRequest {
    pub name: Option<String>,
    pub script: Option<String>,
}

/// `PATCH /cloud-init-scripts/{id}`: the name, the script, or both.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/cloud-init-scripts/{id}",
    operation_id = "cloud_update_init_script",
    tag = "cloud",
    params(("id" = String, Path)),
    request_body = UpdateInitScriptRequest,
    responses((status = OK, body = ScriptResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_init_script(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateInitScriptRequest>,
) -> Result<Json<ScriptResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    let existing = script_by_id(&state, &id).await?;
    let mut active: script::ActiveModel = existing.into();
    if let Some(name) = body.name.as_deref() {
        active.name = Set(required(name, "name")?.to_owned());
    }
    if let Some(text) = body.script.as_deref() {
        active.script = Set(encrypted_script(&state, text)?);
    }
    let updated = active.update(&state.db).await?;
    Ok(Json(script_of(&updated, &state)?))
}

/// `DELETE /cloud-init-scripts/{id}`.
///
/// The servers that were made with the script keep what it did: their row
/// only stops naming it.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/cloud-init-scripts/{id}",
    operation_id = "cloud_delete_init_script",
    tag = "cloud",
    params(("id" = String, Path)),
    responses((status = OK, body = CloudInitScriptDeleteResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_init_script(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CloudInitScriptDeleteResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;
    let res = script::Entity::delete_by_id(id.clone()).exec(&state.db).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("cloud-init script {id} not found")));
    }
    Ok(Json(CloudInitScriptDeleteResponse { ok: true }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateCloudServerRequest {
    /// The name of the server, at Oxploy and at the provider: a hostname.
    pub name: String,
    /// The token through which the provider is asked.
    pub token_id: String,
    /// The region: one of `GET /cloud-providers/tokens/{id}/regions`.
    pub region: String,
    /// The size: one of `.../sizes?region=`, a size that can be ordered
    /// there.
    pub size: String,
    /// The image: one of `.../images`.
    pub image: String,
    /// The key of Oxploy whose public half the server is given: Oxploy logs
    /// in with it.
    pub ssh_key_id: String,
    /// A cloud-init script the server runs as it starts.
    pub cloud_init_script_id: Option<String>,
    /// `deploy`, the default, or `build`.
    pub server_type: Option<String>,
    pub organization_id: String,
    pub runtime_target: Option<String>,
    /// The port SSH answers on; 22 unless said.
    pub port: Option<i32>,
}

/// Whether `name` is a hostname, as the provider asks of a server's name.
fn is_hostname(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// At most [`NAMED_AT_MOST`] names, sorted, for a refusal to list.
fn named<'a>(values: impl Iterator<Item = &'a str>) -> String {
    let mut listed: Vec<&str> = values.collect();
    listed.sort_unstable();
    listed.truncate(NAMED_AT_MOST);
    listed.join(", ")
}

/// Ask the provider that what the request names can be ordered, before a
/// row is written for it.
async fn order_of(
    client: &CloudClient,
    region: &str,
    size: &str,
    image: &str,
) -> Result<(), ApiError> {
    let label = client.provider().label();
    let regions = client.regions().await.map_err(cloud_error)?;
    if !regions.iter().any(|known| known.name == region) {
        return Err(refuse(
            "region",
            &format!(
                "is not a region of {label}: one of {}",
                named(regions.iter().map(|known| known.name.as_str()))
            ),
        ));
    }
    let sizes = client.sizes(Some(region)).await.map_err(cloud_error)?;
    if !sizes.iter().any(|known| known.name == size) {
        return Err(refuse(
            "size",
            &format!(
                "cannot be ordered in {region} now: one of {}",
                named(sizes.iter().map(|known| known.name.as_str()))
            ),
        ));
    }
    let images = client.images().await.map_err(cloud_error)?;
    if !images.iter().any(|known| known.name == image) {
        return Err(refuse(
            "image",
            &format!(
                "is not a system image of {label}: one of {}",
                named(images.iter().map(|known| known.name.as_str()))
            ),
        ));
    }
    Ok(())
}

fn server_type_of(raw: Option<&str>) -> Result<ServerTypeEnum, ApiError> {
    match raw.map(str::trim) {
        None | Some("" | "deploy") => Ok(ServerTypeEnum::Deploy),
        Some("build") => Ok(ServerTypeEnum::Build),
        Some(_) => Err(refuse("server_type", "must be deploy or build")),
    }
}

/// `POST /cloud-providers/servers`: make a server at a cloud provider.
///
/// The provider is asked first that the region, the size and the image can
/// be ordered. Then the row of the server is written, with no address yet,
/// and the making of it is put on the queue: the answer is `202` with the
/// job. The job asks the provider, waits for the server, and provisions it
/// as P11.S02 does; `GET /servers/{id}/cloud` and
/// `GET /servers/{id}/cloud/jobs/{job_id}/logs` say how it goes.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/cloud-providers/servers",
    operation_id = "cloud_create_cloud_server",
    tag = "cloud",
    request_body = CreateCloudServerRequest,
    responses((status = ACCEPTED, body = CreateCloudServerResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_cloud_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateCloudServerRequest>,
) -> Result<(StatusCode, Json<CreateCloudServerResponse>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let name = required(&body.name, "name")?;
    if !is_hostname(name) {
        return Err(refuse(
            "name",
            "must be a hostname, as the provider names the server by it: letters, digits, \
             hyphens and dots",
        ));
    }
    let region = required(&body.region, "region")?;
    let size = required(&body.size, "size")?;
    let image = required(&body.image, "image")?;
    let port = body.port.unwrap_or(22);
    if !(1..=65535).contains(&port) {
        return Err(refuse("port", "must be from 1 to 65535"));
    }
    let organization_id =
        tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;
    let (row, client) = token_by_id(&state, &body.token_id).await?;
    tenancy::require_org(&auth, Some(&row.organization_id), "cloud provider token")?;
    let provider = client.provider();
    let key = ssh_key::Entity::find_by_id(body.ssh_key_id.trim().to_owned())
        .one(&state.db)
        .await?
        .filter(|key| tenancy::sees_org(&auth, Some(&key.organization_id)))
        .ok_or_else(|| refuse("ssh_key_id", "names no SSH key of Oxploy"))?;
    let script_id =
        match body.cloud_init_script_id.as_deref().map(str::trim).filter(|id| !id.is_empty()) {
            Some(id) => {
                let script = script_by_id(&state, id).await.map_err(|error| match error {
                    ApiError::NotFound(_) => {
                        refuse("cloud_init_script_id", "names no cloud-init script")
                    }
                    other => other,
                })?;
                if !tenancy::sees_org(&auth, Some(&script.organization_id)) {
                    return Err(refuse("cloud_init_script_id", "names no cloud-init script"));
                }
                // Hostinger runs a shell script alone: a cloud-config is
                // refused here, before a row is written, and not at the
                // provider once the order is placed.
                if !provider.takes_cloud_config()
                    && !script_of(&script, &state)?.script.trim_start().starts_with("#!")
                {
                    return Err(refuse(
                        "cloud_init_script_id",
                        &format!(
                            "is a cloud-config, which {label} cannot run: its post-install script \
                             must be a script that starts with #!",
                            label = provider.label()
                        ),
                    ));
                }
                Some(id.to_owned())
            }
            None => None,
        };
    let server_type = server_type_of(body.server_type.as_deref())?;
    let runtime_target = super::server::validate_runtime_target(body.runtime_target.as_deref())?;
    order_of(&client, region, size, image).await?;

    // The row comes first: the panel knows of the server before the provider
    // does, so that a run that is interrupted finds it again.
    let made = create_server(
        &state.db,
        name.to_owned(),
        String::new(),
        port,
        "root".to_owned(),
        name.to_owned(),
        organization_id,
    )
    .await?;
    let mut active: server::ActiveModel = made.into();
    active.ssh_key_id = Set(Some(key.ssh_key_id.clone()));
    active.server_type = Set(server_type);
    active.runtime_target = Set(runtime_target.map_or_else(
        || oxploy_domain::RuntimeTarget::Swarm.as_str().to_owned(),
        |target| target.as_str().to_owned(),
    ));
    active.cloud_provider = Set(Some(provider.as_str().to_owned()));
    active.cloud_provider_token_id = Set(Some(row.cloud_provider_token_id.clone()));
    active.cloud_region = Set(Some(region.to_owned()));
    active.cloud_size = Set(Some(size.to_owned()));
    active.cloud_image = Set(Some(image.to_owned()));
    active.cloud_init_script_id = Set(script_id);
    active.cloud_provision_status = Set(Some(STATUS_CREATING.to_owned()));
    let created = active.update(&state.db).await?;

    let job = CloudProvisionJob {
        server_id: created.server_id.clone(),
        data_dir: state.config.data_dir.clone(),
    };
    let job_id = cloud_provision::enqueue(&state.db, &job, super::actor_of(&auth))
        .await
        .map_err(ApiError::from)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(CreateCloudServerResponse {
            job_id,
            server: super::server::ServerResponse::from(created),
        }),
    ))
}

/// The server `id`, where a cloud provider made it.
async fn cloud_server_by_id(state: &AppState, id: &str) -> Result<server::Model, ApiError> {
    let server = find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    if server.cloud_provider.is_none() {
        return Err(ApiError::NotFound(format!(
            "server {id} was not made at a cloud provider: it has nothing there"
        )));
    }
    Ok(server)
}

/// `GET /servers/{id}/cloud`: what the provider says of the server, asked
/// now where it gave an id for it, and how making it one of Oxploy's goes.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/{id}/cloud",
    operation_id = "cloud_server_cloud",
    tag = "cloud",
    params(("id" = String, Path)),
    responses((status = OK, body = ServerCloudResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn server_cloud(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ServerCloudResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server = cloud_server_by_id(&state, &id).await?;
    let asked = ask_now(&state, &server).await;
    let kept = find_server_by_id(&state.db, &server.server_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    let said = match &asked {
        Asked::Said(cloud) => Some(cloud),
        _ => None,
    };
    let status =
        said.map(|cloud| cloud.status.as_str()).or(kept.cloud_status.as_deref()).map(str::to_owned);
    let name_there = said.map(|cloud| cloud.name.clone());
    let created_there = said.and_then(|cloud| cloud.created.clone());
    let address = said.and_then(|cloud| cloud.ipv4.as_deref()).unwrap_or(kept.ip_address.as_str());
    let ipv4 = (!address.is_empty()).then(|| address.to_owned());
    let check_error = match &asked {
        Asked::Said(_) => None,
        Asked::Gone => Some("the provider has no such server any more".to_owned()),
        Asked::NotAsked(reason) => Some(reason.clone()),
    };
    Ok(Json(ServerCloudResponse {
        server_id: kept.server_id,
        provider: kept.cloud_provider,
        provider_server_id: kept.cloud_provider_server_id,
        region: kept.cloud_region,
        size: kept.cloud_size,
        image: kept.cloud_image,
        cloud_init_script_id: kept.cloud_init_script_id,
        provision_status: kept.cloud_provision_status,
        provision_error: kept.cloud_provision_error,
        status,
        status_checked_at: kept.cloud_status_checked_at,
        name_at_provider: name_there,
        ipv4,
        created_at_provider: created_there,
        check_error,
    }))
}

/// Why `error` says a request cannot go on, for an answer that reports it.
fn said_of(error: &ApiError) -> String {
    match error {
        ApiError::Conflict(reason)
        | ApiError::NotFound(reason)
        | ApiError::Internal(reason)
        | ApiError::Unavailable(reason) => reason.clone(),
        _ => "the provider could not be reached".to_owned(),
    }
}

/// What the provider says of a server now.
enum Asked {
    /// It answered.
    Said(oxploy_cloud::CloudServer),
    /// It has no such server any more.
    Gone,
    /// It could not be asked, and this says why.
    NotAsked(String),
}

/// Ask the provider what it says of `server`, and keep the answer on its
/// row. A server the provider gave no id for is not asked of.
async fn ask_now(state: &AppState, server: &server::Model) -> Asked {
    let Some(cloud_id) = server.cloud_provider_server_id.as_deref() else {
        return Asked::NotAsked("the provider has not said which server it made".to_owned());
    };
    let client = match client_for_server(state, server).await {
        Ok(client) => client,
        Err(error) => return Asked::NotAsked(said_of(&error)),
    };
    match cloud_provision::refresh_status(&state.db, &server.server_id, &client, cloud_id).await {
        Ok(cloud) => Asked::Said(cloud),
        Err(error) if error.is_not_found() => Asked::Gone,
        Err(error) => Asked::NotAsked(error.to_string()),
    }
}

/// `POST /servers/{id}/cloud/provision`: start making the server one of
/// Oxploy's again, where that failed.
///
/// The server the provider made is used again: none is asked for. A server
/// that is ready, or one whose making is still going, is refused.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/servers/{id}/cloud/provision",
    operation_id = "cloud_retry_provision",
    tag = "cloud",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = CloudProvisionRetryResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn retry_provision(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<CloudProvisionRetryResponse>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    let server = cloud_server_by_id(&state, &id).await?;
    if server.cloud_provision_status.as_deref() != Some(STATUS_FAILED) {
        return Err(ApiError::Conflict(format!(
            "the server is {}: provisioning starts again only where it failed",
            server.cloud_provision_status.as_deref().unwrap_or("unknown")
        )));
    }
    if super::proxy_ops::proxy_job_in_flight(
        &state.db,
        JobKind::CloudProvision,
        Some(&server.server_id),
    )
    .await?
    {
        return Err(ApiError::Conflict(
            "a job is making this server ready already: wait for it to end".to_owned(),
        ));
    }
    let job = CloudProvisionJob {
        server_id: server.server_id.clone(),
        data_dir: state.config.data_dir.clone(),
    };
    let job_id = cloud_provision::enqueue(&state.db, &job, super::actor_of(&auth))
        .await
        .map_err(ApiError::from)?;
    Ok((StatusCode::ACCEPTED, Json(CloudProvisionRetryResponse { job_id })))
}

/// `GET /servers/{id}/cloud/jobs/{job_id}/logs`: the log of the job that
/// makes the server one of Oxploy's.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/{id}/cloud/jobs/{job_id}/logs",
    operation_id = "cloud_read_provision_logs",
    tag = "cloud",
    params(("id" = String, Path), ("job_id" = String, Path)),
    responses((status = OK, body = JobLogResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_provision_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, job_id)): Path<(String, String)>,
) -> Result<Json<JobLogResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server = cloud_server_by_id(&state, &id).await?;
    let job = find_job(&state.db, &job_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("job {job_id} not found")))?;
    if job.kind != JobKind::CloudProvision
        || job.server_id.as_deref() != Some(server.server_id.as_str())
    {
        return Err(ApiError::NotFound(format!("job {job_id} is not one that made this server")));
    }
    let log = JobLog::new(&state.config.data_dir, Some(&server.server_id), &job.id)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let logs = tokio::fs::read_to_string(log.path()).await.unwrap_or_default();
    Ok(Json(JobLogResponse { logs, status: job.status.to_string() }))
}

/// Delete at its provider the server that `server` is, and say whether one
/// was there to delete.
///
/// Where the provider never said which server it made, or refused to, one
/// may be there all the same: the one labelled for this server is looked for
/// and deleted. None found is none deleted.
pub(crate) async fn delete_at_provider(
    state: &AppState,
    server: &server::Model,
) -> Result<bool, ApiError> {
    let client = client_for_server(state, server).await?;
    let found = match server.cloud_provider_server_id.as_deref() {
        Some(cloud_id) => Some(cloud_id.to_owned()),
        None => client
            .find_servers(LABEL_SERVER_ID, &server.server_id)
            .await
            .map_err(cloud_error)?
            .into_iter()
            .next()
            .map(|cloud| cloud.id),
    };
    let Some(cloud_id) = found else {
        return Ok(false);
    };
    client.delete_server(&cloud_id).await.map_err(cloud_error)?;
    Ok(true)
}
