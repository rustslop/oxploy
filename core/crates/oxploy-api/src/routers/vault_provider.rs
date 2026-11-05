//! Vault / secrets-manager provider endpoints (proxy-domains task 9).
//!
//! Maps to: `dokploy/packages/server/src/routers/vault-provider.ts` +
//! `services/vault-provider.ts`. Provider configs (tokens, endpoints) are
//! stored AES-256-GCM encrypted and masked in responses. Assignment of a
//! provider to compose services is stored in the `assignments` JSON column.
//!
//! The deploy-time env-ref resolution hook (`${{ vault.PATH }}` style) is
//! documented for the compose pipeline (compose-templates plan cross-ref);
//! this router exposes CRUD + testConnection + listSecretNames.

#![allow(missing_docs, clippy::missing_errors_doc)]

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use oxploy_infra::db::entities::enums::VaultProviderType;
use oxploy_infra::db::entities::vault_provider as entity;

#[derive(Debug, Serialize)]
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
pub struct CreateVaultProviderRequest {
    pub name: String,
    pub provider_type: String,
    pub config: serde_json::Value,
    pub organization_id: String,
}

#[instrument(skip_all)]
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

    let model = entity::ActiveModel {
        vault_provider_id: Set(ulid::Ulid::new().to_string()),
        name: Set(body.name.trim().to_owned()),
        provider_type: Set(provider_type),
        config: Set(encrypted),
        assignments: Set(serde_json::json!([])),
        organization_id: Set(body.organization_id),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
    };
    let created = model.insert(&state.db).await?;
    Ok(Json(VaultProviderResponse::from(created)))
}

#[derive(Debug, Deserialize)]
pub struct ListVaultProvidersQuery {
    pub organization_id: Option<String>,
}

#[instrument(skip_all)]
pub async fn list_vault_providers(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListVaultProvidersQuery>,
) -> Result<Json<Vec<VaultProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let items = if let Some(org) = &query.organization_id {
        entity::Entity::find().filter(entity::Column::OrganizationId.eq(org)).all(&state.db).await?
    } else {
        entity::Entity::find().all(&state.db).await?
    };
    Ok(Json(items.into_iter().map(VaultProviderResponse::from).collect()))
}

#[instrument(skip_all)]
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
pub struct UpdateVaultProviderRequest {
    pub name: Option<String>,
    pub config: Option<serde_json::Value>,
    /// Full replacement for the assignments array (project/env/service refs).
    pub assignments: Option<serde_json::Value>,
}

#[instrument(skip_all)]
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
    entity::Entity::delete_by_id(existing.vault_provider_id).exec(&state.db).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Provider connectivity
// ---------------------------------------------------------------------------

fn config_string(config: &serde_json::Value, key: &str) -> Option<String> {
    config.get(key).and_then(|v| v.as_str()).map(str::to_owned)
}

async fn http_get_json(url: &str, token: &str) -> Result<serde_json::Value, ApiError> {
    let client = reqwest::Client::builder()
        .use_rustls_tls()
        .build()
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let resp = client
        .get(url)
        .bearer_auth(token)
        .header("X-Vault-Token", token)
        .send()
        .await
        .map_err(|e| ApiError::Upstream(format!("vault request failed: {e}")))?;
    let status = resp.status();
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| ApiError::Upstream(format!("vault response parse failed: {e}")))?;
    if !status.is_success() {
        return Err(ApiError::Upstream(format!("vault returned {status}")));
    }
    Ok(body)
}

/// Test that the provider endpoint + token authenticate.
#[instrument(skip_all)]
pub async fn test_vault_provider_connection(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let provider = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("vault provider {id} not found")))?;
    let config = decrypt_sensitive(state.encryption_key.as_deref(), &provider.config)?;

    match provider.provider_type {
        VaultProviderType::Hashicorp => {
            let endpoint = config_string(&config, "apiUrl")
                .ok_or_else(|| ApiError::BadRequest("apiUrl missing from config".into()))?;
            let token = config_string(&config, "token")
                .ok_or_else(|| ApiError::BadRequest("token missing from config".into()))?;
            http_get_json(&format!("{endpoint}/v1/sys/health"), &token).await?;
            Ok(Json(serde_json::json!({ "ok": true })))
        }
        other => Err(ApiError::Unavailable(format!(
            "testConnection for vault provider type '{other:?}' is not implemented yet"
        ))),
    }
}

/// List the secret names visible to the provider credentials.
#[instrument(skip_all)]
pub async fn list_vault_secret_names(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let provider = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("vault provider {id} not found")))?;
    let config = decrypt_sensitive(state.encryption_key.as_deref(), &provider.config)?;

    match provider.provider_type {
        VaultProviderType::Hashicorp => {
            let endpoint = config_string(&config, "apiUrl")
                .ok_or_else(|| ApiError::BadRequest("apiUrl missing from config".into()))?;
            let token = config_string(&config, "token")
                .ok_or_else(|| ApiError::BadRequest("token missing from config".into()))?;
            let mount = config_string(&config, "secretsMount").unwrap_or_else(|| "secret".into());
            let body =
                http_get_json(&format!("{endpoint}/v1/{mount}/metadata?list=true"), &token).await?;
            let keys = body.pointer("/data/keys").cloned().unwrap_or(serde_json::Value::Null);
            Ok(Json(serde_json::json!({ "secrets": keys })))
        }
        other => Err(ApiError::Unavailable(format!(
            "listSecretNames for vault provider type '{other:?}' is not implemented yet"
        ))),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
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
