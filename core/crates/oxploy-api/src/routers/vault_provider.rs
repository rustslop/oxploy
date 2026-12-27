//! Vault / secrets-manager provider endpoints (proxy-domains task 9).
//!
//! Maps to: `dokploy/packages/server/src/routers/vault-provider.ts` +
//! `services/vault-provider.ts`. Provider configs (tokens, endpoints) are
//! stored AES-256-GCM encrypted and masked in responses. Assignment of a
//! provider to compose services is stored in the `assignments` JSON column.
//!
//! A deploy reads a secret when a variable refers to one as
//! `${{vault.provider/name}}` (`oxploy_jobs::vault`, P15.S05); the link of an
//! application or of a compose to a provider is `routers::secret_manager`.

#![allow(missing_docs)]

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use crate::tenancy;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::secret_manager_link;
use oxploy_providers::vault::{SecretManager, SecretManagerClient, VaultError};
use sea_orm::{ActiveModelTrait, EntityTrait, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use oxploy_infra::db::entities::enums::VaultProviderType;
use oxploy_infra::db::entities::vault_provider as entity;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct VaultProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    /// Config with credential values masked.
    pub config: serde_json::Value,
    pub assignments: serde_json::Value,
    pub organization_id: String,
    pub created_at: String,
}

fn mask_config(config: &serde_json::Value) -> serde_json::Value {
    // Deny-by-default: EVERY string value is masked in responses — keys stay
    // visible so clients can see the config shape, values never leak
    // (non-string scalars carry no secret material).
    match config {
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                let masked = match v {
                    serde_json::Value::String(s) if !s.is_empty() => {
                        serde_json::Value::String("\u{2022}\u{2022}\u{2022}\u{2022}".to_owned())
                    }
                    other => other.clone(),
                };
                out.insert(k.clone(), masked);
            }
            serde_json::Value::Object(out)
        }
        other => other.clone(),
    }
}

impl From<entity::Model> for VaultProviderResponse {
    fn from(m: entity::Model) -> Self {
        Self {
            id: m.vault_provider_id,
            name: m.name,
            provider_type: format!("{:?}", m.provider_type).to_lowercase(),
            config: mask_config(&m.config),
            assignments: m.assignments,
            organization_id: m.organization_id,
            created_at: m.created_at,
        }
    }
}

fn parse_provider_type(raw: &str) -> Result<VaultProviderType, ApiError> {
    match raw {
        "hashicorp" => Ok(VaultProviderType::Hashicorp),
        "infisical" => Ok(VaultProviderType::Infisical),
        "aws" => Ok(VaultProviderType::Aws),
        "doppler" => Ok(VaultProviderType::Doppler),
        "azure" => Ok(VaultProviderType::Azure),
        "scaleway" => Ok(VaultProviderType::Scaleway),
        "phase" => Ok(VaultProviderType::Phase),
        other => Err(ApiError::BadRequest(format!(
            "unknown vault provider type '{other}' (expected hashicorp | infisical | aws | doppler | azure | scaleway | phase)"
        ))),
    }
}

fn encrypt_sensitive(
    key: Option<&Vec<u8>>,
    config: &serde_json::Value,
) -> Result<serde_json::Value, ApiError> {
    // Deny-by-default: EVERY string value is encrypted at rest — an
    // allowlist would silently store unknown credential keys (clientSecret,
    // apiKey, …) in plaintext.
    let serde_json::Value::Object(map) = config else {
        return Err(ApiError::BadRequest("config must be an object".into()));
    };
    let mut out = serde_json::Map::new();
    for (k, v) in map {
        let value = match v {
            serde_json::Value::String(s) if !s.is_empty() => serde_json::Value::String(
                crypto::encrypt_value(key, s).map_err(|e| ApiError::Internal(e.to_string()))?,
            ),
            other => other.clone(),
        };
        out.insert(k.clone(), value);
    }
    Ok(serde_json::Value::Object(out))
}

fn decrypt_sensitive(
    key: Option<&Vec<u8>>,
    config: &serde_json::Value,
) -> Result<serde_json::Value, ApiError> {
    let serde_json::Value::Object(map) = config else {
        return Ok(config.clone());
    };
    let mut out = serde_json::Map::new();
    for (k, v) in map {
        let value = match v {
            serde_json::Value::String(s) if s.starts_with("enc:") => serde_json::Value::String(
                crypto::decrypt_value(key, s).map_err(|e| ApiError::Internal(e.to_string()))?,
            ),
            other => other.clone(),
        };
        out.insert(k.clone(), value);
    }
    Ok(serde_json::Value::Object(out))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateVaultProviderRequest {
    pub name: String,
    pub provider_type: String,
    pub config: serde_json::Value,
    pub organization_id: String,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/vault-providers",
    operation_id = "vault_provider_create_vault_provider",
    tag = "vault_provider",
    request_body = CreateVaultProviderRequest,
    responses((status = OK, body = VaultProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_vault_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateVaultProviderRequest>,
) -> Result<Json<VaultProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;
    if body.name.trim().is_empty() {
        return Err(ApiError::BadRequest("name is required".into()));
    }
    let provider_type = parse_provider_type(&body.provider_type)?;
    let encrypted = encrypt_sensitive(state.encryption_key.as_deref(), &body.config)?;

    let organization_id =
        tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;

    let model = entity::ActiveModel {
        vault_provider_id: Set(ulid::Ulid::new().to_string()),
        name: Set(body.name.trim().to_owned()),
        provider_type: Set(provider_type),
        config: Set(encrypted),
        assignments: Set(serde_json::json!([])),
        organization_id: Set(organization_id),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
    };
    let created = model.insert(&state.db).await?;
    Ok(Json(VaultProviderResponse::from(created)))
}

#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListVaultProvidersQuery {
    pub organization_id: Option<String>,
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/vault-providers",
    operation_id = "vault_provider_list_vault_providers",
    tag = "vault_provider",
    params(ListVaultProvidersQuery),
    responses((status = OK, body = Vec<VaultProviderResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_vault_providers(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListVaultProvidersQuery>,
) -> Result<Json<Vec<VaultProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let items = entity::Entity::find()
        .all(&state.db)
        .await?
        .into_iter()
        .filter(|row| {
            tenancy::sees_org(&auth, Some(&row.organization_id))
                && query
                    .organization_id
                    .as_ref()
                    .is_none_or(|org| org == "default" || *org == row.organization_id)
        })
        .map(VaultProviderResponse::from)
        .collect();
    Ok(Json(items))
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/vault-providers/{id}",
    operation_id = "vault_provider_get_vault_provider",
    tag = "vault_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = VaultProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_vault_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<VaultProviderResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let m = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("vault provider {id} not found")))?;
    Ok(Json(VaultProviderResponse::from(m)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateVaultProviderRequest {
    pub name: Option<String>,
    pub config: Option<serde_json::Value>,
    /// Full replacement for the assignments array (project/env/service refs).
    pub assignments: Option<serde_json::Value>,
}

#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/vault-providers/{id}",
    operation_id = "vault_provider_update_vault_provider",
    tag = "vault_provider",
    params(("id" = String, Path)),
    request_body = UpdateVaultProviderRequest,
    responses((status = OK, body = VaultProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_vault_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateVaultProviderRequest>,
) -> Result<Json<VaultProviderResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    let existing = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("vault provider {id} not found")))?;

    let mut active: entity::ActiveModel = existing.clone().into();
    if let Some(name) = body.name {
        if name.trim().is_empty() {
            return Err(ApiError::BadRequest("name cannot be empty".into()));
        }
        active.name = Set(name.trim().to_owned());
    }
    if let Some(config) = body.config {
        active.config = Set(encrypt_sensitive(state.encryption_key.as_deref(), &config)?);
    }
    if let Some(assignments) = body.assignments {
        if !assignments.is_array() {
            return Err(ApiError::BadRequest("assignments must be an array".into()));
        }
        active.assignments = Set(assignments);
    }
    let updated = active.update(&state.db).await?;
    Ok(Json(VaultProviderResponse::from(updated)))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/vault-providers/{id}",
    operation_id = "vault_provider_delete_vault_provider",
    tag = "vault_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_vault_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;
    let existing = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("vault provider {id} not found")))?;
    let tx = state.db.begin().await?;
    entity::Entity::delete_by_id(existing.vault_provider_id.clone()).exec(&tx).await?;
    // A link to a provider that is gone reads as none (P15.S05).
    secret_manager_link::unlink_provider(&tx, &existing.vault_provider_id).await?;
    tx.commit().await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Provider connectivity (P15.S04)
// ---------------------------------------------------------------------------

/// The client of a stored provider, with its config decrypted for the time of
/// one request.
pub(crate) async fn provider_client(
    state: &AppState,
    id: &str,
) -> Result<SecretManagerClient, ApiError> {
    let provider = entity::Entity::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("vault provider {id} not found")))?;
    let manager = match provider.provider_type {
        VaultProviderType::Hashicorp => SecretManager::Hashicorp,
        VaultProviderType::Infisical => SecretManager::Infisical,
        VaultProviderType::Aws => SecretManager::Aws,
        VaultProviderType::Doppler => SecretManager::Doppler,
        VaultProviderType::Azure => SecretManager::Azure,
        VaultProviderType::Scaleway => SecretManager::Scaleway,
        VaultProviderType::Phase => SecretManager::Phase,
    };
    let config = decrypt_sensitive(state.encryption_key.as_deref(), &provider.config)?;
    SecretManagerClient::new(manager, &config).map_err(ApiError::from)
}

impl From<VaultError> for ApiError {
    fn from(error: VaultError) -> Self {
        match error {
            // A field the manager needs is not in the stored config: what was
            // saved is incomplete, and the provider was never asked.
            VaultError::MissingConfig { .. } => Self::BadRequest(error.to_string()),
            other => Self::Upstream(other.to_string()),
        }
    }
}

/// Test that the provider accepts the credentials stored for it. Read access
/// is enough for every manager: nothing is written to it.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/vault-providers/{id}/test-connection",
    operation_id = "vault_provider_test_vault_provider_connection",
    tag = "vault_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_vault_provider_connection(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    provider_client(&state, &id).await?.test_connection().await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// The names of the secrets the credentials of a provider reach. Each is a
/// reference a deploy can read. A value is never part of an answer.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SecretNames {
    pub names: Vec<String>,
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/vault-providers/{id}/secrets",
    operation_id = "vault_provider_list_vault_secret_names",
    tag = "vault_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = SecretNames)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_vault_secret_names(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SecretNames>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let names = provider_client(&state, &id).await?.list_secret_names().await?;
    Ok(Json(SecretNames { names }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_config_hides_every_value() {
        // Deny-by-default: even non-obvious credential keys are masked.
        let config = serde_json::json!({
            "apiUrl": "https://vault.example.com",
            "token": "hcs.xxxxx",
            "clientSecret": "super-secret",
            "secretsMount": "secret",
            "count": 3,
        });
        let masked = mask_config(&config);
        assert_eq!(masked["apiUrl"], "\u{2022}\u{2022}\u{2022}\u{2022}");
        assert_eq!(masked["token"], "\u{2022}\u{2022}\u{2022}\u{2022}");
        assert_eq!(masked["clientSecret"], "\u{2022}\u{2022}\u{2022}\u{2022}");
        assert_eq!(masked["secretsMount"], "\u{2022}\u{2022}\u{2022}\u{2022}");
        assert_eq!(masked["count"], 3); // non-string scalars pass through
        // Keys stay visible so clients see the config shape.
        let obj = masked.as_object().unwrap();
        assert!(obj.contains_key("apiUrl"));
    }

    #[test]
    fn encrypt_decrypt_sensitive_roundtrip() {
        let key = vec![9u8; 32];
        let config = serde_json::json!({
            "apiUrl": "https://vault.example.com",
            "token": "hcs.tok",
            "clientSecret": "cs",
        });
        let enc = encrypt_sensitive(Some(&key), &config).unwrap();
        // Deny-by-default: EVERY string value encrypted at rest.
        assert!(enc["apiUrl"].as_str().unwrap().starts_with("enc:"));
        assert!(enc["token"].as_str().unwrap().starts_with("enc:"));
        assert!(enc["clientSecret"].as_str().unwrap().starts_with("enc:"));
        let dec = decrypt_sensitive(Some(&key), &enc).unwrap();
        assert_eq!(dec["token"], "hcs.tok");
        assert_eq!(dec["apiUrl"], "https://vault.example.com");
        assert_eq!(dec["clientSecret"], "cs");
    }

    #[test]
    fn parse_provider_type_all() {
        assert!(parse_provider_type("hashicorp").is_ok());
        assert!(parse_provider_type("infisical").is_ok());
        assert!(parse_provider_type("aws").is_ok());
        assert!(parse_provider_type("doppler").is_ok());
        assert!(parse_provider_type("azure").is_ok());
        assert!(parse_provider_type("scaleway").is_ok());
        assert!(parse_provider_type("phase").is_ok());
        assert!(parse_provider_type("onering").is_err());
    }
}
