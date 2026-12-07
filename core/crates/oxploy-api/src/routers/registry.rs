//! Registry management endpoints.

#![allow(missing_docs)]

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize)]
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

#[derive(Debug, Deserialize)]
pub struct ListRegistryQuery {
    pub organization_id: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

#[instrument(skip_all)]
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
    if let Some(org_id) = query.organization_id {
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
pub async fn create_registry(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateRegistryRequest>,
) -> Result<Json<RegistryResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Registry)?;
    body.validate()?;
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
        body.organization_id,
    )
    .await?;
    Ok(Json(RegistryResponse::from(reg)))
}

#[instrument(skip_all)]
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
#[derive(Debug, Default, Deserialize)]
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
pub async fn test_registry_connection(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TestRegistryConnectionQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Registry)?;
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
        if oxploy_infra::db::services::infra::find_registry_by_id(&state.db, id).await?.is_none() {
            return Err(ApiError::NotFound(format!("registry {id} not found")));
        }
    }
    oxploy_infra::db::services::infra::replace_server_registries(
        &state.db,
        &server_id,
        &registry_ids,
    )
    .await?;
    Ok(Json(attached(&state, &server_id).await?))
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
