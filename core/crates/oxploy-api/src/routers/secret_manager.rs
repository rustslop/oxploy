//! The vault provider an application or a compose is linked to (P15.S05, SEC-009).
//!
//! A link names the provider whose secrets the resource's page lists, and from
//! which it imports references. It holds no secret and no setting: what a
//! deploy reads from the provider lives in the memory of that deploy alone.
//!
//! - `GET /{resource}/{id}/secret-manager` says which provider is linked, or
//!   that none is.
//! - `PUT /{resource}/{id}/secret-manager` links the provider of
//!   `vault_provider_id`, replacing the link the resource had.
//! - `DELETE /{resource}/{id}/secret-manager` removes the link.
//! - `GET /{resource}/{id}/secret-manager/secrets` lists the names of the
//!   secrets of the linked provider.
//! - `POST /{resource}/{id}/secret-manager/import` adds a variable for each of
//!   them that no variable of the resource has a name for. Its value is a
//!   reference to the secret, `${{vault.<id>/<name>}}`: the name alone touches
//!   the database.
//!
//! for `/applications` and for `/compose`. A linked provider must be of the
//! organization of the resource. A link is not needed for a reference to be
//! read: a deploy reads every reference that names a provider of the
//! organization of the resource.

use axum::Json;
use axum::extract::{Path, State};
use oxploy_domain::env::is_valid_env_name;
use oxploy_infra::db::entities::vault_provider as entity;
use oxploy_infra::db::services::core::{find_environment_by_id, find_project_by_id};
use oxploy_infra::db::services::env_var::EnvVarInput;
use oxploy_infra::db::services::secret_manager_link;
use sea_orm::EntityTrait;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::env_vars::{self, Resource};
use crate::routers::vault_provider::provider_client;
use crate::state::AppState;

/// A vault provider as a link names it. Its config is never part of it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ProviderSummary {
    /// `vault_provider_id`.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Which of the seven managers it is.
    pub provider_type: String,
}

/// The link of a resource.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LinkResponse {
    /// `application` or `compose`.
    pub resource_type: &'static str,
    /// The resource.
    pub resource_id: String,
    /// The linked provider, or `null` when there is none.
    pub provider: Option<ProviderSummary>,
    /// What a reference to the linked provider starts with,
    /// `${{vault.<id>/`. `null` when there is none.
    pub reference_prefix: Option<String>,
}

/// The body of `PUT /{resource}/{id}/secret-manager`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct LinkRequest {
    /// The vault provider to link.
    pub vault_provider_id: String,
}

/// What a reference to a provider starts with. The import writes the id, which
/// a rename cannot break and no second provider of the organization bears.
fn reference_prefix(provider_id: &str) -> String {
    format!("${{{{vault.{provider_id}/")
}

fn summary(provider: &entity::Model) -> ProviderSummary {
    ProviderSummary {
        id: provider.vault_provider_id.clone(),
        name: provider.name.clone(),
        provider_type: format!("{:?}", provider.provider_type).to_lowercase(),
    }
}

/// The organization of the resource, which a linked provider must be of.
async fn organization_of(
    state: &AppState,
    resource: Resource,
    id: &str,
) -> Result<String, ApiError> {
    let missing = || ApiError::NotFound(format!("{} {id} not found", resource.label()));
    let (environment_id, _) = env_vars::load(state, resource, id).await?;
    let environment =
        find_environment_by_id(&state.db, &environment_id).await?.ok_or_else(|| missing())?;
    let project =
        find_project_by_id(&state.db, &environment.project_id).await?.ok_or_else(|| missing())?;
    Ok(project.organization_id)
}

/// The provider the resource is linked to, while that provider still is.
async fn linked_provider(
    state: &AppState,
    resource: Resource,
    id: &str,
) -> Result<Option<entity::Model>, ApiError> {
    let Some(link) = secret_manager_link::find(&state.db, resource.kind(), id).await? else {
        return Ok(None);
    };
    Ok(entity::Entity::find_by_id(link.vault_provider_id).one(&state.db).await?)
}

async fn link_of(state: &AppState, resource: Resource, id: &str) -> Result<LinkResponse, ApiError> {
    let provider = linked_provider(state, resource, id).await?;
    let reference_prefix =
        provider.as_ref().map(|provider| reference_prefix(&provider.vault_provider_id));
    Ok(LinkResponse {
        resource_type: resource.kind(),
        resource_id: id.to_owned(),
        provider: provider.as_ref().map(summary),
        reference_prefix,
    })
}

/// The provider `vault_provider_id` names, when the caller may link the
/// resource to it: it must be of the organization of the resource. Returns the
/// organization with it.
async fn linkable(
    state: &AppState,
    resource: Resource,
    id: &str,
    vault_provider_id: &str,
) -> Result<(entity::Model, String), ApiError> {
    let organization_id = organization_of(state, resource, id).await?;
    let provider =
        entity::Entity::find_by_id(vault_provider_id.to_owned()).one(&state.db).await?.ok_or_else(
            || ApiError::NotFound(format!("vault provider {vault_provider_id} not found")),
        )?;
    if provider.organization_id != organization_id {
        return Err(ApiError::NotFound(format!(
            "vault provider {vault_provider_id} not found in the organization of this {}",
            resource.label()
        )));
    }
    Ok((provider, organization_id))
}

fn not_linked(resource: Resource, id: &str) -> ApiError {
    ApiError::NotFound(format!("{} {id} is linked to no vault provider", resource.label()))
}

/// The name a secret is imported as: the field of a secret that holds several
/// values, and else the last part of its name. `None` when that is not a
/// variable name, in which case the secret is skipped and never renamed.
fn variable_key(name: &str) -> Option<&str> {
    let (path, field) = name
        .rsplit_once(':')
        .filter(|(path, field)| !path.is_empty() && !field.is_empty())
        .unwrap_or((name, ""));
    let key = if field.is_empty() { path.rsplit('/').next().unwrap_or_default() } else { field };
    is_valid_env_name(key).then_some(key)
}

/// `GET /{resource}/{id}/secret-manager`.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id))]
pub async fn get(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<LinkResponse>, ApiError> {
    env_vars::read_access(&auth, &state, resource, &id).await?;
    Ok(Json(link_of(&state, resource, &id).await?))
}

/// `PUT /{resource}/{id}/secret-manager`.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id))]
pub async fn put(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<LinkRequest>,
) -> Result<Json<LinkResponse>, ApiError> {
    env_vars::write_access(&auth, &state, resource, &id).await?;
    let (provider, organization_id) =
        linkable(&state, resource, &id, &body.vault_provider_id).await?;
    secret_manager_link::link(
        &state.db,
        resource.kind(),
        &id,
        &provider.vault_provider_id,
        &organization_id,
    )
    .await?;
    Ok(Json(link_of(&state, resource, &id).await?))
}

/// `DELETE /{resource}/{id}/secret-manager`.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id))]
pub async fn delete(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    env_vars::write_access(&auth, &state, resource, &id).await?;
    secret_manager_link::unlink(&state.db, resource.kind(), &id).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// `GET /{resource}/{id}/secret-manager/secrets`.
///
/// The names are those of [`super::vault_provider::list_vault_secret_names`],
/// for the linked provider. A value is never part of the answer.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id))]
pub async fn secrets(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // A name of a secret is as much as a reference in a value says.
    let (unmasked, _) = env_vars::read_access(&auth, &state, resource, &id).await?;
    if !unmasked {
        return Err(ApiError::Forbidden(
            "the names of the secrets need a token that may read the values of the environment"
                .to_owned(),
        ));
    }
    let provider =
        linked_provider(&state, resource, &id).await?.ok_or_else(|| not_linked(resource, &id))?;
    let names =
        provider_client(&state, &provider.vault_provider_id).await?.list_secret_names().await?;
    Ok(Json(serde_json::json!({ "names": names })))
}

/// `POST /{resource}/{id}/secret-manager/import`.
///
/// Adds a variable for each secret of the linked provider that no variable of
/// the resource has a name for, with a reference to the secret as its value.
/// A variable that is there is left as it is.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id))]
pub async fn import(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (_, blob) = env_vars::write_access(&auth, &state, resource, &id).await?;
    let provider =
        linked_provider(&state, resource, &id).await?.ok_or_else(|| not_linked(resource, &id))?;
    let names =
        provider_client(&state, &provider.vault_provider_id).await?.list_secret_names().await?;
    let prefix = reference_prefix(&provider.vault_provider_id);
    let records = env_vars::current(&state, resource, &id, false, blob.as_deref()).await?;
    let mut list = env_vars::inputs(&records);
    let (mut imported, mut kept, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
    for name in names {
        let Some(key) = variable_key(&name) else {
            skipped.push(name);
            continue;
        };
        if list.iter().any(|input| input.key == key) {
            kept.push(key.to_owned());
            continue;
        }
        list.push(EnvVarInput {
            id: None,
            key: key.to_owned(),
            value: format!("{prefix}{name}}}}}"),
            is_build_time: true,
            is_runtime: true,
            is_literal: false,
        });
        imported.push(key.to_owned());
    }
    if !imported.is_empty() {
        env_vars::save(&state, resource, &id, false, &records, &list).await?;
    }
    Ok(Json(serde_json::json!({
        "imported": imported,
        "kept": kept,
        "skipped": skipped,
    })))
}

/// `GET /applications/{id}/secret-manager`.
#[utoipa::path(
    get,
    path = "/applications/{id}/secret-manager",
    operation_id = "secret_manager_get_application",
    tag = "secret_manager",
    params(("id" = String, Path)),
    responses((status = OK, body = LinkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_application(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
) -> Result<Json<LinkResponse>, ApiError> {
    get(Resource::Application, auth, state, path).await
}

/// `PUT /applications/{id}/secret-manager`.
#[utoipa::path(
    put,
    path = "/applications/{id}/secret-manager",
    operation_id = "secret_manager_put_application",
    tag = "secret_manager",
    params(("id" = String, Path)),
    request_body = LinkRequest,
    responses((status = OK, body = LinkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn put_application(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<LinkRequest>,
) -> Result<Json<LinkResponse>, ApiError> {
    put(Resource::Application, auth, state, path, body).await
}

/// `DELETE /applications/{id}/secret-manager`.
#[utoipa::path(
    delete,
    path = "/applications/{id}/secret-manager",
    operation_id = "secret_manager_delete_application",
    tag = "secret_manager",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_application(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    delete(Resource::Application, auth, state, path).await
}

/// `GET /applications/{id}/secret-manager/secrets`.
#[utoipa::path(
    get,
    path = "/applications/{id}/secret-manager/secrets",
    operation_id = "secret_manager_secrets_application",
    tag = "secret_manager",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn secrets_application(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    secrets(Resource::Application, auth, state, path).await
}

/// `POST /applications/{id}/secret-manager/import`.
#[utoipa::path(
    post,
    path = "/applications/{id}/secret-manager/import",
    operation_id = "secret_manager_import_application",
    tag = "secret_manager",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_application(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    import(Resource::Application, auth, state, path).await
}

/// `GET /compose/{id}/secret-manager`.
#[utoipa::path(
    get,
    path = "/compose/{id}/secret-manager",
    operation_id = "secret_manager_get_compose",
    tag = "secret_manager",
    params(("id" = String, Path)),
    responses((status = OK, body = LinkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_compose(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
) -> Result<Json<LinkResponse>, ApiError> {
    get(Resource::Compose, auth, state, path).await
}

/// `PUT /compose/{id}/secret-manager`.
#[utoipa::path(
    put,
    path = "/compose/{id}/secret-manager",
    operation_id = "secret_manager_put_compose",
    tag = "secret_manager",
    params(("id" = String, Path)),
    request_body = LinkRequest,
    responses((status = OK, body = LinkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn put_compose(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<LinkRequest>,
) -> Result<Json<LinkResponse>, ApiError> {
    put(Resource::Compose, auth, state, path, body).await
}

/// `DELETE /compose/{id}/secret-manager`.
#[utoipa::path(
    delete,
    path = "/compose/{id}/secret-manager",
    operation_id = "secret_manager_delete_compose",
    tag = "secret_manager",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_compose(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    delete(Resource::Compose, auth, state, path).await
}

/// `GET /compose/{id}/secret-manager/secrets`.
#[utoipa::path(
    get,
    path = "/compose/{id}/secret-manager/secrets",
    operation_id = "secret_manager_secrets_compose",
    tag = "secret_manager",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn secrets_compose(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    secrets(Resource::Compose, auth, state, path).await
}

/// `POST /compose/{id}/secret-manager/import`.
#[utoipa::path(
    post,
    path = "/compose/{id}/secret-manager/import",
    operation_id = "secret_manager_import_compose",
    tag = "secret_manager",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_compose(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    import(Resource::Compose, auth, state, path).await
}
