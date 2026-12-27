//! DNS provider endpoints (proxy-domains task 6).
//!
//! Maps to: `dokploy/packages/server/src/routers/dns-provider.ts` +
//! `services/dns-provider.ts`. Credentials are stored AES-256-GCM encrypted
//! (`enc:` prefix via [`crate::crypto`]) and never returned in responses —
//! responses mask credential values.

#![allow(missing_docs)]

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::proxy_sync;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use oxploy_infra::db::entities::dns_provider as entity;
use oxploy_infra::db::entities::enums::DnsProviderType;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DnsProviderResponse {
    pub id: String,
    pub name: String,
    pub provider_type: String,
    /// Credential map with every value masked.
    pub config: serde_json::Value,
    pub organization_id: String,
    pub created_at: String,
}

fn mask_config(config: &serde_json::Value) -> serde_json::Value {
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

impl From<entity::Model> for DnsProviderResponse {
    fn from(m: entity::Model) -> Self {
        Self {
            id: m.dns_provider_id,
            name: m.name,
            provider_type: format!("{:?}", m.provider_type).to_lowercase(),
            config: mask_config(&m.config),
            organization_id: m.organization_id,
            created_at: m.created_at,
        }
    }
}

/// One Cloudflare zone as `GET /dns-providers/{id}/zones` lists it.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct DnsZone {
    pub id: String,
    pub name: String,
    pub status: String,
}

impl DnsZone {
    fn from_cloudflare(value: &serde_json::Value) -> Option<Self> {
        Some(Self {
            id: value.get("id")?.as_str()?.to_owned(),
            name: value.get("name")?.as_str()?.to_owned(),
            status: value
                .get("status")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        })
    }
}

/// The zones a provider lists.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DnsZonesResponse {
    pub zones: Vec<DnsZone>,
}

/// One DNS record as Cloudflare answers it.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct DnsRecord {
    pub id: String,
    #[serde(rename = "type")]
    pub record_type: String,
    pub name: String,
    pub content: String,
    pub ttl: Option<i64>,
    pub proxied: Option<bool>,
    pub comment: Option<String>,
}

impl DnsRecord {
    pub(crate) fn from_cloudflare(value: &serde_json::Value) -> Option<Self> {
        Some(Self {
            id: value.get("id")?.as_str()?.to_owned(),
            record_type: value.get("type")?.as_str()?.to_owned(),
            name: value.get("name")?.as_str()?.to_owned(),
            content: value.get("content")?.as_str()?.to_owned(),
            ttl: value.get("ttl").and_then(serde_json::Value::as_i64),
            proxied: value.get("proxied").and_then(serde_json::Value::as_bool),
            comment: value.get("comment").and_then(serde_json::Value::as_str).map(str::to_owned),
        })
    }
}

/// The records of a zone.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DnsRecordsResponse {
    pub records: Vec<DnsRecord>,
}

/// One DNS record as the create and update routes answer it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DnsRecordResponse {
    pub record: DnsRecord,
}

/// The wire name of a provider type.
pub(crate) fn provider_type_name(provider_type: DnsProviderType) -> String {
    format!("{provider_type:?}").to_lowercase()
}

/// The key a provider's token is encrypted with. A token is never stored in
/// the clear: without `OXPLOY_DATA_KEY` the write is refused.
fn require_encryption(state: &AppState) -> Result<&Vec<u8>, ApiError> {
    state.encryption_key.as_deref().ok_or_else(|| {
        ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not set, so a DNS provider token cannot be stored encrypted".into(),
        )
    })
}

fn parse_provider_type(raw: &str) -> Result<DnsProviderType, ApiError> {
    match raw {
        "cloudflare" => Ok(DnsProviderType::Cloudflare),
        "route53" => Ok(DnsProviderType::Route53),
        "porkbun" => Ok(DnsProviderType::Porkbun),
        "infomaniak" => Ok(DnsProviderType::Infomaniak),
        other => Err(ApiError::BadRequest(format!(
            "unknown dns provider type '{other}' (expected cloudflare | route53 | porkbun | infomaniak)"
        ))),
    }
}

/// Encrypt every string value of a credential map for storage at rest.
fn encrypt_config(
    key: Option<&Vec<u8>>,
    config: &serde_json::Value,
) -> Result<serde_json::Value, ApiError> {
    let serde_json::Value::Object(map) = config else {
        return Err(ApiError::BadRequest("config must be an object".into()));
    };
    let mut out = serde_json::Map::new();
    for (k, v) in map {
        let value = match v {
            serde_json::Value::String(s) => serde_json::Value::String(
                crypto::encrypt_value(key, s).map_err(|e| ApiError::Internal(e.to_string()))?,
            ),
            other => other.clone(),
        };
        out.insert(k.clone(), value);
    }
    Ok(serde_json::Value::Object(out))
}

/// Decrypt every `enc:`-prefixed string value of a stored credential map.
fn decrypt_config(
    key: Option<&Vec<u8>>,
    config: &serde_json::Value,
) -> Result<serde_json::Value, ApiError> {
    let serde_json::Value::Object(map) = config else {
        return Ok(config.clone());
    };
    let mut out = serde_json::Map::new();
    for (k, v) in map {
        let value = match v {
            serde_json::Value::String(s) => serde_json::Value::String(
                crypto::decrypt_value(key, s).map_err(|e| ApiError::Internal(e.to_string()))?,
            ),
            other => other.clone(),
        };
        out.insert(k.clone(), value);
    }
    Ok(serde_json::Value::Object(out))
}

fn creds_map(config: &serde_json::Value) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    if let serde_json::Value::Object(map) = config {
        for (k, v) in map {
            if let serde_json::Value::String(s) = v {
                out.insert(k.clone(), s.clone());
            }
        }
    }
    out
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateDnsProviderRequest {
    pub name: String,
    pub provider_type: String,
    pub config: serde_json::Value,
    pub organization_id: String,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/dns-providers",
    operation_id = "dns_provider_create_dns_provider",
    tag = "dns_provider",
    request_body = CreateDnsProviderRequest,
    responses((status = OK, body = DnsProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_dns_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateDnsProviderRequest>,
) -> Result<Json<DnsProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;
    let organization_id =
        crate::tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;
    if body.name.trim().is_empty() {
        return Err(ApiError::BadRequest("name is required".into()));
    }
    let provider_type = parse_provider_type(&body.provider_type)?;
    let encrypted = encrypt_config(Some(require_encryption(&state)?), &body.config)?;

    let id = ulid::Ulid::new().to_string();
    let model = entity::ActiveModel {
        dns_provider_id: Set(id),
        name: Set(body.name.trim().to_owned()),
        provider_type: Set(provider_type),
        config: Set(encrypted),
        organization_id: Set(organization_id),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
        zones_synced_at: Set(None),
    };
    let created = model.insert(&state.db).await?;
    Ok(Json(DnsProviderResponse::from(created)))
}

#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListDnsProvidersQuery {
    pub organization_id: Option<String>,
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/dns-providers",
    operation_id = "dns_provider_list_dns_providers",
    tag = "dns_provider",
    params(ListDnsProvidersQuery),
    responses((status = OK, body = Vec<DnsProviderResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_dns_providers(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListDnsProvidersQuery>,
) -> Result<Json<Vec<DnsProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let organization_id =
        crate::tenancy::target_org(&auth, &state.db, query.organization_id.as_deref()).await?;
    let items = entity::Entity::find()
        .filter(entity::Column::OrganizationId.eq(organization_id))
        .all(&state.db)
        .await?;
    Ok(Json(items.into_iter().map(DnsProviderResponse::from).collect()))
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/dns-providers/{id}",
    operation_id = "dns_provider_get_dns_provider",
    tag = "dns_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = DnsProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_dns_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DnsProviderResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let m = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {id} not found")))?;
    Ok(Json(DnsProviderResponse::from(m)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateDnsProviderRequest {
    pub name: Option<String>,
    pub config: Option<serde_json::Value>,
}

#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/dns-providers/{id}",
    operation_id = "dns_provider_update_dns_provider",
    tag = "dns_provider",
    params(("id" = String, Path)),
    request_body = UpdateDnsProviderRequest,
    responses((status = OK, body = DnsProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_dns_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateDnsProviderRequest>,
) -> Result<Json<DnsProviderResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    let existing = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {id} not found")))?;

    let mut active: entity::ActiveModel = existing.clone().into();
    if let Some(name) = body.name {
        if name.trim().is_empty() {
            return Err(ApiError::BadRequest("name cannot be empty".into()));
        }
        active.name = Set(name.trim().to_owned());
    }
    if let Some(config) = body.config {
        active.config = Set(encrypt_config(Some(require_encryption(&state)?), &config)?);
    }
    let updated = active.update(&state.db).await?;

    // Keep the Traefik ACME DNS-01 challenge in sync with the credentials
    // (task 5) when this provider backs the letsencrypt resolver.
    let provider_type = format!("{:?}", updated.provider_type).to_lowercase();
    if let Ok(config) = decrypt_config(state.encryption_key.as_deref(), &updated.config)
        && let creds = creds_map(&config)
        && let Err(e) = proxy_sync::apply_dns_challenge(&state, &provider_type, &creds).await
    {
        tracing::warn!(
            provider_id = %updated.dns_provider_id,
            error = ?e,
            "failed to apply dnsChallenge (static config, env file, container env)"
        );
    }

    Ok(Json(DnsProviderResponse::from(updated)))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/dns-providers/{id}",
    operation_id = "dns_provider_delete_dns_provider",
    tag = "dns_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_dns_provider(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;
    let existing = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {id} not found")))?;
    // Deleting the provider would take the rows that track its records, and
    // leave the records themselves at the provider with nothing minding them.
    let tracked =
        super::managed_dns::tracked_record_count(&state.db, &existing.dns_provider_id).await?;
    if tracked > 0 {
        return Err(ApiError::Conflict(format!(
            "this DNS provider manages {tracked} record(s); remove the domains that use them, or \
             disable the Cloudflare Tunnels whose hostname they carry, first"
        )));
    }
    // The token of the provider is what deletes a tunnel it made at
    // Cloudflare (DNS-015): without it the tunnel would stay there for good.
    let tunnels = oxploy_infra::db::entities::server::Entity::find()
        .filter(
            oxploy_infra::db::entities::server::Column::CloudflareTunnelDnsProviderId
                .eq(&existing.dns_provider_id),
        )
        .count(&state.db)
        .await?;
    if tunnels > 0 {
        return Err(ApiError::Conflict(format!(
            "a Cloudflare Tunnel made through this DNS provider is still at Cloudflare, on \
             {tunnels} server(s); disable it on its server first"
        )));
    }
    entity::Entity::delete_by_id(existing.dns_provider_id).exec(&state.db).await?;
    let _ = proxy_sync::clear_dns_challenge(&state).await;
    Ok(Json(serde_json::json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Cloudflare API helpers
// ---------------------------------------------------------------------------

/// Asks the Cloudflare API, or the stand-in a test sets ([`AppState::dns_api_base`]), with the
/// token of a provider.
async fn cloudflare_get(
    base: &str,
    path: &str,
    token: &str,
) -> Result<serde_json::Value, ApiError> {
    let client = reqwest::Client::builder()
        .use_rustls_tls()
        .build()
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let resp = client
        .get(format!("{base}{path}"))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| ApiError::Upstream(format!("cloudflare request failed: {e}")))?;
    let status = resp.status();
    let body: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| ApiError::Upstream(format!("cloudflare response parse failed: {e}")))?;
    if !status.is_success() {
        let msg = body
            .pointer("/errors/0/message")
            .and_then(|m| m.as_str())
            .unwrap_or("cloudflare request failed");
        return Err(ApiError::Upstream(msg.to_owned()));
    }
    Ok(body)
}

pub(crate) fn require_cloudflare(
    provider: &entity::Model,
    key: Option<&Vec<u8>>,
) -> Result<String, ApiError> {
    if !matches!(provider.provider_type, DnsProviderType::Cloudflare) {
        return Err(ApiError::BadRequest(format!(
            "provider type '{:?}' does not support the cloudflare API surface",
            provider.provider_type
        )));
    }
    let config = decrypt_config(key, &provider.config)?;
    creds_map(&config)
        .get("dnsApiToken")
        .cloned()
        .ok_or_else(|| ApiError::BadRequest("dnsApiToken missing from provider config".into()))
}

/// Test that the provider credentials authenticate against the provider API.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/dns-providers/{id}/test-connection",
    operation_id = "dns_provider_test_dns_provider_connection",
    tag = "dns_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_dns_provider_connection(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let provider = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {id} not found")))?;

    match provider.provider_type {
        DnsProviderType::Cloudflare => {
            let token = require_cloudflare(&provider, state.encryption_key.as_deref())?;
            let body = cloudflare_get(&state.dns_api_base(), "/zones?per_page=1", &token).await?;
            let ok = body.pointer("/success").and_then(|s| s.as_bool()).unwrap_or(false);
            Ok(Json(serde_json::json!({ "ok": ok })))
        }
        other => Err(ApiError::Unavailable(format!(
            "testConnection for provider type '{other:?}' is not implemented yet"
        ))),
    }
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/dns-providers/{id}/zones",
    operation_id = "dns_provider_list_dns_zones",
    tag = "dns_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = DnsZonesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_dns_zones(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DnsZonesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let provider = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {id} not found")))?;
    let token = require_cloudflare(&provider, state.encryption_key.as_deref())?;
    let body = cloudflare_get(&state.dns_api_base(), "/zones?per_page=50", &token).await?;
    let zones = body
        .pointer("/result")
        .and_then(|r| r.as_array())
        .map_or_default(|zones| zones.iter().filter_map(DnsZone::from_cloudflare).collect());
    Ok(Json(DnsZonesResponse { zones }))
}

/// Query for DNS record listing.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListRecordsQuery {
    pub zone_id: String,
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/dns-providers/{id}/records",
    operation_id = "dns_provider_list_dns_records",
    tag = "dns_provider",
    params(("id" = String, Path), ListRecordsQuery),
    responses((status = OK, body = DnsRecordsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_dns_records(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListRecordsQuery>,
) -> Result<Json<DnsRecordsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let provider = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {id} not found")))?;
    let token = require_cloudflare(&provider, state.encryption_key.as_deref())?;
    let body = cloudflare_get(
        &state.dns_api_base(),
        &format!("/zones/{}/dns_records", query.zone_id),
        &token,
    )
    .await?;
    let records = body
        .pointer("/result")
        .and_then(|r| r.as_array())
        .map_or_default(|records| records.iter().filter_map(DnsRecord::from_cloudflare).collect());
    Ok(Json(DnsRecordsResponse { records }))
}

/// Request body for creating a DNS record.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateRecordRequest {
    pub zone_id: String,
    #[serde(rename = "type")]
    pub record_type: String,
    pub name: String,
    pub content: String,
    pub ttl: Option<i64>,
    pub proxied: Option<bool>,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/dns-providers/{id}/records",
    operation_id = "dns_provider_create_dns_record",
    tag = "dns_provider",
    params(("id" = String, Path)),
    request_body = CreateRecordRequest,
    responses((status = OK, body = DnsRecordResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_dns_record(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateRecordRequest>,
) -> Result<Json<DnsRecordResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Settings)?;
    let provider = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {id} not found")))?;
    let token = require_cloudflare(&provider, state.encryption_key.as_deref())?;

    let client = reqwest::Client::builder()
        .use_rustls_tls()
        .build()
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let payload = serde_json::json!({
        "type": body.record_type,
        "name": body.name,
        "content": body.content,
        "ttl": body.ttl.unwrap_or(1),
        "proxied": body.proxied.unwrap_or(false),
    });
    let resp = client
        .post(format!("{}/zones/{}/dns_records", state.dns_api_base(), body.zone_id))
        .bearer_auth(token)
        .json(&payload)
        .send()
        .await
        .map_err(|e| ApiError::Upstream(format!("cloudflare request failed: {e}")))?;
    let status = resp.status();
    let result: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| ApiError::Upstream(format!("cloudflare response parse failed: {e}")))?;
    if !status.is_success() {
        let msg = result
            .pointer("/errors/0/message")
            .and_then(|m| m.as_str())
            .unwrap_or("cloudflare record create failed");
        return Err(ApiError::Upstream(msg.to_owned()));
    }
    let created = result.pointer("/result").cloned().unwrap_or(serde_json::Value::Null);
    let record = DnsRecord::from_cloudflare(&created)
        .ok_or_else(|| ApiError::Upstream("cloudflare record create returned no record".into()))?;
    Ok(Json(DnsRecordResponse { record }))
}

/// Query for DNS record deletion.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct DeleteRecordQuery {
    pub zone_id: String,
    pub record_id: String,
}

#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/dns-providers/{id}/records",
    operation_id = "dns_provider_delete_dns_record",
    tag = "dns_provider",
    params(("id" = String, Path), DeleteRecordQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_dns_record(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DeleteRecordQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Settings)?;
    let provider = entity::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {id} not found")))?;
    let token = require_cloudflare(&provider, state.encryption_key.as_deref())?;

    let client = reqwest::Client::builder()
        .use_rustls_tls()
        .build()
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let resp = client
        .delete(format!(
            "{}/zones/{}/dns_records/{}",
            state.dns_api_base(),
            query.zone_id,
            query.record_id
        ))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| ApiError::Upstream(format!("cloudflare request failed: {e}")))?;
    if !resp.status().is_success() {
        return Err(ApiError::Upstream("cloudflare record delete failed".into()));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mask_config_hides_string_values() {
        let config = serde_json::json!({ "dnsApiToken": "supersecret", "count": 3 });
        let masked = mask_config(&config);
        assert_eq!(masked["dnsApiToken"], "\u{2022}\u{2022}\u{2022}\u{2022}");
        assert_ne!(masked["dnsApiToken"].as_str().unwrap(), "supersecret");
        assert_eq!(masked["count"], 3);
    }

    #[test]
    fn encrypt_decrypt_roundtrip() {
        let key = vec![7u8; 32];
        let config = serde_json::json!({ "dnsApiToken": "tok", "n": 1 });
        let enc = encrypt_config(Some(&key), &config).unwrap();
        assert_ne!(enc["dnsApiToken"], "tok");
        assert!(enc["dnsApiToken"].as_str().unwrap().starts_with("enc:"));
        let dec = decrypt_config(Some(&key), &enc).unwrap();
        assert_eq!(dec["dnsApiToken"], "tok");
        assert_eq!(dec["n"], 1);
    }

    #[test]
    fn parse_provider_type_all() {
        assert!(matches!(parse_provider_type("cloudflare").unwrap(), DnsProviderType::Cloudflare));
        assert!(matches!(parse_provider_type("route53").unwrap(), DnsProviderType::Route53));
        assert!(matches!(parse_provider_type("porkbun").unwrap(), DnsProviderType::Porkbun));
        assert!(matches!(parse_provider_type("infomaniak").unwrap(), DnsProviderType::Infomaniak));
        assert!(parse_provider_type("gandhi").is_err());
    }
}
