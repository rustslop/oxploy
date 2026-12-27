//! Managed DNS (P09.S08): the zones a provider's token reaches, the records
//! Oxploy makes for saved domains, and Domain Connect for Cloudflare.
//!
//! A saved domain whose host falls in a zone of a Cloudflare provider gets an
//! `A` or `AAAA` record pointing at the public address of its server. The
//! record carries a comment naming the row that tracks it, and every domain
//! using the host has a reference to that row. The record is deleted when its
//! last reference goes, unless it was there before the first domain needed it
//! or was changed by hand since: those are never touched.
//!
//! A record Oxploy made follows the server (DNS-010): when the host is seen to again and the
//! record points at an address the server no longer has, it is changed there and in its row.
//! The hosts of the saved domains of a server are seen to when its address changes (DNS-011):
//! within the request while they are few, outside it and logged when there are many.
//! They are seen to when an application or a compose moves to another server (DNS-014): when
//! `PATCH /applications/{id}` writes its row, and when the job of a move switches it, which it
//! does through the `MoveFollowup` the server gives the worker pool (`move_followup`).
//! When the first public address of the server is of another family than it was, the record
//! Oxploy made of that family goes once the host has the one it needs now (DNS-012).
//! The server's address is read under the lock on the host (DNS-013): a pass that waited for
//! another brings the record to the address the server has when it runs, never back to one it had.
//!
//! The create and the release of one host run under a per-host lock inside a
//! transaction (`pg_advisory_xact_lock`), so a release cannot delete a record
//! that a create has just started to use. The outcome is reported with the
//! domain and logged; it never refuses the domain.

#![allow(missing_docs)]

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::dns_provider::{DnsRecord, DnsRecordResponse, require_cloudflare};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, State},
};
use base64::Engine as _;
use oxploy_domain::managed_dns::{
    ManagedDns, ManagedDnsStatus, RecordType, is_manageable, longest_covering, normalize_host,
    ownership_comment, public_addresses, record_type, same_content, split_host, zone_covers,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::DnsProviderType;
use oxploy_infra::db::entities::{
    dns_provider, dns_provider_zone, domain, managed_dns_record, managed_dns_record_reference,
    server,
};
use oxploy_infra::server::is_local_server_id;
use oxploy_jobs::dns_check::{domain_server, server_addresses};
use oxploy_jobs::transfer::{MoveFollowup, MovedResource};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseTransaction, DbErr,
    EntityTrait, PaginatorTrait, QueryFilter, QueryOrder, Set, Statement, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// How long one call to the DNS provider may take.
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(20);
/// The most pages one zone sync reads.
const MAX_ZONE_PAGES: u32 = 200;
/// Where Cloudflare's Domain Connect page lives.
const CLOUDFLARE_DOMAIN_CONNECT: &str = "https://dash.cloudflare.com/domainconnect";
/// The default service of the Oxploy template at a Domain Connect provider.
const DEFAULT_DOMAIN_CONNECT_SERVICE: &str = "hosting";
/// The default id of the key pair Oxploy signs Domain Connect URLs with.
const DEFAULT_DOMAIN_CONNECT_KEY_ID: &str = "_dcpubkeyv1";

// ---------------------------------------------------------------------------
// Cloudflare API
// ---------------------------------------------------------------------------

/// A zone as the provider lists it.
#[derive(Debug, Clone)]
struct RemoteZone {
    id: String,
    name: String,
    account_id: Option<String>,
    account_name: Option<String>,
}

/// A record as the provider writes it.
#[derive(Debug, Clone)]
pub(super) struct RemoteRecord {
    pub(super) id: String,
    pub(super) record_type: String,
    pub(super) name: String,
    pub(super) content: String,
    pub(super) comment: Option<String>,
}

fn text(value: &serde_json::Value, field: &str) -> Option<String> {
    value.get(field)?.as_str().map(str::to_owned)
}

fn remote_zone(value: &serde_json::Value) -> Option<RemoteZone> {
    Some(RemoteZone {
        id: text(value, "id")?,
        name: normalize_host(&text(value, "name")?),
        account_id: value
            .pointer("/account/id")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        account_name: value
            .pointer("/account/name")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
    })
}

pub(super) fn remote_record(value: &serde_json::Value) -> Option<RemoteRecord> {
    Some(RemoteRecord {
        id: text(value, "id")?,
        record_type: text(value, "type")?,
        name: normalize_host(&text(value, "name")?),
        content: text(value, "content")?,
        comment: text(value, "comment"),
    })
}

/// Calls to one Cloudflare account. The base is the Cloudflare API, or the
/// stand-in [`AppState::dns_api_base`] names. A tunnel made at Cloudflare
/// (DNS-015) speaks to the same API through it.
pub(super) struct Cloudflare {
    base: String,
    token: String,
    http: reqwest::Client,
}

impl Cloudflare {
    pub(super) fn new(base: String, token: String) -> Result<Self, ApiError> {
        let http = reqwest::Client::builder()
            .use_rustls_tls()
            .timeout(PROVIDER_TIMEOUT)
            .build()
            .map_err(|e| ApiError::Internal(e.to_string()))?;
        Ok(Self { base, token, http })
    }

    pub(super) async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&serde_json::Value>,
    ) -> Result<(u16, serde_json::Value), ApiError> {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .query(query);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.map_err(|e| {
            ApiError::Upstream(format!("the DNS provider could not be reached: {e}"))
        })?;
        let status = response.status().as_u16();
        let text = response.text().await.map_err(|e| {
            ApiError::Upstream(format!("the DNS provider's answer could not be read: {e}"))
        })?;
        let body = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
        Ok((status, body))
    }

    /// The `result` of an answer that succeeded.
    pub(super) fn result(
        status: u16,
        body: &serde_json::Value,
        what: &str,
    ) -> Result<serde_json::Value, ApiError> {
        let success = body.pointer("/success").and_then(serde_json::Value::as_bool) == Some(true);
        if !(200..300).contains(&status) || !success {
            let message = body
                .pointer("/errors/0/message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("the provider refused the request");
            return Err(ApiError::Upstream(format!(
                "the DNS provider could not {what}: {message}"
            )));
        }
        Ok(body.pointer("/result").cloned().unwrap_or(serde_json::Value::Null))
    }

    /// Every zone the token can read, a page at a time.
    async fn zones(&self) -> Result<Vec<RemoteZone>, ApiError> {
        let mut zones = Vec::new();
        let mut page: u32 = 1;
        loop {
            let number = page.to_string();
            let (status, body) = self
                .call(
                    reqwest::Method::GET,
                    "/zones",
                    &[("per_page", "50"), ("page", number.as_str())],
                    None,
                )
                .await?;
            let result = Self::result(status, &body, "list its zones")?;
            let returned = result.as_array().cloned().unwrap_or_default();
            let empty = returned.is_empty();
            zones.extend(returned.iter().filter_map(remote_zone));
            let total_pages = body
                .pointer("/result_info/total_pages")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(1)
                .max(1);
            if empty || u64::from(page) >= total_pages || page >= MAX_ZONE_PAGES {
                return Ok(zones);
            }
            page += 1;
        }
    }

    /// The records of `name` in a zone, of one type or of every type.
    pub(super) async fn records(
        &self,
        zone: &str,
        name: &str,
        of_type: Option<&str>,
    ) -> Result<Vec<RemoteRecord>, ApiError> {
        let mut query = vec![("name", name), ("per_page", "100")];
        if let Some(of_type) = of_type {
            query.push(("type", of_type));
        }
        let (status, body) = self
            .call(reqwest::Method::GET, &format!("/zones/{zone}/dns_records"), &query, None)
            .await?;
        let result = Self::result(status, &body, "list the records of a zone")?;
        Ok(result
            .as_array()
            .map_or_else(Vec::new, |records| records.iter().filter_map(remote_record).collect()))
    }

    /// One record, `None` when it is no longer there.
    async fn record(&self, zone: &str, id: &str) -> Result<Option<RemoteRecord>, ApiError> {
        let (status, body) = self
            .call(reqwest::Method::GET, &format!("/zones/{zone}/dns_records/{id}"), &[], None)
            .await?;
        if status == 404 {
            return Ok(None);
        }
        let result = Self::result(status, &body, "read a record")?;
        Ok(remote_record(&result))
    }

    async fn create(
        &self,
        zone: &str,
        record_type: &str,
        name: &str,
        content: &str,
        comment: &str,
    ) -> Result<RemoteRecord, ApiError> {
        let body = serde_json::json!({
            "type": record_type,
            "name": name,
            "content": content,
            "ttl": 1,
            "proxied": false,
            "comment": comment,
        });
        let (status, body) = self
            .call(reqwest::Method::POST, &format!("/zones/{zone}/dns_records"), &[], Some(&body))
            .await?;
        let result = Self::result(status, &body, "create the record")?;
        remote_record(&result)
            .ok_or_else(|| ApiError::Upstream("the DNS provider created no record".into()))
    }

    /// Change the given fields of a record and answer the record as it is now.
    async fn patch(
        &self,
        zone: &str,
        id: &str,
        fields: &serde_json::Value,
    ) -> Result<serde_json::Value, ApiError> {
        let (status, body) = self
            .call(
                reqwest::Method::PATCH,
                &format!("/zones/{zone}/dns_records/{id}"),
                &[],
                Some(fields),
            )
            .await?;
        Self::result(status, &body, "update the record")
    }

    /// Delete a record. `false` when it was already gone.
    async fn delete(&self, zone: &str, id: &str) -> Result<bool, ApiError> {
        let (status, body) = self
            .call(reqwest::Method::DELETE, &format!("/zones/{zone}/dns_records/{id}"), &[], None)
            .await?;
        if status == 404 {
            return Ok(false);
        }
        Self::result(status, &body, "delete the record")?;
        Ok(true)
    }
}

// ---------------------------------------------------------------------------
// Zone sync (DNS-006)
// ---------------------------------------------------------------------------

/// One stored zone.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StoredZone {
    pub zone_id: String,
    pub provider_zone_id: String,
    pub name: String,
    pub account_id: Option<String>,
    pub account_name: Option<String>,
}

impl From<dns_provider_zone::Model> for StoredZone {
    fn from(z: dns_provider_zone::Model) -> Self {
        Self {
            zone_id: z.zone_id,
            provider_zone_id: z.provider_zone_id,
            name: z.name,
            account_id: z.account_id,
            account_name: z.account_name,
        }
    }
}

/// One tracked record.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct StoredRecord {
    pub record_id: String,
    pub zone_id: String,
    pub provider_record_id: String,
    pub record_type: String,
    pub name: String,
    pub content: String,
    pub owned: bool,
    pub created_at: String,
    /// How many domains use the record.
    pub references: u32,
}

/// One zone as a zone sync found it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SyncedDnsZone {
    pub provider_zone_id: String,
    pub name: String,
    pub account_id: Option<String>,
    pub account_name: Option<String>,
}

/// What a zone sync found and stored.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SyncDnsZonesResponse {
    pub synced: usize,
    pub zones_synced_at: String,
    pub zones: Vec<SyncedDnsZone>,
}

/// The stored zones and tracked records of a provider.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ManagedDnsOverview {
    pub zones_synced_at: Option<String>,
    pub zones: Vec<StoredZone>,
    pub records: Vec<StoredRecord>,
}

async fn tracked_records(
    db: &sea_orm::DatabaseConnection,
    provider_id: &str,
) -> Result<Vec<StoredRecord>, DbErr> {
    let rows = managed_dns_record::Entity::find()
        .filter(managed_dns_record::Column::ProviderId.eq(provider_id))
        .order_by_asc(managed_dns_record::Column::Name)
        .all(db)
        .await?;
    let ids: Vec<String> = rows.iter().map(|r| r.record_id.clone()).collect();
    let references = if ids.is_empty() {
        Vec::new()
    } else {
        managed_dns_record_reference::Entity::find()
            .filter(managed_dns_record_reference::Column::RecordId.is_in(ids))
            .all(db)
            .await?
    };
    Ok(rows
        .into_iter()
        .map(|row| StoredRecord {
            references: references
                .iter()
                .filter(|reference| reference.record_id == row.record_id)
                .count() as u32,
            record_id: row.record_id,
            zone_id: row.zone_id,
            provider_record_id: row.provider_record_id,
            record_type: row.record_type,
            name: row.name,
            content: row.content,
            owned: row.owned,
            created_at: row.created_at,
        })
        .collect())
}

/// How many records Oxploy tracks for a provider.
pub(crate) async fn tracked_record_count(
    db: &sea_orm::DatabaseConnection,
    provider_id: &str,
) -> Result<u64, DbErr> {
    managed_dns_record::Entity::find()
        .filter(managed_dns_record::Column::ProviderId.eq(provider_id))
        .count(db)
        .await
}

/// Read every zone the token can reach and store them (DNS-006): a zone is
/// added or brought up to date, and one the token no longer reaches is
/// dropped unless a tracked record is in it.
#[instrument(skip_all, fields(provider_id = %id))]
#[utoipa::path(
    post,
    path = "/dns-providers/{id}/sync-zones",
    operation_id = "managed_dns_sync_dns_zones",
    tag = "managed_dns",
    params(("id" = String, Path)),
    responses((status = OK, body = SyncDnsZonesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn sync_dns_zones(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SyncDnsZonesResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    let provider = dns_provider::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {id} not found")))?;
    let token = require_cloudflare_api(&provider, state.encryption_key.as_deref())?;
    let zones = Cloudflare::new(state.dns_api_base(), token)?.zones().await?;
    let synced_at = chrono::Utc::now().to_rfc3339();

    let txn = state.db.begin().await?;
    for zone in &zones {
        let existing = dns_provider_zone::Entity::find()
            .filter(dns_provider_zone::Column::ProviderId.eq(&id))
            .filter(dns_provider_zone::Column::ProviderZoneId.eq(&zone.id))
            .one(&txn)
            .await?;
        match existing {
            Some(existing) => {
                let mut active: dns_provider_zone::ActiveModel = existing.into();
                active.name = Set(zone.name.clone());
                active.account_id = Set(zone.account_id.clone());
                active.account_name = Set(zone.account_name.clone());
                active.update(&txn).await?;
            }
            None => {
                dns_provider_zone::ActiveModel {
                    zone_id: Set(ulid::Ulid::new().to_string()),
                    provider_id: Set(id.clone()),
                    provider_zone_id: Set(zone.id.clone()),
                    name: Set(zone.name.clone()),
                    account_id: Set(zone.account_id.clone()),
                    account_name: Set(zone.account_name.clone()),
                }
                .insert(&txn)
                .await?;
            }
        }
    }
    let reached: Vec<String> = zones.iter().map(|zone| zone.id.clone()).collect();
    let stale = dns_provider_zone::Entity::find()
        .filter(dns_provider_zone::Column::ProviderId.eq(&id))
        .filter(dns_provider_zone::Column::ProviderZoneId.is_not_in(reached))
        .all(&txn)
        .await?;
    for zone in stale {
        let tracked = managed_dns_record::Entity::find()
            .filter(managed_dns_record::Column::ZoneId.eq(&zone.zone_id))
            .count(&txn)
            .await?;
        if tracked == 0 {
            dns_provider_zone::Entity::delete_by_id(zone.zone_id).exec(&txn).await?;
        }
    }
    let mut active: dns_provider::ActiveModel = provider.into();
    active.zones_synced_at = Set(Some(synced_at.clone()));
    active.update(&txn).await?;
    txn.commit().await?;

    tracing::info!(provider_id = %id, zones = zones.len(), "dns zones synced");
    let synced_zones = zones
        .iter()
        .map(|zone| SyncedDnsZone {
            provider_zone_id: zone.id.clone(),
            name: zone.name.clone(),
            account_id: zone.account_id.clone(),
            account_name: zone.account_name.clone(),
        })
        .collect();
    Ok(Json(SyncDnsZonesResponse {
        synced: zones.len(),
        zones_synced_at: synced_at,
        zones: synced_zones,
    }))
}

/// The zones a zone sync stored and the records Oxploy tracks for a provider.
#[instrument(skip_all, fields(provider_id = %id))]
#[utoipa::path(
    get,
    path = "/dns-providers/{id}/managed-dns",
    operation_id = "managed_dns_get_managed_dns",
    tag = "managed_dns",
    params(("id" = String, Path)),
    responses((status = OK, body = ManagedDnsOverview)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_managed_dns(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ManagedDnsOverview>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let provider = dns_provider::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {id} not found")))?;
    let zones = dns_provider_zone::Entity::find()
        .filter(dns_provider_zone::Column::ProviderId.eq(&id))
        .order_by_asc(dns_provider_zone::Column::Name)
        .all(&state.db)
        .await?;
    Ok(Json(ManagedDnsOverview {
        zones_synced_at: provider.zones_synced_at,
        zones: zones.into_iter().map(StoredZone::from).collect(),
        records: tracked_records(&state.db, &id).await?,
    }))
}

/// The provider's Cloudflare token, or `501` for a provider type whose API is
/// not built yet.
pub(crate) fn require_cloudflare_api(
    provider: &dns_provider::Model,
    key: Option<&Vec<u8>>,
) -> Result<String, ApiError> {
    if !matches!(provider.provider_type, DnsProviderType::Cloudflare) {
        return Err(ApiError::NotImplemented(format!(
            "zone sync and managed records are built for cloudflare only, not for {}",
            crate::routers::dns_provider::provider_type_name(provider.provider_type)
        )));
    }
    require_cloudflare(provider, key)
}

// ---------------------------------------------------------------------------
// Update a record (DNS-003)
// ---------------------------------------------------------------------------

/// The fields of a record to change; every one is optional.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateRecordRequest {
    /// The zone the record is in, as the provider names it.
    pub zone_id: String,
    pub name: Option<String>,
    pub content: Option<String>,
    pub ttl: Option<i64>,
    pub proxied: Option<bool>,
    pub comment: Option<String>,
}

/// `PATCH /dns-providers/{id}/records/{record_id}`: change a record at the
/// provider.
///
/// Only the fields sent change. A record Oxploy tracks is brought up to date
/// with the answer, and stops being its own when its comment no longer names
/// the tracked row.
#[instrument(skip_all, fields(provider_id = %id, record_id = %record_id))]
#[utoipa::path(
    patch,
    path = "/dns-providers/{id}/records/{record_id}",
    operation_id = "managed_dns_update_dns_record",
    tag = "managed_dns",
    params(("id" = String, Path), ("record_id" = String, Path)),
    request_body = UpdateRecordRequest,
    responses((status = OK, body = DnsRecordResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_dns_record(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, record_id)): Path<(String, String)>,
    Json(body): Json<UpdateRecordRequest>,
) -> Result<Json<DnsRecordResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Settings)?;
    if body.zone_id.trim().is_empty() || record_id.trim().is_empty() {
        return Err(ApiError::BadRequest("zoneId and the record id are required".into()));
    }
    let mut fields = serde_json::Map::new();
    if let Some(name) = body.name {
        fields.insert("name".into(), serde_json::Value::String(name));
    }
    if let Some(content) = body.content {
        fields.insert("content".into(), serde_json::Value::String(content));
    }
    if let Some(ttl) = body.ttl {
        fields.insert("ttl".into(), serde_json::Value::from(ttl));
    }
    if let Some(proxied) = body.proxied {
        fields.insert("proxied".into(), serde_json::Value::from(proxied));
    }
    if let Some(comment) = body.comment {
        fields.insert("comment".into(), serde_json::Value::String(comment));
    }
    if fields.is_empty() {
        return Err(ApiError::BadRequest(
            "nothing to update: send name, content, ttl, proxied or comment".into(),
        ));
    }
    let provider = dns_provider::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {id} not found")))?;
    let token = require_cloudflare(&provider, state.encryption_key.as_deref())?;
    let api = Cloudflare::new(state.dns_api_base(), token)?;
    let updated = api.patch(&body.zone_id, &record_id, &serde_json::Value::Object(fields)).await?;

    // Keep a tracked row in step with the record it names.
    if let Some(remote) = remote_record(&updated) {
        let zone = dns_provider_zone::Entity::find()
            .filter(dns_provider_zone::Column::ProviderId.eq(&id))
            .filter(dns_provider_zone::Column::ProviderZoneId.eq(&body.zone_id))
            .one(&state.db)
            .await?;
        let tracked = match zone {
            Some(zone) => {
                managed_dns_record::Entity::find()
                    .filter(managed_dns_record::Column::ZoneId.eq(&zone.zone_id))
                    .filter(managed_dns_record::Column::ProviderRecordId.eq(&record_id))
                    .one(&state.db)
                    .await?
            }
            None => None,
        };
        if let Some(tracked) = tracked {
            let mut active: managed_dns_record::ActiveModel = tracked.clone().into();
            active.record_type = Set(remote.record_type.clone());
            active.name = Set(remote.name.clone());
            active.content = Set(remote.content.clone());
            active.owned = Set(tracked.owned
                && remote.comment.as_deref()
                    == Some(ownership_comment(&tracked.record_id).as_str()));
            active.update(&state.db).await?;
        }
    }

    let record = DnsRecord::from_cloudflare(&updated)
        .ok_or_else(|| ApiError::Upstream("the DNS provider returned no record".into()))?;
    Ok(Json(DnsRecordResponse { record }))
}

// ---------------------------------------------------------------------------
// Records of saved domains (DNS-004, DNS-005)
// ---------------------------------------------------------------------------

/// Serialize the creates and releases of one host.
pub(super) async fn lock_host(txn: &DatabaseTransaction, host: &str) -> Result<(), DbErr> {
    txn.query_one(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pg_advisory_xact_lock(hashtext(current_schema() || ':managed-dns:' || $1))",
        [host.to_owned().into()],
    ))
    .await
    .map(|_| ())
}

/// The server a domain is deployed on, and the organization its DNS
/// providers belong to. The local host belongs to none, so every provider may
/// serve a domain deployed on it. The panel's own domain (DOM-017) is the
/// local host's own, and belongs to no organization either.
async fn domain_scope(
    db: &sea_orm::DatabaseConnection,
    domain: Option<&domain::Model>,
) -> Result<(Option<String>, Option<String>), DbErr> {
    let Some(domain) = domain else {
        return Ok((None, None));
    };
    let server_id =
        domain_server(db, domain.application_id.as_deref(), domain.compose_id.as_deref()).await?;
    let organization_id = match &server_id {
        Some(id) => server::Entity::find_by_id(id).one(db).await?.map(|s| s.organization_id),
        None => None,
    };
    Ok((server_id, organization_id))
}

/// The zones stored for the Cloudflare providers of an organization, each
/// with the name of its provider; every provider's when there is none.
async fn stored_zones(
    db: &sea_orm::DatabaseConnection,
    organization_id: Option<&str>,
) -> Result<Vec<(dns_provider_zone::Model, String)>, DbErr> {
    let mut providers = dns_provider::Entity::find();
    if let Some(organization_id) = organization_id {
        providers = providers.filter(dns_provider::Column::OrganizationId.eq(organization_id));
    }
    let providers: Vec<dns_provider::Model> = providers
        .all(db)
        .await?
        .into_iter()
        .filter(|provider| matches!(provider.provider_type, DnsProviderType::Cloudflare))
        .collect();
    let ids: Vec<String> =
        providers.iter().map(|provider| provider.dns_provider_id.clone()).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let zones = dns_provider_zone::Entity::find()
        .filter(dns_provider_zone::Column::ProviderId.is_in(ids))
        .all(db)
        .await?;
    Ok(zones
        .into_iter()
        .filter_map(|zone| {
            providers
                .iter()
                .find(|provider| provider.dns_provider_id == zone.provider_id)
                .map(|provider| (zone, provider.name.clone()))
        })
        .collect())
}

/// The Cloudflare zones that cover `host` with the longest name, each with
/// the name of its provider.
async fn covering_zones(
    db: &sea_orm::DatabaseConnection,
    organization_id: Option<&str>,
    host: &str,
) -> Result<Vec<(dns_provider_zone::Model, String)>, DbErr> {
    let zones = stored_zones(db, organization_id).await?;
    let covering: Vec<String> =
        longest_covering(zones.iter().map(|(zone, _)| zone.name.as_str()), host)
            .into_iter()
            .map(str::to_owned)
            .collect();
    Ok(zones.into_iter().filter(|(zone, _)| covering.contains(&zone.name)).collect())
}

/// Link a domain to a tracked record, once.
async fn reference(
    txn: &DatabaseTransaction,
    record_id: &str,
    domain_id: &str,
) -> Result<(), DbErr> {
    let linked = managed_dns_record_reference::Entity::find()
        .filter(managed_dns_record_reference::Column::RecordId.eq(record_id))
        .filter(managed_dns_record_reference::Column::DomainId.eq(domain_id))
        .count(txn)
        .await?
        > 0;
    if !linked {
        managed_dns_record_reference::ActiveModel {
            reference_id: Set(ulid::Ulid::new().to_string()),
            record_id: Set(record_id.to_owned()),
            domain_id: Set(domain_id.to_owned()),
        }
        .insert(txn)
        .await?;
    }
    Ok(())
}

/// The provider and the zone a result is about.
#[derive(Clone, Copy)]
struct At<'a> {
    provider_name: &'a str,
    zone_name: &'a str,
}

impl At<'_> {
    /// The result of one attempt on the record of `host`.
    fn result(
        self,
        host: &str,
        status: ManagedDnsStatus,
        message: String,
        record_type: RecordType,
        content: &str,
        owned: Option<bool>,
    ) -> ManagedDns {
        ManagedDns {
            host: host.to_owned(),
            status,
            message,
            provider: Some(self.provider_name.to_owned()),
            zone: Some(self.zone_name.to_owned()),
            record_type: Some(record_type),
            content: Some(content.to_owned()),
            owned,
        }
    }
}

/// Stop tracking a record: its row goes, and the record at the provider
/// stays as it is.
async fn forget(txn: &DatabaseTransaction, row: &managed_dns_record::Model) -> Result<(), DbErr> {
    managed_dns_record::Entity::delete_by_id(&row.record_id).exec(txn).await?;
    Ok(())
}

/// Bring a record Oxploy made for its host to `content`, the address the
/// server has now (DNS-010): at the provider, and in the row that tracks it.
/// The row keeps saying the record is Oxploy's only while the provider's
/// answer still carries the comment that names it.
async fn bring_record(
    api: &Cloudflare,
    txn: &DatabaseTransaction,
    provider_zone_id: &str,
    row: managed_dns_record::Model,
    remote: &RemoteRecord,
    content: &str,
) -> Result<managed_dns_record::Model, ApiError> {
    let moved =
        api.patch(provider_zone_id, &remote.id, &serde_json::json!({ "content": content })).await?;
    let moved = remote_record(&moved)
        .ok_or_else(|| ApiError::Upstream("the DNS provider answered with no record".into()))?;
    let owned =
        row.owned && moved.comment.as_deref() == Some(ownership_comment(&row.record_id).as_str());
    let mut active: managed_dns_record::ActiveModel = row.into();
    active.record_type = Set(moved.record_type);
    active.name = Set(moved.name);
    active.content = Set(moved.content);
    active.owned = Set(owned);
    active.update(txn).await.map_err(ApiError::from)
}

#[allow(clippy::too_many_lines)]
async fn ensure_inner(
    state: &AppState,
    domain: Option<&domain::Model>,
    host: &str,
) -> Result<Option<ManagedDns>, ApiError> {
    if !is_manageable(host) {
        return Ok(None);
    }
    let (server_id, organization_id) = domain_scope(&state.db, domain).await?;
    let zones = covering_zones(&state.db, organization_id.as_deref(), host).await?;
    let (zone, provider_name) = match zones.as_slice() {
        [] => return Ok(None),
        [(zone, provider_name)] => (zone, provider_name),
        _ => {
            return Ok(Some(ManagedDns::skipped(
                host,
                format!(
                    "several DNS providers manage the zone {} ({}); no record was made",
                    zones[0].0.name,
                    zones.iter().map(|(_, name)| name.as_str()).collect::<Vec<_>>().join(", ")
                ),
            )));
        }
    };
    let at = At { provider_name, zone_name: &zone.name };
    let provider = dns_provider::Entity::find_by_id(&zone.provider_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::Internal("the DNS provider of a zone is missing".into()))?;
    let api = Cloudflare::new(
        state.dns_api_base(),
        require_cloudflare_api(&provider, state.encryption_key.as_deref())?,
    )?;

    let txn = state.db.begin().await?;
    lock_host(&txn, host).await?;
    let Some(content) =
        public_addresses(&server_addresses(&state.db, server_id.as_deref()).await.addresses)
            .into_iter()
            .next()
    else {
        txn.rollback().await?;
        return Ok(Some(ManagedDns::skipped(
            host,
            "the server has no public address, so no record was made",
        )));
    };
    let content = content.to_string();
    let record_type = record_type(&content);
    let remote = api.records(&zone.provider_zone_id, host, Some(record_type.as_str())).await?;
    let mut matching: Option<RemoteRecord> = None;
    let mut others: Vec<RemoteRecord> = Vec::new();
    for record in remote {
        if same_content(&record.content, &content) {
            matching = Some(record);
        } else {
            others.push(record);
        }
    }
    let conflict = |other: &RemoteRecord| {
        at.result(
            host,
            ManagedDnsStatus::Conflict,
            format!("a record for {host} already points at {}; it was left alone", other.content),
            record_type,
            &other.content,
            None,
        )
    };

    let result = match (matching, others.as_slice()) {
        (Some(remote), []) => {
            let existing = managed_dns_record::Entity::find()
                .filter(managed_dns_record::Column::ZoneId.eq(&zone.zone_id))
                .filter(managed_dns_record::Column::ProviderRecordId.eq(&remote.id))
                .one(&txn)
                .await?;
            let known = existing.is_some();
            let owned = existing.as_ref().is_some_and(|row| made_by_oxploy(row, &remote));
            let row = match existing {
                Some(row) => {
                    let mut active: managed_dns_record::ActiveModel = row.into();
                    active.record_type = Set(remote.record_type.clone());
                    active.name = Set(host.to_owned());
                    active.content = Set(remote.content.clone());
                    active.owned = Set(owned);
                    active.update(&txn).await?
                }
                None => {
                    managed_dns_record::ActiveModel {
                        record_id: Set(ulid::Ulid::new().to_string()),
                        provider_id: Set(zone.provider_id.clone()),
                        zone_id: Set(zone.zone_id.clone()),
                        provider_record_id: Set(remote.id.clone()),
                        record_type: Set(remote.record_type.clone()),
                        name: Set(host.to_owned()),
                        content: Set(remote.content.clone()),
                        owned: Set(false),
                        created_at: Set(chrono::Utc::now().to_rfc3339()),
                        server_id: Set(None),
                    }
                    .insert(&txn)
                    .await?
                }
            };
            // The panel has no domain row to link; a domain has one.
            if let Some(domain) = domain {
                reference(&txn, &row.record_id, &domain.domain_id).await?;
            }
            let (status, message) = if !known {
                (
                    ManagedDnsStatus::Adopted,
                    format!(
                        "a record for {host} already pointed at {content}; it is used and was not changed"
                    ),
                )
            } else if domain.is_some() {
                (
                    ManagedDnsStatus::Referenced,
                    format!("the domain was added to the record for {host}"),
                )
            } else {
                // The panel links no row, so nothing was added: a host it was
                // given before has a record that is tracked still.
                (
                    ManagedDnsStatus::Referenced,
                    format!(
                        "a record for {host} that Oxploy tracks already points at {content}; it was left as it is"
                    ),
                )
            };
            at.result(host, status, message, record_type, &remote.content, Some(owned))
        }
        (None, []) => {
            // The id is made first, so the provider's comment can name the row.
            let record_id = ulid::Ulid::new().to_string();
            let created = api
                .create(
                    &zone.provider_zone_id,
                    record_type.as_str(),
                    host,
                    &content,
                    &ownership_comment(&record_id),
                )
                .await?;
            managed_dns_record::ActiveModel {
                record_id: Set(record_id.clone()),
                provider_id: Set(zone.provider_id.clone()),
                zone_id: Set(zone.zone_id.clone()),
                provider_record_id: Set(created.id),
                record_type: Set(created.record_type),
                name: Set(host.to_owned()),
                content: Set(created.content.clone()),
                owned: Set(true),
                created_at: Set(chrono::Utc::now().to_rfc3339()),
                server_id: Set(None),
            }
            .insert(&txn)
            .await?;
            if let Some(domain) = domain {
                reference(&txn, &record_id, &domain.domain_id).await?;
            }
            // The host has the record it needs now. One Oxploy made for it
            // of the other type points at the address the server had: it
            // goes, as a record nobody uses does (DNS-012).
            let retired = retire_other_records(state, &txn, host, record_type).await?;
            let mut made = format!("the record for {host} was made and points at {content}");
            for note in &retired.notes {
                made.push_str("; ");
                made.push_str(note);
            }
            let status =
                if retired.failed { ManagedDnsStatus::Failed } else { ManagedDnsStatus::Created };
            at.result(host, status, made, record_type, &created.content, Some(true))
        }
        (None, [only]) => {
            let tracked = managed_dns_record::Entity::find()
                .filter(managed_dns_record::Column::ZoneId.eq(&zone.zone_id))
                .filter(managed_dns_record::Column::ProviderRecordId.eq(&only.id))
                .one(&txn)
                .await?
                .filter(|row| made_by_oxploy(row, only));
            // A record Oxploy made, which it still tracks and which still
            // carries its comment, follows the server (DNS-010).
            match tracked {
                Some(row) => {
                    let brought =
                        bring_record(&api, &txn, &zone.provider_zone_id, row, only, &content).await;
                    match brought {
                        Ok(saved) => {
                            if let Some(domain) = domain {
                                reference(&txn, &saved.record_id, &domain.domain_id).await?;
                            }
                            let changed = format!(
                                "the record Oxploy made for {host} pointed at {}; it was changed to point at {content}",
                                only.content
                            );
                            at.result(
                                host,
                                ManagedDnsStatus::Updated,
                                changed,
                                record_type,
                                &saved.content,
                                Some(saved.owned),
                            )
                        }
                        Err(error) => {
                            let kept = format!(
                                "the record Oxploy made for {host} still points at {}: {}",
                                only.content,
                                super::panel_domain::reason(&error)
                            );
                            at.result(
                                host,
                                ManagedDnsStatus::Failed,
                                kept,
                                record_type,
                                &only.content,
                                Some(true),
                            )
                        }
                    }
                }
                None => conflict(only),
            }
        }
        (_, [only]) => conflict(only),
        (_, several) => at.result(
            host,
            ManagedDnsStatus::Conflict,
            format!("{} records for {host} already exist; they were left alone", several.len()),
            record_type,
            &content,
            None,
        ),
    };
    txn.commit().await?;
    Ok(Some(result))
}

/// After a domain row is saved with its host: make the record for the host,
/// use one that already points at the server, or report why neither happened.
pub(crate) async fn ensure_domain_record(
    state: &AppState,
    domain: &domain::Model,
) -> Option<ManagedDns> {
    let host = normalize_host(&domain.host);
    match ensure_inner(state, Some(domain), &host).await {
        Ok(Some(result)) => Some(result),
        Ok(None) => None,
        Err(error) => {
            tracing::warn!(
                domain_id = %domain.domain_id,
                host,
                error = ?error,
                "the DNS record of a saved domain could not be made"
            );
            let mut result = ManagedDns::skipped(
                &host,
                "the DNS provider could not be reached or refused; no record was made",
            );
            result.status = ManagedDnsStatus::Failed;
            Some(result)
        }
    }
}

/// After the panel's domain was moved: make the record for its new host, use
/// one that already points at the server, or report why neither happened
/// (DOM-017). The record is tracked as one of a saved domain; it has no
/// domain row to link, so it goes when the host is removed from the panel's
/// addresses and no domain uses it (`release_domain_record` with no domain).
pub(crate) async fn ensure_panel_record(state: &AppState, host: &str) -> Option<ManagedDns> {
    let host = normalize_host(host);
    match ensure_inner(state, None, &host).await {
        Ok(Some(result)) => Some(result),
        Ok(None) => None,
        Err(error) => {
            tracing::warn!(host, error = ?error, "the DNS record of the panel's domain could not be made");
            let mut result = ManagedDns::skipped(
                &host,
                "the DNS provider could not be reached or refused; no record was made",
            );
            result.status = ManagedDnsStatus::Failed;
            Some(result)
        }
    }
}

/// Whether `remote` is a record Oxploy made that nobody changed: the row that
/// tracks it says Oxploy made it, and the record still carries the comment
/// that names the row.
fn made_by_oxploy(row: &managed_dns_record::Model, remote: &RemoteRecord) -> bool {
    row.owned && remote.comment.as_deref() == Some(ownership_comment(&row.record_id).as_str())
}

/// Whether the record at the provider is still the one the row was made for.
fn changed_by_hand(remote: &RemoteRecord, row: &managed_dns_record::Model) -> bool {
    remote.record_type != row.record_type
        || remote.name != row.name
        || !same_content(&remote.content, &row.content)
        || remote.comment.as_deref() != Some(ownership_comment(&row.record_id).as_str())
}

/// The domains, other than `except`, whose host is `host`.
async fn other_domains_with_host(
    db: &sea_orm::DatabaseConnection,
    host: &str,
    except: Option<&str>,
) -> Result<Vec<String>, DbErr> {
    let domains = domain::Entity::find().all(db).await?;
    Ok(domains
        .into_iter()
        .filter(|domain| {
            Some(domain.domain_id.as_str()) != except && normalize_host(&domain.host) == host
        })
        .map(|domain| domain.domain_id)
        .collect())
}

fn rank(status: ManagedDnsStatus) -> u8 {
    match status {
        ManagedDnsStatus::Failed => 5,
        ManagedDnsStatus::ChangedExternally => 4,
        ManagedDnsStatus::NotOwned => 3,
        ManagedDnsStatus::Deleted => 2,
        ManagedDnsStatus::AlreadyGone => 1,
        _ => 0,
    }
}

/// The API of the provider a tracked record is at, with its zone and the
/// provider itself.
async fn record_api(
    state: &AppState,
    row: &managed_dns_record::Model,
) -> Result<(Cloudflare, dns_provider_zone::Model, dns_provider::Model), ApiError> {
    let zone = dns_provider_zone::Entity::find_by_id(&row.zone_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::Internal("the zone of a tracked DNS record is missing".into()))?;
    let provider =
        dns_provider::Entity::find_by_id(&row.provider_id).one(&state.db).await?.ok_or_else(
            || ApiError::Internal("the DNS provider of a tracked record is missing".into()),
        )?;
    let api = Cloudflare::new(
        state.dns_api_base(),
        require_cloudflare_api(&provider, state.encryption_key.as_deref())?,
    )?;
    Ok((api, zone, provider))
}

/// Delete the record `row` tracks as `release_one` deletes one nobody uses
/// (DNS-012): a record already gone, or changed at the provider since Oxploy
/// made it, is left alone, and the row stops tracking it either way. `Err`
/// when the provider could not be asked or refused: the record then stays as
/// it is, tracked.
pub(super) async fn retire_record(
    state: &AppState,
    txn: &DatabaseTransaction,
    row: &managed_dns_record::Model,
) -> Result<ManagedDnsStatus, ApiError> {
    let (api, zone, _) = record_api(state, row).await?;
    let retired = match api.record(&zone.provider_zone_id, &row.provider_record_id).await? {
        None => ManagedDnsStatus::AlreadyGone,
        Some(remote) if changed_by_hand(&remote, row) => ManagedDnsStatus::ChangedExternally,
        Some(_) => {
            if api.delete(&zone.provider_zone_id, &row.provider_record_id).await? {
                ManagedDnsStatus::Deleted
            } else {
                ManagedDnsStatus::AlreadyGone
            }
        }
    };
    forget(txn, row).await?;
    Ok(retired)
}

/// What became of the records Oxploy made for a host of another type than
/// the one just made for it (DNS-012).
struct Retired {
    /// What became of each, in a sentence.
    notes: Vec<String>,
    /// Whether the provider kept one it should have deleted.
    failed: bool,
}

/// Once a record of the type the server's address needs was made for `host`,
/// with the lock on the host held: the records Oxploy still tracks for the
/// host of another type go, as a record nobody uses does. A provider that
/// refuses one never undoes the record that was just made.
async fn retire_other_records(
    state: &AppState,
    txn: &DatabaseTransaction,
    host: &str,
    made: RecordType,
) -> Result<Retired, DbErr> {
    let rows = managed_dns_record::Entity::find()
        .filter(managed_dns_record::Column::Name.eq(host))
        .filter(managed_dns_record::Column::RecordType.ne(made.as_str()))
        .filter(managed_dns_record::Column::Owned.eq(true))
        .filter(managed_dns_record::Column::ServerId.is_null())
        .all(txn)
        .await?;
    let mut retired = Retired { notes: Vec::new(), failed: false };
    for row in &rows {
        let kind = row.record_type.as_str();
        let note = match retire_record(state, txn, row).await {
            Ok(ManagedDnsStatus::Deleted) => {
                format!(
                    "the {kind} record Oxploy made for {host}, which pointed at {}, was deleted",
                    row.content
                )
            }
            Ok(ManagedDnsStatus::AlreadyGone) => {
                format!("the {kind} record Oxploy made for {host} was already gone at the provider")
            }
            Ok(_) => format!(
                "the {kind} record for {host} was changed at the provider since Oxploy made it; it was left alone and is no longer tracked"
            ),
            Err(error) => {
                retired.failed = true;
                format!(
                    "the {kind} record Oxploy made for {host} still points at {}: {}",
                    row.content,
                    super::panel_domain::reason(&error)
                )
            }
        };
        retired.notes.push(note);
    }
    Ok(retired)
}

/// Release every reference of a domain to the records of a host, and delete a
/// record at the provider when the domain held its last reference and Oxploy
/// made it and nobody changed it.
async fn release_one(
    state: &AppState,
    row: &managed_dns_record::Model,
    domain_id: Option<&str>,
    host: &str,
) -> Result<Option<ManagedDns>, ApiError> {
    let (api, zone, provider) = record_api(state, row).await?;
    let at = At { provider_name: &provider.name, zone_name: &zone.name };

    let txn = state.db.begin().await?;
    lock_host(&txn, host).await?;
    let Some(current) = managed_dns_record::Entity::find_by_id(&row.record_id).one(&txn).await?
    else {
        return Ok(None);
    };
    if let Some(domain_id) = domain_id {
        managed_dns_record_reference::Entity::delete_many()
            .filter(managed_dns_record_reference::Column::RecordId.eq(&row.record_id))
            .filter(managed_dns_record_reference::Column::DomainId.eq(domain_id))
            .exec(&txn)
            .await?;
    }
    // Read after the reference went and under the lock, so a create that just
    // added a reference is seen.
    let remaining = managed_dns_record_reference::Entity::find()
        .filter(managed_dns_record_reference::Column::RecordId.eq(&row.record_id))
        .count(&txn)
        .await?;
    let still_used =
        remaining > 0 || !other_domains_with_host(&state.db, host, domain_id).await?.is_empty();
    let kept = record_type(&current.content);
    if still_used {
        txn.commit().await?;
        return Ok(Some(at.result(
            host,
            ManagedDnsStatus::InUse,
            format!("other domains still use {host}; the record stays"),
            kept,
            &current.content,
            Some(current.owned),
        )));
    }

    let gone = format!("the record for {host} was already gone at the provider");
    let result = if current.owned {
        match api.record(&zone.provider_zone_id, &current.provider_record_id).await? {
            None => {
                forget(&txn, &current).await?;
                at.result(host, ManagedDnsStatus::AlreadyGone, gone, kept, &current.content, None)
            }
            Some(remote) if changed_by_hand(&remote, &current) => {
                forget(&txn, &current).await?;
                at.result(
                    host,
                    ManagedDnsStatus::ChangedExternally,
                    format!(
                        "the record for {host} was changed at the provider since Oxploy made it; it was left alone"
                    ),
                    kept,
                    &current.content,
                    None,
                )
            }
            Some(_) => {
                let deleted =
                    api.delete(&zone.provider_zone_id, &current.provider_record_id).await?;
                forget(&txn, &current).await?;
                if deleted {
                    at.result(
                        host,
                        ManagedDnsStatus::Deleted,
                        format!("the record for {host} was deleted"),
                        kept,
                        &current.content,
                        None,
                    )
                } else {
                    at.result(
                        host,
                        ManagedDnsStatus::AlreadyGone,
                        gone,
                        kept,
                        &current.content,
                        None,
                    )
                }
            }
        }
    } else {
        forget(&txn, &current).await?;
        at.result(
            host,
            ManagedDnsStatus::NotOwned,
            format!("the record for {host} was made by hand; it was left alone"),
            kept,
            &current.content,
            None,
        )
    };
    txn.commit().await?;
    Ok(Some(result))
}

/// After a domain was deleted (`domain_id` is `None`) or its host changed
/// (`domain_id` is the domain): release its references to the records of the
/// host it no longer uses, and delete a record nobody uses and Oxploy made.
pub(crate) async fn release_domain_record(
    state: &AppState,
    domain_id: Option<&str>,
    host: &str,
) -> Option<ManagedDns> {
    let host = normalize_host(host);
    let outcome = async {
        let rows = managed_dns_record::Entity::find()
            .filter(managed_dns_record::Column::Name.eq(&host))
            // The record of a server's tunnel (DNS-015) goes when its tunnel is
            // disabled, not with a domain that once shared the host.
            .filter(managed_dns_record::Column::ServerId.is_null())
            .all(&state.db)
            .await?;
        let mut referenced = Vec::new();
        for row in rows {
            let linked = managed_dns_record_reference::Entity::find()
                .filter(managed_dns_record_reference::Column::RecordId.eq(&row.record_id))
                .filter(
                    managed_dns_record_reference::Column::DomainId
                        .eq(domain_id.unwrap_or_default()),
                )
                .count(&state.db)
                .await?
                > 0;
            if domain_id.is_none() || linked {
                referenced.push(row);
            }
        }
        let mut worst: Option<ManagedDns> = None;
        for row in &referenced {
            if let Some(result) = release_one(state, row, domain_id, &host).await?
                && worst.as_ref().is_none_or(|kept| rank(result.status) >= rank(kept.status))
            {
                worst = Some(result);
            }
        }
        Ok::<Option<ManagedDns>, ApiError>(worst)
    }
    .await;
    match outcome {
        Ok(Some(result)) => Some(result),
        Ok(None) => None,
        Err(error) => {
            tracing::warn!(domain_id, host, error = ?error, "the DNS record of a removed host could not be released");
            let mut result = ManagedDns::skipped(
                &host,
                "the DNS provider could not be reached or refused; the record was kept",
            );
            result.status = ManagedDnsStatus::Failed;
            Some(result)
        }
    }
}

// ---------------------------------------------------------------------------
// The records of the domains of a server, of an application and of a compose
// (DNS-011, DNS-014)
// ---------------------------------------------------------------------------

/// The most domains whose records are seen to before the request that changed
/// the address of their server, or the server of their application, answers.
/// Each costs the provider one or two calls, so with more the pass goes on
/// outside the request.
const MAX_DOMAINS_IN_REQUEST: usize = 4;

/// What brings the domains of a server to the address it has now (DNS-011).
const ADDRESS_CHANGED: &str = "a change of the address of its server";

/// What brings the domains of an application or of a compose to the address
/// their server has now (DNS-014).
const MOVED_TO_ANOTHER_SERVER: &str = "its move to another server";

/// Whether two ids name one server. The local host is stored as nothing,
/// empty or `local`.
pub(crate) fn same_server(one: Option<&str>, other: Option<&str>) -> bool {
    match (is_local_server_id(one), is_local_server_id(other)) {
        (true, true) => true,
        (false, false) => one == other,
        _ => false,
    }
}

/// Whether `domain` is one whose record is seen to: its host is one a record
/// can be made for, a zone of a configured DNS provider covers it, and no
/// domain taken already has the same host.
fn takes_record(
    zones: &[(dns_provider_zone::Model, String)],
    domain: &domain::Model,
    kept: &[domain::Model],
) -> bool {
    let host = normalize_host(&domain.host);
    is_manageable(&host)
        && zones.iter().any(|(zone, _)| zone_covers(&zone.name, &host))
        && !kept.iter().any(|other| normalize_host(&other.host) == host)
}

/// The enabled domains deployed on `server_id` whose host a zone of a
/// configured DNS provider covers, one for each host: the domains whose
/// records are seen to once the address of the server changed. The server of
/// a domain is that of its application or of its compose, and the local host
/// when neither says (`domain_server`).
async fn domains_under_managed_zones(
    db: &sea_orm::DatabaseConnection,
    server_id: Option<&str>,
) -> Result<Vec<domain::Model>, DbErr> {
    let zones = stored_zones(db, None).await?;
    if zones.is_empty() {
        return Ok(Vec::new());
    }
    let mut kept: Vec<domain::Model> = Vec::new();
    for domain in domain::Entity::find().filter(domain::Column::Enabled.eq(true)).all(db).await? {
        if !takes_record(&zones, &domain, &kept) {
            continue;
        }
        let deployed =
            domain_server(db, domain.application_id.as_deref(), domain.compose_id.as_deref())
                .await?;
        if same_server(deployed.as_deref(), server_id) {
            kept.push(domain);
        }
    }
    Ok(kept)
}

/// The enabled domains of `moved`, an application or a compose, whose host a
/// zone of a configured DNS provider covers, one for each host: the domains
/// whose records are seen to once it moved to another server.
async fn moved_domains_under_managed_zones(
    db: &sea_orm::DatabaseConnection,
    moved: &MovedResource,
) -> Result<Vec<domain::Model>, DbErr> {
    let zones = stored_zones(db, None).await?;
    if zones.is_empty() {
        return Ok(Vec::new());
    }
    let of_moved = domain::Entity::find().filter(domain::Column::Enabled.eq(true));
    let of_moved = match moved {
        MovedResource::Application(id) => of_moved.filter(domain::Column::ApplicationId.eq(id)),
        MovedResource::Compose(id) => of_moved.filter(domain::Column::ComposeId.eq(id)),
    };
    let mut kept: Vec<domain::Model> = Vec::new();
    for domain in of_moved.all(db).await? {
        if takes_record(&zones, &domain, &kept) {
            kept.push(domain);
        }
    }
    Ok(kept)
}

/// See to the record of each domain's host as when the domain is saved, and
/// log what became of it, as a release logs what became of a removed host.
/// `after` says what brought the domains to the address their server has now.
#[instrument(skip(state, domains), fields(domains = domains.len()))]
async fn see_to_records(state: &AppState, after: &'static str, domains: &[domain::Model]) {
    for domain in domains {
        let Some(outcome) = ensure_domain_record(state, domain).await else {
            // No provider of the domain's organization has a zone covering
            // the host, so there is no record to see to.
            continue;
        };
        if outcome.status == ManagedDnsStatus::Failed {
            tracing::warn!(
                domain_id = %domain.domain_id,
                host = %outcome.host,
                message = %outcome.message,
                "the DNS record of a domain could not be seen to after {after}"
            );
        } else {
            tracing::info!(
                domain_id = %domain.domain_id,
                host = %outcome.host,
                status = ?outcome.status,
                message = %outcome.message,
                "the DNS record of a domain was seen to after {after}"
            );
        }
    }
}

/// See to the records of the domains `found` names, within the request while
/// they are few and outside it and logged when there are many, or log why
/// they could not be read and leave them as they are.
async fn follow_domains(
    state: &AppState,
    found: Result<Vec<domain::Model>, DbErr>,
    after: &'static str,
) {
    let domains = match found {
        Ok(domains) => domains,
        Err(error) => {
            tracing::warn!(
                error = ?error,
                "the domains to see to after {after} could not be read; their DNS records were left as they were"
            );
            return;
        }
    };
    if domains.len() > MAX_DOMAINS_IN_REQUEST {
        let state = state.clone();
        tokio::spawn(async move {
            see_to_records(&state, after, &domains).await;
        });
        return;
    }
    see_to_records(state, after, &domains).await;
}

/// After the address of the server `server_id` names changed and its row is
/// written (the local host is `None`): see to the records of the enabled
/// domains on it whose host a zone of a configured DNS provider covers, as
/// `ensure_domain_record` does when one is saved, so that a record Oxploy
/// made for them points at the new address (DNS-011). A record made by hand
/// is left alone as then, and each outcome is logged. The request waits for
/// at most [`MAX_DOMAINS_IN_REQUEST`] domains; with more the pass goes on
/// outside it.
#[instrument(skip_all, fields(server_id = ?server_id))]
pub(crate) async fn follow_server_address(state: &AppState, server_id: Option<&str>) {
    let found = domains_under_managed_zones(&state.db, server_id).await;
    follow_domains(state, found, ADDRESS_CHANGED).await;
}

/// After an application or a compose moved to another server and its row is
/// written: see to the records of its enabled domains whose host a zone of a
/// configured DNS provider covers, as `follow_server_address` does for the
/// domains of a server whose address changed (DNS-014), so that a record
/// Oxploy made for them points at the address of the server it is on now. A
/// record made by hand is left alone as then, and each outcome is logged. A
/// request waits for at most [`MAX_DOMAINS_IN_REQUEST`] domains; with more
/// the pass goes on outside it. The job of a move is outside every request
/// already, and calls this through [`move_followup`].
#[instrument(skip_all, fields(moved = ?moved))]
pub(crate) async fn follow_move(state: &AppState, moved: &MovedResource) {
    let found = moved_domains_under_managed_zones(&state.db, moved).await;
    follow_domains(state, found, MOVED_TO_ANOTHER_SERVER).await;
}

/// What the worker pool calls once the job of a move switched an application
/// or a compose.
struct DnsFollowup(AppState);

impl MoveFollowup for DnsFollowup {
    fn follow(&self, moved: MovedResource) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        let state = self.0.clone();
        Box::pin(async move { follow_move(&state, &moved).await })
    }
}

/// What `oxploy serve` gives the worker pool, so that the job of a move has
/// the records of the domains of the application or the compose it switched
/// follow once its rows are written (DNS-014).
#[must_use]
pub fn move_followup(state: AppState) -> Arc<dyn MoveFollowup> {
    Arc::new(DnsFollowup(state))
}

// ---------------------------------------------------------------------------
// Domain Connect (DNS-007)
// ---------------------------------------------------------------------------

/// Where a Domain Connect apply URL sends a domain's host.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DomainConnectResponse {
    /// Whether an apply URL could be made.
    pub available: bool,
    /// The URL to open, which signs the user into their DNS provider and
    /// shows the record to apply.
    pub url: Option<String>,
    /// The zone the record is in.
    pub zone: Option<String>,
    /// The part of the host before the zone, empty for the zone itself.
    pub host: Option<String>,
    /// The address the record points at.
    pub address: Option<String>,
    /// Why no URL could be made.
    pub message: Option<String>,
}

/// The settings of Domain Connect, from the process environment or from
/// [`crate::state::AppState::set_domain_connect`] in tests.
#[derive(Clone)]
pub(crate) struct DomainConnectSettings {
    provider_id: String,
    service_id: String,
    key_id: String,
    private_key: String,
}

impl std::fmt::Debug for DomainConnectSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DomainConnectSettings")
            .field("provider_id", &self.provider_id)
            .field("service_id", &self.service_id)
            .field("key_id", &self.key_id)
            .field("private_key", &"<redacted>")
            .finish()
    }
}

impl DomainConnectSettings {
    /// Settings with the default service and key ids.
    pub(crate) fn new(provider_id: String, private_key: String) -> Self {
        Self {
            provider_id,
            service_id: DEFAULT_DOMAIN_CONNECT_SERVICE.to_owned(),
            key_id: DEFAULT_DOMAIN_CONNECT_KEY_ID.to_owned(),
            private_key,
        }
    }

    /// `None` when Domain Connect is not configured, and the reason when it
    /// is set up wrong.
    pub(crate) fn from_env() -> Option<Result<Self, String>> {
        let read = |name: &str| {
            std::env::var(name).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
        };
        let provider_id = read("OXPLOY_DOMAIN_CONNECT_PROVIDER_ID")?;
        let private_key = read("OXPLOY_DOMAIN_CONNECT_PRIVATE_KEY")?;
        Some(Ok(Self {
            provider_id,
            service_id: read("OXPLOY_DOMAIN_CONNECT_SERVICE_ID")
                .unwrap_or_else(|| DEFAULT_DOMAIN_CONNECT_SERVICE.to_owned()),
            key_id: read("OXPLOY_DOMAIN_CONNECT_KEY_ID")
                .unwrap_or_else(|| DEFAULT_DOMAIN_CONNECT_KEY_ID.to_owned()),
            private_key,
        }))
    }
}

/// Percent-encode as RFC 3986 does, with `~` unreserved: the bytes that are
/// signed are the bytes in the URL.
fn percent_encode(value: &str) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(char::from(byte));
            }
            _ => {
                out.push('%');
                let _ = write!(out, "{byte:02X}");
            }
        }
    }
    out
}

/// The Domain Connect signature of a query string: PKCS#1 v1.5 with SHA-256
/// over its bytes, in base64.
fn sign_query(private_key: &str, query: &str) -> Result<String, String> {
    use rsa::pkcs1::DecodeRsaPrivateKey;
    use rsa::pkcs8::DecodePrivateKey;
    use rsa::signature::{SignatureEncoding, Signer};

    let pem = private_key.replace("\\n", "\n");
    let key = rsa::RsaPrivateKey::from_pkcs8_pem(&pem)
        .or_else(|_| rsa::RsaPrivateKey::from_pkcs1_pem(&pem).map_err(|e| e.to_string()))
        .map_err(|e| {
            format!("OXPLOY_DOMAIN_CONNECT_PRIVATE_KEY is not an RSA private key in PEM: {e}")
        })?;
    let signer = rsa::pkcs1v15::SigningKey::<rsa::sha2::Sha256>::new(key);
    let signature = signer.sign(query.as_bytes());
    Ok(base64::engine::general_purpose::STANDARD.encode(signature.to_bytes()))
}

/// `GET /domains/{id}/domain-connect`: the URL that makes the record of the
/// domain's host at Cloudflare, where the user signs in and approves it.
///
/// The URL is signed with `OXPLOY_DOMAIN_CONNECT_PRIVATE_KEY`; the provider
/// checks it against the public key published as a TXT record at
/// `{key id}._domainconnect.{provider id}`, and applies the template
/// `OXPLOY_DOMAIN_CONNECT_SERVICE_ID` registered for `OXPLOY_DOMAIN_CONNECT_PROVIDER_ID`.
#[instrument(skip_all, fields(domain_id = %id))]
#[utoipa::path(
    get,
    path = "/domains/{id}/domain-connect",
    operation_id = "managed_dns_domain_connect_url",
    tag = "managed_dns",
    params(("id" = String, Path)),
    responses((status = OK, body = DomainConnectResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn domain_connect_url(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DomainConnectResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Domain)?;
    let domain = oxploy_infra::db::services::infra::find_domain_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("domain {id} not found")))?;
    let host = normalize_host(&domain.host);
    let unavailable = |message: String| DomainConnectResponse {
        available: false,
        url: None,
        zone: None,
        host: None,
        address: None,
        message: Some(message),
    };
    let settings = match state.domain_connect() {
        None => {
            return Ok(Json(unavailable(
                "Domain Connect is not configured: set OXPLOY_DOMAIN_CONNECT_PROVIDER_ID and OXPLOY_DOMAIN_CONNECT_PRIVATE_KEY".to_owned(),
            )));
        }
        Some(Err(reason)) => return Err(ApiError::Unavailable(reason)),
        Some(Ok(settings)) => settings,
    };
    if !is_manageable(&host) {
        return Ok(Json(unavailable(format!("{host} is not a host a DNS record can be made for"))));
    }
    let (server_id, organization_id) = domain_scope(&state.db, Some(&domain)).await?;
    let zones = covering_zones(&state.db, organization_id.as_deref(), &host).await?;
    let known_zone = zones.first().map(|(zone, _)| zone.name.as_str());
    let Some((zone, prefix)) = split_host(&host, known_zone) else {
        return Ok(Json(unavailable(format!("{host} has no zone in it"))));
    };
    let Some(address) =
        public_addresses(&server_addresses(&state.db, server_id.as_deref()).await.addresses)
            .into_iter()
            .next()
    else {
        return Ok(Json(unavailable(
            "the server has no public address a DNS record could point at".to_owned(),
        )));
    };
    let address = address.to_string();
    let signed = format!(
        "domain={}&host={}&ip={}",
        percent_encode(&zone),
        percent_encode(&prefix),
        percent_encode(&address)
    );
    let signature = sign_query(&settings.private_key, &signed).map_err(ApiError::Unavailable)?;
    let url = format!(
        "{CLOUDFLARE_DOMAIN_CONNECT}/v2/domainTemplates/providers/{}/services/{}/apply?{signed}&key={}&sig={}",
        percent_encode(&settings.provider_id),
        percent_encode(&settings.service_id),
        percent_encode(&settings.key_id),
        percent_encode(&signature)
    );
    Ok(Json(DomainConnectResponse {
        available: true,
        url: Some(url),
        zone: Some(zone),
        host: Some(prefix),
        address: Some(address),
        message: None,
    }))
}

const DKIM_COMMENT: &str = "oxploy-dkim";

/// What publishing a DKIM record will change, settled before anything is saved.
pub(crate) struct DkimRecordPlan {
    api: Cloudflare,
    zone_id: String,
    name: String,
    record_id: Option<String>,
    content: Option<String>,
}

fn same_txt(a: &str, b: &str) -> bool {
    let plain = |v: &str| v.chars().filter(|c| *c != '"' && !c.is_whitespace()).collect::<String>();
    plain(a) == plain(b)
}

/// Find the zone and the record a DKIM value goes to. A record that Oxploy did
/// not make is a conflict unless `overwrite` is set or it already holds `value`.
pub(crate) async fn plan_dkim_txt_record(
    state: &AppState,
    provider_id: &str,
    domain: &str,
    selector: &str,
    value: Option<&str>,
    overwrite: bool,
) -> Result<DkimRecordPlan, ApiError> {
    let provider = dns_provider::Entity::find_by_id(provider_id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("dns provider {provider_id} not found")))?;
    let token = require_cloudflare_api(&provider, state.encryption_key.as_deref())?;
    let api = Cloudflare::new(state.dns_api_base(), token)?;
    let zones = api.zones().await?;
    let name = oxploy_domain::app_services::dkim_record_name(selector, domain);
    let zone_id = zones
        .iter()
        .filter(|z| oxploy_domain::managed_dns::zone_covers(&z.name, &name))
        .max_by_key(|z| z.name.len())
        .map(|z| z.id.clone())
        .ok_or_else(|| {
            ApiError::BadRequest(format!(
                "no DNS zone covering {name} was found for provider {provider_id}"
            ))
        })?;

    let (status, body) = api
        .call(
            reqwest::Method::GET,
            &format!("/zones/{zone_id}/dns_records"),
            &[("name", name.as_str())],
            None,
        )
        .await?;
    let result = Cloudflare::result(status, &body, "list dns records")?;
    let records = result.as_array().map_or(&[][..], Vec::as_slice);
    let text = |record: &serde_json::Value, key: &str| {
        record.get(key).and_then(serde_json::Value::as_str).unwrap_or_default().to_owned()
    };
    if let Some(alias) = records.iter().find(|r| text(r, "type") == "CNAME") {
        return Err(ApiError::Conflict(format!(
            "{name} is a CNAME record (id {}) to {}; remove it before publishing a DKIM key there",
            text(alias, "id"),
            text(alias, "content"),
        )));
    }
    let txt: Vec<_> = records.iter().filter(|r| text(r, "type") == "TXT").collect();
    let matching = txt.iter().find(|r| value.is_some_and(|v| same_txt(&text(r, "content"), v)));
    let ours = txt.iter().find(|r| text(r, "comment") == DKIM_COMMENT);
    let target = match matching.or(ours) {
        Some(record) => Some(*record),
        None => match txt.first() {
            Some(foreign) if !overwrite => {
                return Err(ApiError::Conflict(format!(
                    "the TXT record {name} (id {}) was not made by Oxploy; confirm with                      overwrite to replace it",
                    text(foreign, "id")
                )));
            }
            first => first.copied(),
        },
    };
    Ok(DkimRecordPlan {
        record_id: target.map(|r| text(r, "id")),
        content: matching.map(|r| text(r, "content")),
        api,
        zone_id,
        name,
    })
}

impl DkimRecordPlan {
    /// Publish `value` as planned.
    pub(crate) async fn apply(self, value: &str) -> Result<serde_json::Value, ApiError> {
        let Self { api, zone_id, name, record_id, content } = self;
        let (action, record_id) = match record_id {
            Some(id) if content.is_some_and(|c| same_txt(&c, value)) => ("unchanged", id),
            Some(id) => {
                let patch = serde_json::json!({
                    "type": "TXT",
                    "name": name,
                    "content": value,
                    "ttl": 1,
                    "comment": DKIM_COMMENT
                });
                let (status, body) = api
                    .call(
                        reqwest::Method::PATCH,
                        &format!("/zones/{zone_id}/dns_records/{id}"),
                        &[],
                        Some(&patch),
                    )
                    .await?;
                Cloudflare::result(status, &body, "update dkim record")?;
                ("updated", id)
            }
            None => ("created", api.create(&zone_id, "TXT", &name, value, DKIM_COMMENT).await?.id),
        };
        Ok(serde_json::json!({
            "action": action,
            "provider_record_id": record_id,
            "zone_id": zone_id,
            "name": name,
        }))
    }
}
