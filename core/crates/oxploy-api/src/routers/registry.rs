//! Registry management endpoints.

#![allow(missing_docs)]

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use crate::tenancy;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use bollard::auth::DockerCredentials;
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{application, registry};
use oxploy_jobs::deploy::{RegistryAuth, auth_for_image};
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RegistryResponse {
    pub id: String,
    pub registry_name: String,
    pub image_prefix: Option<String>,
    pub username: String,
    pub registry_url: String,
    pub registry_type: String,
    pub organization_id: String,
}

impl From<oxploy_infra::db::entities::registry::Model> for RegistryResponse {
    fn from(m: oxploy_infra::db::entities::registry::Model) -> Self {
        Self {
            id: m.registry_id,
            registry_name: m.registry_name,
            image_prefix: m.image_prefix,
            username: m.username,
            registry_url: m.registry_url,
            registry_type: format!("{:?}", m.registry_type)
                .to_lowercase()
                .replace("selfhosted", "self-hosted"),
            organization_id: m.organization_id,
        }
    }
}

#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListRegistryQuery {
    pub organization_id: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/registry",
    operation_id = "registry_list_registries",
    tag = "registry",
    params(ListRegistryQuery),
    responses((status = OK, body = PaginatedResponse<RegistryResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_registries(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListRegistryQuery>,
) -> Result<Json<PaginatedResponse<RegistryResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Registry)?;
    let params = PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };
    let org_id = match query.organization_id {
        Some(requested) => Some(tenancy::target_org(&auth, &state.db, Some(&requested)).await?),
        None => auth.organization_id(),
    };
    if let Some(org_id) = org_id {
        let regs =
            oxploy_infra::db::services::infra::find_registries_by_organization(&state.db, &org_id)
                .await?;
        let items: Vec<RegistryResponse> = regs.into_iter().map(RegistryResponse::from).collect();
        let total = items.len();
        Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
    } else {
        let result = oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::registry::Entity,
        >(&state.db, params.page as u64, params.limit())
        .await?;
        let items: Vec<RegistryResponse> =
            result.data.into_iter().map(RegistryResponse::from).collect();
        Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
    }
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/registry/{id}",
    operation_id = "registry_get_registry",
    tag = "registry",
    params(("id" = String, Path)),
    responses((status = OK, body = RegistryResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_registry(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<RegistryResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Registry)?;
    let reg = oxploy_infra::db::services::infra::find_registry_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("registry {id} not found")))?;
    Ok(Json(RegistryResponse::from(reg)))
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateRegistryRequest {
    #[garde(length(min = 1, max = 100))]
    pub registry_name: String,
    #[garde(skip)]
    pub image_prefix: Option<String>,
    #[garde(length(min = 1, max = 100))]
    pub username: String,
    #[garde(length(min = 1))]
    pub password: String,
    #[garde(url)]
    pub registry_url: String,
    #[garde(length(min = 1))]
    pub registry_type: String,
    #[garde(length(min = 1))]
    pub organization_id: String,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/registry",
    operation_id = "registry_create_registry",
    tag = "registry",
    request_body = CreateRegistryRequest,
    responses((status = OK, body = RegistryResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_registry(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRegistryRequest>,
) -> Result<Json<RegistryResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Registry)?;
    body.validate()?;
    let organization_id =
        tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;
    use oxploy_infra::db::entities::enums::RegistryType;
    let rt = match body.registry_type.to_lowercase().as_str() {
        "cloud" => RegistryType::Cloud,
        _ => RegistryType::SelfHosted,
    };
    // J-20: AES-256-GCM at rest (same pattern as destinations/db passwords).
    // Legacy plaintext rows read back through `decrypt_value` pass through
    // unchanged — fix-forward migration without touching live data.
    let enc_password = crypto::encrypt_value(state.encryption_key.as_deref(), &body.password)
        .map_err(|e| ApiError::Internal(format!("password encryption failed: {e}")))?;
    let reg = oxploy_infra::db::services::infra::create_registry(
        &state.db,
        body.registry_name,
        body.image_prefix.and_then(crate::routers::proxy_sync::non_empty),
        body.username,
        enc_password,
        body.registry_url,
        rt,
        organization_id,
    )
    .await?;
    Ok(Json(RegistryResponse::from(reg)))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/registry/{id}",
    operation_id = "registry_delete_registry",
    tag = "registry",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_registry(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Registry)?;
    let res = oxploy_infra::db::services::infra::delete_registry(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("registry {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for updating a registry.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateRegistryRequest {
    #[garde(length(min = 1, max = 100))]
    pub registry_name: Option<String>,
    #[garde(skip)]
    pub image_prefix: Option<String>,
    #[garde(length(min = 1, max = 100))]
    pub username: Option<String>,
    #[garde(skip)]
    pub password: Option<String>,
    #[garde(url)]
    pub registry_url: Option<String>,
}

/// Update a registry by ID (proxy-domains task 8).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/registry/{id}",
    operation_id = "registry_update_registry",
    tag = "registry",
    params(("id" = String, Path)),
    request_body = UpdateRegistryRequest,
    responses((status = OK, body = RegistryResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_registry(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateRegistryRequest>,
) -> Result<Json<RegistryResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Registry)?;
    body.validate()?;
    let existing = oxploy_infra::db::services::infra::find_registry_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("registry {id} not found")))?;

    use sea_orm::{ActiveModelTrait as _, Set};
    let mut active: oxploy_infra::db::entities::registry::ActiveModel = existing.into();
    if let Some(name) = body.registry_name {
        active.registry_name = Set(name);
    }
    if let Some(prefix) = body.image_prefix {
        active.image_prefix = Set(crate::routers::proxy_sync::non_empty(prefix));
    }
    if let Some(username) = body.username {
        active.username = Set(username);
    }
    if let Some(password) = body.password {
        // J-20: encrypt on update exactly like create.
        let enc_password = crypto::encrypt_value(state.encryption_key.as_deref(), &password)
            .map_err(|e| ApiError::Internal(format!("password encryption failed: {e}")))?;
        active.password = Set(enc_password);
    }
    if let Some(url) = body.registry_url {
        active.registry_url = Set(url);
    }
    let updated = active.update(&state.db).await?;
    Ok(Json(RegistryResponse::from(updated)))
}

/// Query parameters for testing a registry connection on a specific server.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct TestRegistryConnectionQuery {
    /// Target server ID to run `docker login` on (defaults to local host).
    pub server_id: Option<String>,
}

/// Test a registry's credentials with `docker login --password-stdin`.
///
/// Runs on the local host by default or on a remote server via SSH when
/// `server_id` is supplied. The password is piped via stdin — never argv,
/// env, or logs.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/registry/{id}/test-connection",
    operation_id = "registry_test_registry_connection",
    tag = "registry",
    params(("id" = String, Path), TestRegistryConnectionQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_registry_connection(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TestRegistryConnectionQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Registry)?;
    if let Some(server_id) = tenancy::named_server(query.server_id.as_deref()) {
        tenancy::require_server(&auth, &state.db, server_id).await?;
    }
    let reg = oxploy_infra::db::services::infra::find_registry_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("registry {id} not found")))?;

    if oxploy_infra::docker::registry_auth::normalize_registry_address(&reg.registry_url).is_empty()
    {
        return Err(ApiError::BadRequest("registry url is empty".into()));
    }

    // J-20: decrypt the stored password (legacy plaintext passes
    // through unchanged) — never write ciphertext to `docker login`.
    let password = crypto::decrypt_value(state.encryption_key.as_deref(), &reg.password)
        .map_err(|e| ApiError::Internal(format!("password decryption failed: {e}")))?;

    let server_ctx =
        oxploy_infra::server::ServerContext::resolve(&state.db, query.server_id.as_deref())
            .await
            .map_err(|e| ApiError::Upstream(format!("failed to connect to server: {e}")))?;

    let login_res = server_ctx.docker_login(&reg.registry_url, &reg.username, &password).await;
    match login_res {
        Ok(session) => {
            server_ctx.docker_logout(session).await;
            server_ctx.close().await;
            Ok(Json(serde_json::json!({ "ok": true })))
        }
        Err(e) => {
            server_ctx.close().await;
            Err(ApiError::Upstream(e.to_string()))
        }
    }
}

/// Request body for the registries attached to a server.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AttachServerRegistriesRequest {
    /// The registries to attach. The ones attached before that are not
    /// named here go.
    pub registry_ids: Vec<String>,
}

/// The registries attached to a server, as the API sends them: without
/// their passwords.
async fn attached(state: &AppState, server_id: &str) -> Result<Vec<RegistryResponse>, ApiError> {
    Ok(oxploy_infra::db::services::infra::find_registries_of_server(&state.db, server_id)
        .await?
        .into_iter()
        .map(RegistryResponse::from)
        .collect())
}

/// List the registries attached to a server (SRV-023): a deploy on the
/// server logs into each of them.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/{id}/registries",
    operation_id = "registry_server_registries",
    tag = "registry",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<RegistryResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn server_registries(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(server_id): Path<String>,
) -> Result<Json<Vec<RegistryResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    Ok(Json(attached(&state, &server_id).await?))
}

/// Attach exactly the registries named to a server (SRV-023).
///
/// A deploy on the server runs `docker login` for each registry attached to
/// it, so an image of a private registry pulls there without the
/// application naming the registry.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/servers/{id}/registries",
    operation_id = "registry_attach_server_registries",
    tag = "registry",
    params(("id" = String, Path)),
    request_body = AttachServerRegistriesRequest,
    responses((status = OK, body = Vec<RegistryResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn attach_server_registries(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(server_id): Path<String>,
    Json(body): Json<AttachServerRegistriesRequest>,
) -> Result<Json<Vec<RegistryResponse>>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let mut registry_ids: Vec<String> =
        body.registry_ids.into_iter().filter(|id| !id.is_empty()).collect();
    registry_ids.sort();
    registry_ids.dedup();
    if oxploy_infra::db::services::core::find_server_by_id(&state.db, &server_id).await?.is_none() {
        return Err(ApiError::NotFound(format!("server {server_id} not found")));
    }
    for id in &registry_ids {
        oxploy_infra::db::services::infra::find_registry_by_id(&state.db, id)
            .await?
            .filter(|row| tenancy::sees_org(&auth, Some(&row.organization_id)))
            .ok_or_else(|| ApiError::NotFound(format!("registry {id} not found")))?;
    }
    oxploy_infra::db::services::infra::replace_server_registries(
        &state.db,
        &server_id,
        &registry_ids,
    )
    .await?;
    Ok(Json(attached(&state, &server_id).await?))
}

// ---------------------------------------------------------------------------
// The credentials a Swarm service update hands the nodes (DCK-022)
// ---------------------------------------------------------------------------

/// The image of a Swarm service, where its spec names one.
fn image_of(service: &bollard::models::Service) -> Option<&str> {
    service.spec.as_ref()?.task_template.as_ref()?.container_spec.as_ref()?.image.as_deref()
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

/// A registry of the panel with its password, read with the key of the API.
fn registry_auth(state: &AppState, registry: &registry::Model) -> Result<RegistryAuth, ApiError> {
    let password = crypto::decrypt_value(state.encryption_key.as_deref(), &registry.password)
        .map_err(|e| {
            ApiError::Internal(format!(
                "failed to decrypt the password of registry {}: {e}",
                registry.registry_name
            ))
        })?;
    Ok(RegistryAuth::new(registry.registry_url.clone(), registry.username.clone(), password)
        .with_image_prefix(registry.image_prefix.clone()))
}

/// The registries attached to the server `server_id`, as a deploy on it
/// logs into them (SRV-023). The panel host has none.
async fn attached_registries(
    state: &AppState,
    server_id: Option<&str>,
) -> Result<Vec<RegistryAuth>, ApiError> {
    let Some(id) = server_id.filter(|id| !id.is_empty() && *id != "local") else {
        return Ok(Vec::new());
    };
    oxploy_infra::db::services::infra::find_registries_of_server(&state.db, id)
        .await?
        .iter()
        .map(|registry| registry_auth(state, registry))
        .collect()
}

/// The registry an application names, as a deploy of it logs into: the one
/// its build pushes to, else its own, else the username and the password
/// kept on the application for a `docker` source. A registry that is gone
/// gives none, as it does on a deploy.
async fn application_registry(
    state: &AppState,
    app: &application::Model,
) -> Result<Option<RegistryAuth>, ApiError> {
    let named = app
        .build_registry_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .or_else(|| app.registry_id.as_deref().filter(|id| !id.is_empty()));
    if let Some(id) = named {
        if let Some(registry) =
            oxploy_infra::db::services::infra::find_registry_by_id(&state.db, id).await?
        {
            return registry_auth(state, &registry).map(Some);
        }
        tracing::warn!(
            application = %app.app_name,
            registry_id = %id,
            "registry not found, its services are updated without its credentials"
        );
        return Ok(None);
    }
    let (Some(username), Some(stored)) = (
        app.username.as_deref().filter(|u| !u.is_empty()),
        app.password.as_deref().filter(|p| !p.is_empty()),
    ) else {
        return Ok(None);
    };
    let password = crypto::decrypt_value(state.encryption_key.as_deref(), stored).map_err(|e| {
        ApiError::Internal(format!(
            "failed to decrypt the registry password of application {}: {e}",
            app.app_name
        ))
    })?;
    let registry_url = app
        .registry_url
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .unwrap_or("https://index.docker.io/v1/");
    Ok(Some(RegistryAuth::new(registry_url.to_owned(), username.to_owned(), password)))
}

/// The registry credentials the nodes of a server pull an image with, as a
/// deploy on it finds them (SRV-023): the registry the application names,
/// else one attached to the server.
#[derive(Debug, Default)]
pub(crate) struct PullCredentials {
    application: Option<RegistryAuth>,
    attached: Vec<RegistryAuth>,
}

impl PullCredentials {
    /// For the services of `application` on the server `server_id`, which
    /// names no remote server for the panel host.
    pub(crate) async fn of_application(
        state: &AppState,
        server_id: Option<&str>,
        app: &application::Model,
    ) -> Result<Self, ApiError> {
        Ok(Self {
            application: application_registry(state, app).await?,
            attached: attached_registries(state, server_id).await?,
        })
    }

    /// For the services of no application of Oxploy on the server
    /// `server_id`: the registries attached to it alone.
    pub(crate) async fn of_server(
        state: &AppState,
        server_id: Option<&str>,
    ) -> Result<Self, ApiError> {
        Ok(Self { application: None, attached: attached_registries(state, server_id).await? })
    }

    /// For each of `services`, by name: those of the application of Oxploy a
    /// service runs for, as its name is `oxploy-{app_name}`, else the
    /// registries attached to the server alone.
    pub(crate) async fn of_services(
        state: &AppState,
        server_id: Option<&str>,
        services: &[bollard::models::Service],
    ) -> Result<std::collections::HashMap<String, Self>, ApiError> {
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
        let attached = attached_registries(state, server_id).await?;
        let mut of = std::collections::HashMap::with_capacity(services.len());
        for service in services {
            let name = service_name_of(service);
            if of.contains_key(&name) {
                continue;
            }
            let application = match name.strip_prefix("oxploy-") {
                Some(app_name) => application::Entity::find()
                    .filter(application::Column::AppName.eq(app_name))
                    .one(&state.db)
                    .await
                    .map_err(|e| {
                        ApiError::Internal(format!("failed to look up application {app_name}: {e}"))
                    })?,
                None => None,
            };
            let application = match application {
                Some(app) => application_registry(state, &app).await?,
                None => None,
            };
            of.insert(name, Self { application, attached: attached.clone() });
        }
        Ok(of)
    }

    /// The credentials to pull the image of `service` with, picked as a
    /// deploy picks them with `auth_for_image`: `None` where the service
    /// names no image or no registry of the panel serves one it names.
    pub(crate) fn of_service(
        &self,
        service: &bollard::models::Service,
    ) -> Option<DockerCredentials> {
        let image = image_of(service)?;
        auth_for_image(self.application.as_ref(), &self.attached, image)
            .filter(|ra| ra.is_valid())
            .map(RegistryAuth::to_auth_config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- RegistryResponse (Serialize) ----

    #[test]
    fn test_registry_response_serialize_full() {
        let resp = RegistryResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            registry_name: "my-registry".into(),
            image_prefix: Some("my-org/".into()),
            username: "deploy-user".into(),
            registry_url: "https://ghcr.io".into(),
            registry_type: "cloud".into(),
            organization_id: "org-1".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize RegistryResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["registry_name"], "my-registry");
        assert_eq!(json["image_prefix"], "my-org/");
        assert_eq!(json["username"], "deploy-user");
        assert_eq!(json["registry_url"], "https://ghcr.io");
        assert_eq!(json["registry_type"], "cloud");
        assert_eq!(json["organization_id"], "org-1");
    }

    #[test]
    fn test_registry_response_serialize_optional_none() {
        let resp = RegistryResponse {
            id: "01J0000000000000000000001".into(),
            registry_name: "reg".into(),
            image_prefix: None,
            username: "user".into(),
            registry_url: "https://registry.example.com".into(),
            registry_type: "self-hosted".into(),
            organization_id: "default".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["image_prefix"], serde_json::Value::Null);
    }

    #[test]
    fn test_registry_response_serialize_self_hosted_type() {
        let resp = RegistryResponse {
            id: "01J0000000000000000000001".into(),
            registry_name: "local".into(),
            image_prefix: None,
            username: "admin".into(),
            registry_url: "https://registry.local".into(),
            registry_type: "self-hosted".into(),
            organization_id: "default".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["registry_type"], "self-hosted");
    }

    // ---- ListRegistryQuery (Deserialize) ----

    #[test]
    fn test_list_registry_query_deserialize_empty() {
        let raw = r#"{}"#;
        let req: ListRegistryQuery = serde_json::from_str(raw).expect("deserialize empty query");
        assert!(req.organization_id.is_none());
        assert!(req.page.is_none());
        assert!(req.per_page.is_none());
    }

    #[test]
    fn test_list_registry_query_deserialize_with_filters() {
        let raw = r#"{"organization_id":"org-1","page":2,"per_page":100}"#;
        let req: ListRegistryQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.organization_id.as_deref(), Some("org-1"));
        assert_eq!(req.page, Some(2));
        assert_eq!(req.per_page, Some(100));
    }

    #[test]
    fn test_list_registry_query_deserialize_only_org() {
        let raw = r#"{"organization_id":"org-xyz"}"#;
        let req: ListRegistryQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.organization_id.as_deref(), Some("org-xyz"));
        assert!(req.page.is_none());
        assert!(req.per_page.is_none());
    }

    // ---- CreateRegistryRequest (Deserialize) ----

    #[test]
    fn test_create_registry_request_deserialize_cloud() {
        let raw = r#"{
            "registry_name":"ghcr",
            "username":"octocat",
            "password":"ghp_xxx",
            "registry_url":"https://ghcr.io",
            "registry_type":"cloud",
            "organization_id":"org-1"
        }"#;
        let req: CreateRegistryRequest =
            serde_json::from_str(raw).expect("deserialize cloud registry");
        assert_eq!(req.registry_name, "ghcr");
        assert!(req.image_prefix.is_none());
        assert_eq!(req.username, "octocat");
        assert_eq!(req.password, "ghp_xxx");
        assert_eq!(req.registry_url, "https://ghcr.io");
        assert_eq!(req.registry_type, "cloud");
        assert_eq!(req.organization_id, "org-1");
    }

    #[test]
    fn test_create_registry_request_deserialize_self_hosted() {
        let raw = r#"{
            "registry_name":"local-reg",
            "image_prefix":"myorg/",
            "username":"admin",
            "password":"secret123",
            "registry_url":"https://registry.local:5000",
            "registry_type":"self-hosted",
            "organization_id":"org-2"
        }"#;
        let req: CreateRegistryRequest =
            serde_json::from_str(raw).expect("deserialize self-hosted registry");
        assert_eq!(req.registry_name, "local-reg");
        assert_eq!(req.image_prefix.as_deref(), Some("myorg/"));
        assert_eq!(req.username, "admin");
        assert_eq!(req.password, "secret123");
        assert_eq!(req.registry_url, "https://registry.local:5000");
        assert_eq!(req.registry_type, "self-hosted");
        assert_eq!(req.organization_id, "org-2");
    }

    #[test]
    fn test_create_registry_request_deserialize_null_image_prefix() {
        let raw = r#"{
            "registry_name":"reg",
            "image_prefix":null,
            "username":"u",
            "password":"p",
            "registry_url":"https://r.example.com",
            "registry_type":"cloud",
            "organization_id":"o1"
        }"#;
        let req: CreateRegistryRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.image_prefix.is_none());
    }

    #[test]
    fn test_create_registry_request_deserialize_empty_name_fails_validation() {
        let raw = r#"{
            "registry_name":"",
            "username":"u",
            "password":"p",
            "registry_url":"https://r.example.com",
            "registry_type":"cloud",
            "organization_id":"o1"
        }"#;
        let req: CreateRegistryRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_registry_request_deserialize_empty_org_fails_validation() {
        let raw = r#"{
            "registry_name":"reg",
            "username":"u",
            "password":"p",
            "registry_url":"https://r.example.com",
            "registry_type":"cloud",
            "organization_id":""
        }"#;
        let req: CreateRegistryRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_registry_request_deserialize_invalid_url_fails_validation() {
        let raw = r#"{
            "registry_name":"reg",
            "username":"u",
            "password":"p",
            "registry_url":"not-a-url",
            "registry_type":"cloud",
            "organization_id":"o1"
        }"#;
        let req: CreateRegistryRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_registry_request_deserialize_case_insensitive_type() {
        let raw = r#"{
            "registry_name":"Reg",
            "username":"u",
            "password":"p",
            "registry_url":"https://r.example.com",
            "registry_type":"CLOUD",
            "organization_id":"o1"
        }"#;
        let req: CreateRegistryRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.registry_type, "CLOUD");
    }

    // ---- J-20: password encrypted at rest ----

    /// What create/update store must never be the plaintext password, and
    /// `test_registry_connection`'s decrypt path must recover it exactly.
    /// Legacy plaintext (no `enc:` prefix) passes through for fix-forward
    /// migration of pre-encryption rows.
    #[test]
    fn stored_password_is_ciphertext_and_decrypts_back() {
        let key_hex = oxploy_auth::generate_key();
        let key = oxploy_auth::parse_key(&key_hex).unwrap();
        let plaintext = "PLAINTEXT-PROOF-zx9";

        let stored = crypto::encrypt_value(Some(&key), plaintext).unwrap();
        assert_ne!(stored, plaintext, "stored value must not be plaintext");
        assert!(stored.starts_with("enc:"), "encrypted values carry the enc: prefix");

        let recovered = crypto::decrypt_value(Some(&key), &stored).unwrap();
        assert_eq!(recovered, plaintext);

        // Legacy plaintext row (pre-J-20) still reads back usable.
        let legacy = crypto::decrypt_value(Some(&key), plaintext).unwrap();
        assert_eq!(legacy, plaintext);
    }
}
