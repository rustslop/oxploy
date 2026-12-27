#![allow(missing_docs)]
//! Application services (P24): email, KV, blob, feature flags and SDK.
//!
//! Per-project settings carry one service token (the SDK credential).
//! Management routes are session/token authenticated and scoped to a
//! project the caller can access. SDK routes authenticate with the
//! per-project service token. Tracking routes (open/click) are public but
//! bound to a random per-message token; they only record when tracking was
//! enabled on the message (privacy default: off).

use std::collections::BTreeMap;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use lettre::message::{Mailbox, Message, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use oxploy_domain::app_services as svc;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{
    app_blob_object, app_email_event, app_email_message, app_feature_flag, app_kv_entry,
    app_service_settings, project,
};
use rsa::RsaPrivateKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::sha2::Sha256;
use rsa::signature::{SignatureEncoding, Signer};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, IntoActiveModel, ModelTrait, QueryFilter,
    QueryOrder, QuerySelect, Set, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};
use tracing::instrument;
use ulid::Ulid;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

fn new_id() -> String {
    Ulid::new().to_string()
}
fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}
fn ts(v: OffsetDateTime) -> String {
    v.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}
fn ts_opt(v: Option<OffsetDateTime>) -> Value {
    v.map_or(Value::Null, |v| Value::String(ts(v)))
}

fn refused(field: &str, reason: String) -> ApiError {
    crate::routers::field_validation_error(field, reason)
}

async fn project_for(
    auth: &AuthUser,
    state: &AppState,
    project_id: &str,
    action: Action,
) -> Result<project::Model, ApiError> {
    auth.require_permission(action, ResourceType::Project)?;
    let row = project::Entity::find_by_id(project_id.to_owned())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("project not found".to_owned()))?;
    auth.require_org_match(&row.organization_id, "project")?;
    if !auth.can_access_project(project_id) {
        return Err(ApiError::NotFound("project not found".to_owned()));
    }
    Ok(row)
}

async fn settings_for_project(
    state: &AppState,
    project_id: &str,
) -> Result<Option<app_service_settings::Model>, ApiError> {
    Ok(app_service_settings::Entity::find()
        .filter(app_service_settings::Column::ProjectId.eq(project_id.to_owned()))
        .one(&state.db)
        .await?)
}

async fn get_or_create_settings(
    state: &AppState,
    proj: &project::Model,
) -> Result<(app_service_settings::Model, Option<String>), ApiError> {
    if let Some(row) = settings_for_project(state, &proj.project_id).await? {
        return Ok((row, None));
    }
    let token = svc::new_service_token();
    let at = now();
    let row = app_service_settings::ActiveModel {
        id: Set(new_id()),
        project_id: Set(proj.project_id.clone()),
        organization_id: Set(proj.organization_id.clone()),
        enabled: Set(false),
        service_token_hash: Set(svc::sha256_hex(&token)),
        kv_enabled: Set(false),
        kv_database_id: Set(None),
        kv_quota_bytes: Set(svc::DEFAULT_KV_QUOTA_BYTES),
        kv_used_bytes: Set(0),
        blob_enabled: Set(false),
        blob_endpoint: Set(String::new()),
        blob_bucket: Set(String::new()),
        blob_region: Set(String::new()),
        blob_access_key_id: Set(String::new()),
        blob_secret_key_encrypted: Set(String::new()),
        blob_prefix: Set(String::new()),
        blob_quota_bytes: Set(svc::DEFAULT_BLOB_QUOTA_BYTES),
        blob_used_bytes: Set(0),
        email_enabled: Set(false),
        email_provider: Set("smtp".to_owned()),
        smtp_host: Set(String::new()),
        smtp_port: Set(587),
        smtp_username: Set(String::new()),
        smtp_password_encrypted: Set(String::new()),
        smtp_use_tls: Set(true),
        ses_region: Set(String::new()),
        ses_access_key_id: Set(String::new()),
        ses_secret_key_encrypted: Set(String::new()),
        from_email: Set(String::new()),
        from_name: Set(String::new()),
        email_domain: Set(String::new()),
        dkim_selector: Set(String::new()),
        dkim_private_key_encrypted: Set(String::new()),
        dkim_public_key_b64: Set(String::new()),
        email_dns_provider_id: Set(None),
        tracking_enabled: Set(false),
        ses_sns_topic_arn: Set(String::new()),
        created_at: Set(at),
        updated_at: Set(at),
    }
    .insert(&state.db)
    .await?;
    Ok((row, Some(token)))
}

/// The application-service settings of a project, as the API returns them.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AppServiceSettingsResponse {
    pub id: String,
    pub project_id: String,
    pub organization_id: String,
    pub enabled: bool,
    /// The plaintext service token, only on the request that made or rotated it.
    pub service_token: Option<String>,
    pub kv_enabled: bool,
    pub kv_database_id: Option<String>,
    pub kv_quota_bytes: i64,
    pub kv_used_bytes: i64,
    pub blob_enabled: bool,
    pub blob_endpoint: String,
    pub blob_bucket: String,
    pub blob_region: String,
    pub blob_access_key_id: String,
    pub blob_secret_configured: bool,
    pub blob_prefix: String,
    pub blob_quota_bytes: i64,
    pub blob_used_bytes: i64,
    pub email_enabled: bool,
    pub email_provider: String,
    pub smtp_host: String,
    pub smtp_port: i32,
    pub smtp_username: String,
    pub smtp_password_configured: bool,
    pub smtp_use_tls: bool,
    pub ses_region: String,
    pub ses_access_key_id: String,
    pub ses_secret_configured: bool,
    pub from_email: String,
    pub from_name: String,
    pub email_domain: String,
    pub dkim_selector: String,
    pub dkim_public_key_b64: String,
    pub dkim_private_key_configured: bool,
    pub email_dns_provider_id: Option<String>,
    pub tracking_enabled: bool,
    /// The SNS topic SES reports bounces and complaints to.
    pub ses_sns_topic_arn: String,
    /// The DNS record made for DKIM, when this request made one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dkim_dns_record: Option<Value>,
    pub created_at: String,
    pub updated_at: String,
}

fn settings_view(
    row: &app_service_settings::Model,
    fresh_token: Option<&str>,
) -> AppServiceSettingsResponse {
    AppServiceSettingsResponse {
        id: row.id.clone(),
        project_id: row.project_id.clone(),
        organization_id: row.organization_id.clone(),
        enabled: row.enabled,
        service_token: fresh_token.map(str::to_owned),
        kv_enabled: row.kv_enabled,
        kv_database_id: row.kv_database_id.clone(),
        kv_quota_bytes: row.kv_quota_bytes,
        kv_used_bytes: row.kv_used_bytes,
        blob_enabled: row.blob_enabled,
        blob_endpoint: row.blob_endpoint.clone(),
        blob_bucket: row.blob_bucket.clone(),
        blob_region: row.blob_region.clone(),
        blob_access_key_id: row.blob_access_key_id.clone(),
        blob_secret_configured: !row.blob_secret_key_encrypted.is_empty(),
        blob_prefix: row.blob_prefix.clone(),
        blob_quota_bytes: row.blob_quota_bytes,
        blob_used_bytes: row.blob_used_bytes,
        email_enabled: row.email_enabled,
        email_provider: row.email_provider.clone(),
        smtp_host: row.smtp_host.clone(),
        smtp_port: row.smtp_port,
        smtp_username: row.smtp_username.clone(),
        smtp_password_configured: !row.smtp_password_encrypted.is_empty(),
        smtp_use_tls: row.smtp_use_tls,
        ses_region: row.ses_region.clone(),
        ses_access_key_id: row.ses_access_key_id.clone(),
        ses_secret_configured: !row.ses_secret_key_encrypted.is_empty(),
        from_email: row.from_email.clone(),
        from_name: row.from_name.clone(),
        email_domain: row.email_domain.clone(),
        dkim_selector: row.dkim_selector.clone(),
        dkim_public_key_b64: row.dkim_public_key_b64.clone(),
        dkim_private_key_configured: !row.dkim_private_key_encrypted.is_empty(),
        email_dns_provider_id: row.email_dns_provider_id.clone(),
        tracking_enabled: row.tracking_enabled,
        ses_sns_topic_arn: row.ses_sns_topic_arn.clone(),
        dkim_dns_record: None,
        created_at: ts(row.created_at),
        updated_at: ts(row.updated_at),
    }
}

/// One email message of the management list.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EmailMessageResponse {
    pub id: String,
    pub project_id: String,
    pub to: String,
    pub from: String,
    pub subject: String,
    pub status: String,
    pub provider_message_id: Option<String>,
    pub tracking_enabled: bool,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Answer of `GET /projects/{id}/services/email/messages`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EmailMessagesResponse {
    pub items: Vec<EmailMessageResponse>,
}

/// One event of an email message.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EmailEventResponse {
    pub id: String,
    pub message_id: String,
    pub kind: String,
    pub meta: Value,
    pub created_at: String,
}

/// Answer of the message events list.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EmailEventsResponse {
    pub items: Vec<EmailEventResponse>,
}

fn message_view(row: &app_email_message::Model) -> EmailMessageResponse {
    EmailMessageResponse {
        id: row.id.clone(),
        project_id: row.project_id.clone(),
        to: row.to_email.clone(),
        from: row.from_email.clone(),
        subject: row.subject.clone(),
        status: row.status.clone(),
        provider_message_id: row.provider_message_id.clone(),
        tracking_enabled: row.tracking_enabled,
        error: row.error.clone(),
        created_at: ts(row.created_at),
        updated_at: ts(row.updated_at),
    }
}

fn event_view(row: &app_email_event::Model) -> EmailEventResponse {
    EmailEventResponse {
        id: row.id.clone(),
        message_id: row.message_id.clone(),
        kind: row.kind.clone(),
        meta: row.meta.clone(),
        created_at: ts(row.created_at),
    }
}

async fn require_settings(
    state: &AppState,
    proj: &project::Model,
) -> Result<app_service_settings::Model, ApiError> {
    Ok(get_or_create_settings(state, proj).await?.0)
}

/// Authenticate an SDK request by the project's service token.
async fn authenticate_service(
    state: &AppState,
    project_id: &str,
    headers: &HeaderMap,
) -> Result<app_service_settings::Model, ApiError> {
    let row = app_service_settings::Entity::find()
        .filter(app_service_settings::Column::ProjectId.eq(project_id.to_owned()))
        .one(&state.db)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    let mut candidates: Vec<String> = Vec::new();
    if let Some(auth) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
        && let Some(k) = auth.strip_prefix("Bearer ").or_else(|| auth.strip_prefix("bearer "))
    {
        candidates.push(k.trim().to_owned());
    }
    for name in ["x-oxploy-service-key", "x-service-key", "x-api-key"] {
        if let Some(v) = headers.get(name).and_then(|v| v.to_str().ok()) {
            candidates.push(v.trim().to_owned());
        }
    }
    let ok = candidates.iter().any(|c| svc::sha256_hex(c) == row.service_token_hash);
    if ok { Ok(row) } else { Err(ApiError::Unauthorized) }
}

fn encrypt_secret(state: &AppState, plaintext: &str) -> Result<String, ApiError> {
    let key = state.encryption_key.as_deref().ok_or_else(|| {
        ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not set, so app service secrets cannot be stored encrypted".into(),
        )
    })?;
    oxploy_auth::encrypt(key, plaintext)
        .map_err(|e| ApiError::Internal(format!("encryption failed: {e}")))
}

fn decrypt_secret(state: &AppState, ciphertext: &str) -> Result<String, ApiError> {
    let key = state.encryption_key.as_deref().ok_or_else(|| {
        ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not set, so app service secrets cannot be decrypted".into(),
        )
    })?;
    oxploy_auth::decrypt(key, ciphertext)
        .map_err(|e| ApiError::Internal(format!("decryption failed: {e}")))
}
fn ensure_enabled(
    row: &app_service_settings::Model,
    feature: &str,
    flag: bool,
) -> Result<(), ApiError> {
    if !row.enabled || !flag {
        return Err(ApiError::Forbidden(format!("{feature} is not enabled for this project")));
    }
    Ok(())
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct UpdateSettingsBody {
    pub enabled: Option<bool>,
    pub kv_enabled: Option<bool>,
    pub kv_database_id: Option<Option<String>>,
    pub kv_quota_bytes: Option<i64>,
    pub blob_enabled: Option<bool>,
    pub blob_endpoint: Option<String>,
    pub blob_bucket: Option<String>,
    pub blob_region: Option<String>,
    pub blob_access_key_id: Option<String>,
    pub blob_secret_key: Option<String>,
    pub blob_prefix: Option<String>,
    pub blob_quota_bytes: Option<i64>,
    pub email_enabled: Option<bool>,
    pub email_provider: Option<String>,
    pub smtp_host: Option<String>,
    pub smtp_port: Option<i32>,
    pub smtp_username: Option<String>,
    pub smtp_password: Option<String>,
    pub smtp_use_tls: Option<bool>,
    pub ses_region: Option<String>,
    pub ses_access_key_id: Option<String>,
    pub ses_secret_key: Option<String>,
    pub from_email: Option<String>,
    pub from_name: Option<String>,
    pub email_domain: Option<String>,
    pub dkim_selector: Option<String>,
    pub email_dns_provider_id: Option<Option<String>>,
    pub tracking_enabled: Option<bool>,
    /// Empty clears it.
    pub ses_sns_topic_arn: Option<String>,
    /// Replace a DKIM record that Oxploy did not make.
    pub dkim_overwrite: Option<bool>,
    pub rotate_token: Option<bool>,
}

/// GET /projects/{id}/services
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/services", operation_id = "app_services_get_settings", tag = "app-services", params(("id" = String, Path)), responses((status = 200, body = AppServiceSettingsResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn get_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<AppServiceSettingsResponse>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Read).await?;
    let (row, fresh) = get_or_create_settings(&state, &proj).await?;
    Ok(Json(settings_view(&row, fresh.as_deref())))
}

/// PUT /projects/{id}/services
#[instrument(skip_all)]
#[utoipa::path(put, path = "/projects/{id}/services", operation_id = "app_services_update_settings", tag = "app-services", params(("id" = String, Path)), request_body = UpdateSettingsBody, responses((status = 200, body = AppServiceSettingsResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn update_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSettingsBody>,
) -> Result<Json<AppServiceSettingsResponse>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Update).await?;
    let (row, _) = get_or_create_settings(&state, &proj).await?;
    let mut active = row.clone().into_active_model();
    if let Some(v) = body.enabled {
        active.enabled = Set(v);
    }
    if let Some(v) = body.kv_enabled {
        active.kv_enabled = Set(v);
    }
    if let Some(v) = body.kv_database_id {
        active.kv_database_id = Set(v.filter(|s| !s.is_empty()));
    }
    if let Some(v) = body.kv_quota_bytes {
        if v <= 0 {
            return Err(refused("kv_quota_bytes", "must be positive".into()));
        }
        active.kv_quota_bytes = Set(v);
    }
    if let Some(v) = body.blob_enabled {
        active.blob_enabled = Set(v);
    }
    if let Some(v) = body.blob_endpoint {
        active.blob_endpoint = Set(v.trim().to_owned());
    }
    if let Some(v) = body.blob_bucket {
        active.blob_bucket = Set(v.trim().to_owned());
    }
    if let Some(v) = body.blob_region {
        active.blob_region = Set(v.trim().to_owned());
    }
    if let Some(v) = body.blob_access_key_id {
        active.blob_access_key_id = Set(v.trim().to_owned());
    }
    if let Some(v) = body.blob_secret_key
        && !v.is_empty()
    {
        active.blob_secret_key_encrypted = Set(encrypt_secret(&state, &v)?);
    }
    if let Some(v) = body.blob_prefix {
        active.blob_prefix = Set(v.trim().trim_matches('/').to_owned());
    }
    if let Some(v) = body.blob_quota_bytes {
        if v <= 0 {
            return Err(refused("blob_quota_bytes", "must be positive".into()));
        }
        active.blob_quota_bytes = Set(v);
    }
    if let Some(v) = body.email_enabled {
        active.email_enabled = Set(v);
    }
    if let Some(v) = body.email_provider {
        let p = svc::EmailProvider::parse(v.trim())
            .ok_or_else(|| refused("email_provider", "must be smtp or ses".into()))?;
        active.email_provider = Set(p.as_str().to_owned());
    }
    if let Some(v) = body.smtp_host {
        active.smtp_host = Set(v.trim().to_owned());
    }
    if let Some(v) = body.smtp_port {
        if !(1..=65535).contains(&v) {
            return Err(refused("smtp_port", "must be 1-65535".into()));
        }
        active.smtp_port = Set(v);
    }
    if let Some(v) = body.smtp_username {
        active.smtp_username = Set(v.trim().to_owned());
    }
    if let Some(v) = body.smtp_password
        && !v.is_empty()
    {
        active.smtp_password_encrypted = Set(encrypt_secret(&state, &v)?);
    }
    if let Some(v) = body.smtp_use_tls {
        active.smtp_use_tls = Set(v);
    }
    if let Some(v) = body.ses_region {
        active.ses_region = Set(v.trim().to_owned());
    }
    if let Some(v) = body.ses_access_key_id {
        active.ses_access_key_id = Set(v.trim().to_owned());
    }
    if let Some(v) = body.ses_secret_key
        && !v.is_empty()
    {
        active.ses_secret_key_encrypted = Set(encrypt_secret(&state, &v)?);
    }
    if let Some(v) = body.from_email {
        let t = v.trim().to_owned();
        if !t.is_empty() && !svc::looks_like_email(&t) {
            return Err(refused("from_email", "invalid email".into()));
        }
        active.from_email = Set(t);
    }
    if let Some(v) = body.from_name {
        active.from_name = Set(v.trim().to_owned());
    }
    if let Some(v) = body.email_domain {
        active.email_domain = Set(v.trim().trim_end_matches('.').to_owned());
    }
    if let Some(v) = body.dkim_selector {
        let t = v.trim().to_owned();
        if !t.is_empty() && !svc::valid_dkim_selector(&t) {
            return Err(refused("dkim_selector", "invalid selector".into()));
        }
        active.dkim_selector = Set(t);
    }
    let provider_link_touched = body.email_dns_provider_id.is_some();
    if let Some(v) = body.email_dns_provider_id {
        active.email_dns_provider_id = Set(v.filter(|s| !s.trim().is_empty()));
    }
    if let Some(v) = body.tracking_enabled {
        active.tracking_enabled = Set(v);
    }
    if let Some(v) = body.ses_sns_topic_arn {
        let topic = v.trim().to_owned();
        if !topic.is_empty() && !is_sns_topic_arn(&topic) {
            return Err(refused("ses_sns_topic_arn", "not the ARN of an SNS topic".into()));
        }
        active.ses_sns_topic_arn = Set(topic);
    }

    let fresh_token = if body.rotate_token == Some(true) {
        let token = svc::new_service_token();
        active.service_token_hash = Set(svc::sha256_hex(&token));
        Some(token)
    } else {
        None
    };
    active.updated_at = Set(now());

    let domain = active.email_domain.as_ref().clone();
    let selector = active.dkim_selector.as_ref().clone();
    let public_key = active.dkim_public_key_b64.as_ref().clone();
    let dns_value = svc::dkim_txt_value(&public_key);
    let plan = match active.email_dns_provider_id.as_ref() {
        Some(provider_id)
            if provider_link_touched
                && !domain.is_empty()
                && !selector.is_empty()
                && !public_key.is_empty() =>
        {
            Some(
                crate::routers::managed_dns::plan_dkim_txt_record(
                    &state,
                    provider_id,
                    &domain,
                    &selector,
                    Some(&dns_value),
                    body.dkim_overwrite == Some(true),
                )
                .await?,
            )
        }
        _ => None,
    };
    let row = active.update(&state.db).await?;
    let dns_record = match plan {
        Some(plan) => Some(plan.apply(&dns_value).await?),
        None => None,
    };

    let mut view = settings_view(&row, fresh_token.as_deref());
    if let Some(rec) = dns_record {
        view.dkim_dns_record = Some(rec);
    }
    Ok(Json(view))
}

/// Answer of `POST /projects/{id}/services/email/dkim/generate`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DkimGenerateResponse {
    pub selector: String,
    pub dns_name: String,
    pub dns_value: String,
    pub dkim_public_key_b64: String,
    pub dns_record: Option<Value>,
    pub settings: AppServiceSettingsResponse,
}

#[derive(Debug, Deserialize)]
pub struct DkimQuery {
    #[serde(default)]
    pub overwrite: bool,
}

/// POST /projects/{id}/services/email/dkim/generate
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/services/email/dkim/generate", operation_id = "app_services_generate_dkim", tag = "app-services", params(("id" = String, Path), ("overwrite" = Option<bool>, Query, description = "Replace a record that Oxploy did not make")), responses((status = 200, body = DkimGenerateResponse), (status = 409)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn generate_dkim(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DkimQuery>,
) -> Result<Json<DkimGenerateResponse>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Update).await?;
    let row = require_settings(&state, &proj).await?;
    let mut rng = rsa::rand_core::OsRng;
    let private_key = RsaPrivateKey::new(&mut rng, 2048)
        .map_err(|e| ApiError::Internal(format!("dkim key generation failed: {e}")))?;
    use rsa::pkcs8::EncodePrivateKey;
    use rsa::pkcs8::EncodePublicKey;
    let private_pem = private_key
        .to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)
        .map_err(|e| ApiError::Internal(format!("dkim key encode failed: {e}")))?
        .to_string();
    let public_der = private_key
        .to_public_key()
        .to_public_key_der()
        .map_err(|e| ApiError::Internal(format!("dkim public key encode failed: {e}")))?;
    let public_b64 = base64::engine::general_purpose::STANDARD.encode(public_der.as_bytes());
    let selector =
        if row.dkim_selector.is_empty() { "oxploy".to_owned() } else { row.dkim_selector.clone() };
    let domain = row.email_domain.clone();
    let dns_provider_id = row.email_dns_provider_id.clone();
    let dns_name =
        if domain.is_empty() { String::new() } else { svc::dkim_record_name(&selector, &domain) };
    let dns_value = svc::dkim_txt_value(&public_b64);
    let plan = match dns_provider_id.as_deref() {
        Some(provider_id) if !domain.is_empty() => Some(
            crate::routers::managed_dns::plan_dkim_txt_record(
                &state,
                provider_id,
                &domain,
                &selector,
                None,
                query.overwrite,
            )
            .await?,
        ),
        _ => None,
    };
    let mut active = row.into_active_model();
    active.dkim_private_key_encrypted = Set(encrypt_secret(&state, &private_pem)?);
    active.dkim_public_key_b64 = Set(public_b64.clone());
    if active.dkim_selector.as_ref().is_empty() {
        active.dkim_selector = Set(selector.clone());
    }
    active.updated_at = Set(now());
    let row = active.update(&state.db).await?;

    let dns_record = match plan {
        Some(plan) => Some(plan.apply(&dns_value).await?),
        None => None,
    };

    Ok(Json(DkimGenerateResponse {
        selector,
        dns_name,
        dns_value,
        dkim_public_key_b64: public_b64,
        dns_record,
        settings: settings_view(&row, None),
    }))
}

// why: SES replaces Message-ID and Date, so a signature over them fails at the receiver.
const DKIM_SIGNED_HEADERS: [&str; 5] = ["from", "to", "subject", "mime-version", "content-type"];

fn sign_dkim(
    private_key_pem: &str,
    selector: &str,
    domain: &str,
    message: &[u8],
) -> Result<String, ApiError> {
    let key = RsaPrivateKey::from_pkcs8_pem(private_key_pem)
        .map_err(|e| ApiError::Internal(format!("dkim key parse failed: {e}")))?;
    let message = std::str::from_utf8(message)
        .map_err(|e| ApiError::Internal(format!("the built message is not UTF-8: {e}")))?;
    let (head, body) = message
        .split_once("\r\n\r\n")
        .ok_or_else(|| ApiError::Internal("the built message has no body".to_owned()))?;
    let unfolded = head.replace("\r\n ", " ").replace("\r\n\t", " ");
    let headers: Vec<(&str, &str)> =
        unfolded.split("\r\n").filter_map(|line| line.split_once(':')).collect();
    let mut signed_names = Vec::new();
    let mut canon = String::new();
    for name in DKIM_SIGNED_HEADERS {
        if let Some((_, value)) = headers.iter().find(|(found, _)| found.eq_ignore_ascii_case(name))
        {
            canon.push_str(&svc::dkim_canonicalize_header(name, value));
            canon.push_str("\r\n");
            signed_names.push(name);
        }
    }
    let unsigned = svc::dkim_signature_header_value_unsigned(
        selector,
        domain,
        &signed_names.join(":"),
        &svc::dkim_body_hash_base64(body),
    );
    canon.push_str(&svc::dkim_canonicalize_header("dkim-signature", &unsigned));
    let signer = rsa::pkcs1v15::SigningKey::<Sha256>::new(key);
    let signature = signer.sign(canon.as_bytes());
    let encoded = base64::engine::general_purpose::STANDARD.encode(signature.to_bytes());
    Ok(format!("{unsigned}{encoded}"))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct SendEmailBody {
    pub to: String,
    pub subject: String,
    #[serde(default)]
    pub html: String,
    #[serde(default)]
    pub text: String,
    pub from: Option<String>,
    pub from_name: Option<String>,
}

/// POST /projects/{id}/services/email/messages (management send)
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/services/email/messages", operation_id = "app_services_send_email", tag = "app-services", params(("id" = String, Path)), request_body = SendEmailBody, responses((status = 200, body = EmailMessageResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn send_email_management(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SendEmailBody>,
) -> Result<Json<EmailMessageResponse>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Update).await?;
    let row = require_settings(&state, &proj).await?;
    ensure_enabled(&row, "email", row.email_enabled)?;
    send_email_inner(&state, &row, body, true).await
}

/// POST /app-services/v1/{project_id}/email/send (SDK)
#[instrument(skip_all)]
#[utoipa::path(post, path = "/app-services/v1/{project_id}/email/send", operation_id = "app_services_sdk_send_email", tag = "app-services", params(("project_id" = String, Path)), request_body = SendEmailBody, responses((status = 200, body = EmailMessageResponse)))]
pub async fn sdk_send_email(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<SendEmailBody>,
) -> Result<Json<EmailMessageResponse>, ApiError> {
    let row = authenticate_service(&state, &project_id, &headers).await?;
    ensure_enabled(&row, "email", row.email_enabled)?;
    send_email_inner(&state, &row, body, false).await
}

const TRACK: &str = "/api/v1/app-services/v1/track";

fn is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(name)) => name == "localhost" || name.ends_with(".localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback() || ip.is_unspecified(),
        None => true,
    }
}

async fn public_url(state: &AppState) -> Result<Option<String>, ApiError> {
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let host = settings
        .as_ref()
        .and_then(|s| s.host.as_deref())
        .map(oxploy_domain::managed_dns::normalize_host)
        .filter(|host| !host.is_empty());
    let serving = oxploy_jobs::proxy_routes::panel_serving_of(settings.as_ref());
    let scheme = if serving.certificate().is_some() { "https" } else { "http" };
    let public = |base: &str| url::Url::parse(base).is_ok_and(|url| !is_loopback(&url));
    Ok(host.map(|host| format!("{scheme}://{host}")).filter(|base| public(base)).or_else(|| {
        Some(state.config.admin_url().trim_end_matches('/').to_owned()).filter(|base| public(base))
    }))
}

async fn tracked_html(
    state: &AppState,
    body: &SendEmailBody,
    token: &str,
) -> Result<String, ApiError> {
    let public = public_url(state).await?;
    let linked = match &public {
        Some(public) => oxploy_domain::email_links::rewrite_links(&body.html, |target| {
            holds_link(&body.html, &body.text, target).then(|| {
                let query: String =
                    url::form_urlencoded::byte_serialize(target.as_bytes()).collect();
                format!("{public}{TRACK}/click/{token}?url={query}")
            })
        }),
        None => body.html.clone(),
    };
    let panel = public.unwrap_or_else(|| state.config.admin_url().trim_end_matches('/').to_owned());
    let base = format!("{panel}{TRACK}");
    Ok(format!(r#"{linked}<img src="{base}/open/{token}" width="1" height="1" alt="" />"#))
}

fn is_sns_topic_arn(value: &str) -> bool {
    let parts: Vec<&str> = value.split(':').collect();
    matches!(parts.as_slice(), ["arn", partition, "sns", region, account, topic]
        if partition.starts_with("aws")
            && !region.is_empty()
            && account.len() == 12
            && account.bytes().all(|b| b.is_ascii_digit())
            && !topic.is_empty())
}

async fn send_email_inner(
    state: &AppState,
    row: &app_service_settings::Model,
    body: SendEmailBody,
    _management: bool,
) -> Result<Json<EmailMessageResponse>, ApiError> {
    let to = body.to.trim().to_owned();
    if !svc::looks_like_email(&to) {
        return Err(refused("to", "invalid email".into()));
    }
    if body.subject.trim().is_empty() {
        return Err(refused("subject", "subject is required".into()));
    }
    let from_email = body.from.clone().unwrap_or_else(|| row.from_email.clone());
    if !svc::looks_like_email(&from_email) {
        return Err(refused("from", "from email is not configured".into()));
    }
    let from_name = body.from_name.clone().unwrap_or_else(|| row.from_name.clone());
    let from_mb = Mailbox::new(
        (!from_name.is_empty()).then_some(from_name),
        from_email.parse().map_err(|e| refused("from", format!("invalid from: {e}")))?,
    );
    let to_mb: Mailbox = to.parse().map_err(|e| refused("to", format!("invalid to: {e}")))?;

    let at = now();
    let msg_id = new_id();
    let tracking_token = svc::new_service_token();
    let tracking_enabled = row.tracking_enabled;
    let suppressed =
        super::email_suppression::suppression_of(state, &row.organization_id, &to).await?;
    let (first_status, first_error) = match &suppressed {
        Some(entry) => (
            svc::EmailStatus::Suppressed,
            Some(format!(
                "not sent: {} is on the suppression list ({})",
                entry.email, entry.reason
            )),
        ),
        None => (svc::EmailStatus::Queued, None),
    };
    let mut message_row = app_email_message::ActiveModel {
        id: Set(msg_id.clone()),
        project_id: Set(row.project_id.clone()),
        to_email: Set(to.clone()),
        from_email: Set(from_email.clone()),
        subject: Set(body.subject.clone()),
        body_html: Set(body.html.clone()),
        body_text: Set(body.text.clone()),
        status: Set(first_status.as_str().to_owned()),
        provider_message_id: Set(None),
        tracking_enabled: Set(tracking_enabled),
        tracking_token: Set(tracking_token.clone()),
        error: Set(first_error),
        created_at: Set(at),
        updated_at: Set(at),
    }
    .insert(&state.db)
    .await?;
    if suppressed.is_some() {
        return Ok(Json(message_view(&message_row)));
    }

    let rfc822_msg_id = format!(
        "<{}.{}@{}>",
        msg_id,
        Ulid::new(),
        if row.email_domain.is_empty() { "localhost".to_owned() } else { row.email_domain.clone() }
    );

    let plain_body = if body.text.is_empty() { body.html.clone() } else { body.text.clone() };
    let html_body = if tracking_enabled && !body.html.is_empty() {
        tracked_html(state, &body, &tracking_token).await?
    } else {
        body.html.clone()
    };

    let mut builder =
        Message::builder().from(from_mb).to(to_mb).subject(body.subject.clone()).date_now();

    // add Message-ID header
    let built = if html_body.is_empty() {
        builder = builder
            .message_id(Some(rfc822_msg_id.trim_matches(|c| c == '<' || c == '>').to_owned()));
        builder
            .header(lettre::message::header::ContentType::TEXT_PLAIN)
            .body(plain_body.clone())
            .map_err(|e| ApiError::Internal(format!("build email failed: {e}")))?
    } else {
        builder = builder
            .message_id(Some(rfc822_msg_id.trim_matches(|c| c == '<' || c == '>').to_owned()));
        builder
            .multipart(
                MultiPart::alternative()
                    .singlepart(SinglePart::plain(plain_body.clone()))
                    .singlepart(SinglePart::html(html_body.clone())),
            )
            .map_err(|e| ApiError::Internal(format!("build email failed: {e}")))?
    };

    let mut final_bytes = built.formatted();
    if !row.dkim_private_key_encrypted.is_empty()
        && !row.dkim_selector.is_empty()
        && !row.email_domain.is_empty()
    {
        let pem = decrypt_secret(state, &row.dkim_private_key_encrypted)?;
        match sign_dkim(&pem, &row.dkim_selector, &row.email_domain, &final_bytes) {
            Ok(signature) => {
                let mut signed = format!("DKIM-Signature: {signature}\r\n").into_bytes();
                signed.extend_from_slice(&final_bytes);
                final_bytes = signed;
            }
            Err(e) => {
                tracing::warn!(error = ?e, "DKIM signing failed; sending unsigned");
            }
        }
    }

    // Send via configured provider.
    let send_result: Result<String, String> = match svc::EmailProvider::parse(&row.email_provider)
        .unwrap_or(svc::EmailProvider::Smtp)
    {
        svc::EmailProvider::Smtp => send_via_smtp(row, state, &from_email, &to, &final_bytes).await,
        svc::EmailProvider::Ses => send_via_ses(row, state, &from_email, &to, &final_bytes).await,
    };

    let (status, err, provider_id) = match send_result {
        Ok(pid) => (svc::EmailStatus::Sent, None, Some(pid)),
        Err(e) => (svc::EmailStatus::Failed, Some(e), None),
    };

    let mut active = message_row.clone().into_active_model();
    active.status = Set(status.as_str().to_owned());
    active.error = Set(err.clone());
    active.provider_message_id = Set(provider_id.clone());
    active.updated_at = Set(now());
    message_row = active.update(&state.db).await?;

    // record event
    let _ = app_email_event::ActiveModel {
        id: Set(new_id()),
        project_id: Set(row.project_id.clone()),
        message_id: Set(message_row.id.clone()),
        kind: Set(if status == svc::EmailStatus::Sent {
            svc::EmailEventKind::Sent.as_str()
        } else {
            svc::EmailEventKind::Failed.as_str()
        }
        .to_owned()),
        meta: Set(json!({"provider_message_id": provider_id, "error": err})),
        created_at: Set(now()),
    }
    .insert(&state.db)
    .await;

    Ok(Json(message_view(&message_row)))
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    use hmac::{Hmac, Mac};
    type HmacSha256 = Hmac<sha2::Sha256>;
    let Ok(mut mac) = HmacSha256::new_from_slice(key) else {
        return Vec::new();
    };
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn sha256_hex_bytes(data: &[u8]) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(data))
}

fn ses_signing_key(secret: &str, date_stamp: &str, region: &str, service: &str) -> Vec<u8> {
    let k_date = hmac_sha256(format!("AWS4{secret}").as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    hmac_sha256(&k_service, b"aws4_request")
}

fn url_host_and_path(base: &str, path: &str) -> Result<(String, String, String), String> {
    // returns (host_header, canonical_uri, full_url)
    let base = base.trim_end_matches('/');
    let full = format!("{base}{path}");
    let without_scheme = full
        .strip_prefix("https://")
        .or_else(|| full.strip_prefix("http://"))
        .ok_or_else(|| "SES endpoint must be http(s)".to_owned())?;
    let (host, rest) = without_scheme.split_once('/').map_or_else(
        || (without_scheme.to_owned(), "/".to_owned()),
        |(h, r)| (h.to_owned(), format!("/{r}")),
    );
    Ok((host, rest, full))
}

async fn send_via_ses(
    row: &app_service_settings::Model,
    state: &AppState,
    from: &str,
    to: &str,
    raw: &[u8],
) -> Result<String, String> {
    if row.ses_access_key_id.trim().is_empty() {
        return Err("SES access key id is not configured".to_owned());
    }
    if row.ses_secret_key_encrypted.is_empty() {
        return Err("SES secret access key is not configured".to_owned());
    }
    let region = if row.ses_region.trim().is_empty() {
        "us-east-1".to_owned()
    } else {
        row.ses_region.trim().to_owned()
    };
    let secret = decrypt_secret(state, &row.ses_secret_key_encrypted)
        .map_err(|e| format!("ses secret decrypt failed: {e:?}"))?;
    let base =
        state.ses_api_base().unwrap_or_else(|| format!("https://email.{region}.amazonaws.com"));
    let (host, canonical_uri, endpoint) = url_host_and_path(&base, "/v2/email/outbound-emails")?;

    let payload = serde_json::json!({
        "FromEmailAddress": from,
        "Destination": {"ToAddresses": [to]},
        "Content": {"Raw": {"Data": base64::engine::general_purpose::STANDARD.encode(raw)}}
    });
    let body_bytes =
        serde_json::to_vec(&payload).map_err(|e| format!("ses payload encode: {e}"))?;
    let payload_hash = sha256_hex_bytes(&body_bytes);

    let now = OffsetDateTime::now_utc();
    let amz_date = format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );
    let date_stamp = format!("{:04}{:02}{:02}", now.year(), u8::from(now.month()), now.day());

    let canonical_headers = format!(
        "content-type:application/json
host:{host}
x-amz-date:{amz_date}
"
    );
    let signed_headers = "content-type;host;x-amz-date";
    let canonical_request = format!(
        "POST
{canonical_uri}

{canonical_headers}
{signed_headers}
{payload_hash}"
    );
    let credential_scope = format!("{date_stamp}/{region}/ses/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256
{amz_date}
{credential_scope}
{}",
        sha256_hex_bytes(canonical_request.as_bytes())
    );
    let signing_key = ses_signing_key(&secret, &date_stamp, &region, "ses");
    let signature = hex::encode(hmac_sha256(&signing_key, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
        row.ses_access_key_id.trim()
    );

    let client = reqwest::Client::builder()
        .use_rustls_tls()
        .timeout(EMAIL_SEND_TIMEOUT)
        .build()
        .map_err(|e| format!("ses client: {e}"))?;
    let resp = client
        .post(&endpoint)
        .header("content-type", "application/json")
        .header("host", &host)
        .header("x-amz-date", &amz_date)
        .header("authorization", &authorization)
        .body(body_bytes)
        .send()
        .await
        .map_err(|e| format!("ses send failed: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(format!("ses send failed ({status}): {text}"));
    }
    // Try to extract MessageId
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text)
        && let Some(id) = v.get("MessageId").and_then(|v| v.as_str())
    {
        return Ok(id.to_owned());
    }
    Ok("ses-ok".to_owned())
}

const EMAIL_SEND_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

async fn send_via_smtp(
    row: &app_service_settings::Model,
    state: &AppState,
    from: &str,
    to: &str,
    raw: &[u8],
) -> Result<String, String> {
    if row.smtp_host.is_empty() {
        return Err("smtp_host is not configured".to_owned());
    }
    let mut builder = if row.smtp_use_tls {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&row.smtp_host)
            .map_err(|e| format!("smtp relay error: {e}"))?
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&row.smtp_host)
    };
    builder = builder.port(u16::try_from(row.smtp_port).unwrap_or(587));
    if !row.smtp_username.is_empty() {
        let password = if row.smtp_password_encrypted.is_empty() {
            String::new()
        } else {
            decrypt_secret(state, &row.smtp_password_encrypted)
                .map_err(|e| format!("smtp password decrypt failed: {e:?}"))?
        };
        builder = builder.credentials(Credentials::new(row.smtp_username.clone(), password));
    }
    let mailer = builder.build();
    let envelope = lettre::address::Envelope::new(
        Some(from.parse().map_err(|e| format!("invalid from: {e}"))?),
        vec![to.parse().map_err(|e| format!("invalid to: {e}"))?],
    )
    .map_err(|e| format!("envelope error: {e}"))?;
    let response = tokio::time::timeout(EMAIL_SEND_TIMEOUT, mailer.send_raw(&envelope, raw))
        .await
        .map_err(|_| format!("smtp send did not finish within {} s", EMAIL_SEND_TIMEOUT.as_secs()))?
        .map_err(|e| format!("smtp send failed: {e}"))?;
    let msg = response.message().next().unwrap_or("ok").to_owned();
    Ok(msg)
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub limit: Option<u64>,
}

/// GET /projects/{id}/services/email/messages
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/services/email/messages", operation_id = "app_services_list_messages", tag = "app-services", params(("id" = String, Path)), responses((status = 200, body = EmailMessagesResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_messages(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<ListQuery>,
) -> Result<Json<EmailMessagesResponse>, ApiError> {
    let _proj = project_for(&auth, &state, &id, Action::Read).await?;
    let limit = q.limit.unwrap_or(100).min(500);
    let rows = app_email_message::Entity::find()
        .filter(app_email_message::Column::ProjectId.eq(id))
        .order_by_desc(app_email_message::Column::CreatedAt)
        .limit(limit)
        .all(&state.db)
        .await?;
    Ok(Json(EmailMessagesResponse { items: rows.iter().map(message_view).collect() }))
}

/// GET /projects/{id}/services/email/messages/{msg_id}/events
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/services/email/messages/{msg_id}/events", operation_id = "app_services_list_message_events", tag = "app-services", params(("id" = String, Path), ("msg_id" = String, Path)), responses((status = 200, body = EmailEventsResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_message_events(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, msg_id)): Path<(String, String)>,
) -> Result<Json<EmailEventsResponse>, ApiError> {
    let _proj = project_for(&auth, &state, &id, Action::Read).await?;
    let rows = app_email_event::Entity::find()
        .filter(app_email_event::Column::ProjectId.eq(id))
        .filter(app_email_event::Column::MessageId.eq(msg_id))
        .order_by_asc(app_email_event::Column::CreatedAt)
        .all(&state.db)
        .await?;
    Ok(Json(EmailEventsResponse { items: rows.iter().map(event_view).collect() }))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct RecordEventBody {
    pub kind: String,
    pub meta: Option<Value>,
}

/// POST /projects/{id}/services/email/messages/{msg_id}/events (record bounce/delivery)
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/services/email/messages/{msg_id}/events", operation_id = "app_services_record_email_event", tag = "app-services", params(("id" = String, Path), ("msg_id" = String, Path)), request_body = RecordEventBody, responses((status = 200, body = EmailEventResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn record_email_event(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, msg_id)): Path<(String, String)>,
    Json(body): Json<RecordEventBody>,
) -> Result<Json<EmailEventResponse>, ApiError> {
    let _proj = project_for(&auth, &state, &id, Action::Update).await?;
    let msg = app_email_message::Entity::find_by_id(msg_id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("message not found".to_owned()))?;
    if msg.project_id != id {
        return Err(ApiError::NotFound("message not found".to_owned()));
    }
    let kind = svc::EmailEventKind::parse(body.kind.trim())
        .ok_or_else(|| refused("kind", "unknown event kind".into()))?;
    let ev = app_email_event::ActiveModel {
        id: Set(new_id()),
        project_id: Set(id.clone()),
        message_id: Set(msg_id.clone()),
        kind: Set(kind.as_str().to_owned()),
        meta: Set(body.meta.unwrap_or_else(|| json!({}))),
        created_at: Set(now()),
    }
    .insert(&state.db)
    .await?;

    // bounce updates the message record (acceptance)
    if matches!(kind, svc::EmailEventKind::Bounced | svc::EmailEventKind::Complaint) {
        let mut active = msg.into_active_model();
        active.status = Set(svc::EmailStatus::Bounced.as_str().to_owned());
        active.updated_at = Set(now());
        active.update(&state.db).await?;
    } else if matches!(kind, svc::EmailEventKind::Delivered) {
        let mut active = msg.into_active_model();
        active.status = Set(svc::EmailStatus::Delivered.as_str().to_owned());
        active.updated_at = Set(now());
        active.update(&state.db).await?;
    }

    Ok(Json(event_view(&ev)))
}

/// GET /app-services/v1/track/open/{token} (public pixel)
#[instrument(skip_all)]
#[utoipa::path(get, path = "/app-services/v1/track/open/{token}", operation_id = "app_services_track_open", tag = "app-services", params(("token" = String, Path)), responses((status = 200, body = String)))]
pub async fn track_open(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Result<Response, ApiError> {
    record_tracking(&state, &token, svc::EmailEventKind::Opened, json!({})).await;
    // 1x1 transparent gif
    let pixel: &[u8] = &[
        71, 73, 70, 56, 57, 97, 1, 0, 1, 0, 128, 0, 0, 0, 0, 0, 255, 255, 255, 33, 249, 4, 1, 0, 0,
        0, 0, 44, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 68, 1, 0, 59,
    ];
    Ok((
        [(header::CONTENT_TYPE, "image/gif"), (header::CACHE_CONTROL, "no-store")],
        Bytes::from_static(pixel),
    )
        .into_response())
}

#[derive(Debug, Deserialize)]
pub struct ClickQuery {
    pub url: Option<String>,
}

/// GET /app-services/v1/track/click/{token}?url=...
///
/// Redirects only when the token names a message and the message holds the link.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/app-services/v1/track/click/{token}", operation_id = "app_services_track_click", tag = "app-services", params(("token" = String, Path), ("url" = Option<String>, Query)), responses((status = 302), (status = 404)))]
pub async fn track_click(
    State(state): State<AppState>,
    Path(token): Path<String>,
    Query(q): Query<ClickQuery>,
) -> Result<Response, ApiError> {
    let unknown = || ApiError::NotFound("unknown tracking link".to_owned());
    let target = q.url.ok_or_else(unknown)?;
    let message = app_email_message::Entity::find()
        .filter(app_email_message::Column::TrackingToken.eq(token.clone()))
        .one(&state.db)
        .await?
        .ok_or_else(unknown)?;
    let recorded = holds_link(&message.body_html, &message.body_text, &target);
    let location = location_of(&target).filter(|_| recorded).ok_or_else(unknown)?;
    record_tracking(&state, &token, svc::EmailEventKind::Clicked, json!({"url": target})).await;
    Ok((StatusCode::FOUND, [(header::LOCATION, location)]).into_response())
}

fn location_of(target: &str) -> Option<header::HeaderValue> {
    let encoded = if target.bytes().all(|byte| byte.is_ascii_graphic()) {
        target.to_owned()
    } else {
        url::Url::parse(target).ok()?.into()
    };
    header::HeaderValue::from_str(&encoded).ok()
}

fn holds_link(html: &str, text: &str, target: &str) -> bool {
    if !(target.starts_with("https://") || target.starts_with("http://")) {
        return false;
    }
    let html = html.replace("&amp;", "&").replace("&#38;", "&");
    links_of(&html).chain(links_of(text)).any(|link| {
        link == target || link.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']) == target
    })
}

fn links_of(body: &str) -> impl Iterator<Item = &str> {
    body.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>')).filter_map(
        |word| word.find("https://").or_else(|| word.find("http://")).map(|at| &word[at..]),
    )
}

async fn record_tracking(state: &AppState, token: &str, kind: svc::EmailEventKind, meta: Value) {
    let Ok(Some(msg)) = app_email_message::Entity::find()
        .filter(app_email_message::Column::TrackingToken.eq(token.to_owned()))
        .one(&state.db)
        .await
    else {
        return;
    };
    if !msg.tracking_enabled {
        return;
    }
    let _ = app_email_event::ActiveModel {
        id: Set(new_id()),
        project_id: Set(msg.project_id.clone()),
        message_id: Set(msg.id.clone()),
        kind: Set(kind.as_str().to_owned()),
        meta: Set(meta),
        created_at: Set(now()),
    }
    .insert(&state.db)
    .await;
}

// ---------- KV (SVC-003) ----------

struct KvRedis {
    client: crate::routers::db_nosql::RedisClient,
}

impl KvRedis {
    fn key(project_id: &str, key: &str) -> String {
        format!("ox:kv:{project_id}:{key}")
    }
}

async fn open_kv_redis(state: &AppState, database_id: &str) -> Result<KvRedis, ApiError> {
    use oxploy_infra::db::entities::{engine_database, redis as redis_entity};
    if let Some(row) =
        redis_entity::Entity::find_by_id(database_id.to_owned()).one(&state.db).await?
    {
        let client = crate::routers::db_nosql::RedisClient::open_for_record(
            state,
            oxploy_infra::databases::Engine::Redis,
            row.server_id.as_deref(),
            &row.app_name,
            &row.database_password,
        )
        .await?;
        return Ok(KvRedis { client });
    }
    if let Some(row) =
        engine_database::Entity::find_by_id(database_id.to_owned()).one(&state.db).await?
    {
        let engine = oxploy_infra::databases::Engine::parse(&row.engine).ok_or_else(|| {
            ApiError::BadRequest(format!("kv_database_id has unsupported engine '{}'", row.engine))
        })?;
        if !matches!(
            engine,
            oxploy_infra::databases::Engine::Redis
                | oxploy_infra::databases::Engine::Valkey
                | oxploy_infra::databases::Engine::Keydb
                | oxploy_infra::databases::Engine::Dragonfly
        ) {
            return Err(ApiError::BadRequest(format!(
                "kv_database_id must reference a Redis-family engine, got {}",
                engine.label()
            )));
        }
        let client = crate::routers::db_nosql::RedisClient::open_for_record(
            state,
            engine,
            row.server_id.as_deref(),
            &row.app_name,
            &row.database_password,
        )
        .await?;
        return Ok(KvRedis { client });
    }
    Err(ApiError::NotFound(format!("kv database {database_id} not found")))
}

async fn maybe_kv_redis(
    state: &AppState,
    row: &app_service_settings::Model,
) -> Result<Option<KvRedis>, ApiError> {
    match row.kv_database_id.as_deref() {
        Some(id) if !id.is_empty() => Ok(Some(open_kv_redis(state, id).await?)),
        _ => Ok(None),
    }
}

fn redis_is_nil(s: &str) -> bool {
    let t = s.trim();
    t.is_empty() || t == "(nil)"
}

fn redis_value(s: &str) -> String {
    s.trim_end_matches('\n').trim_end_matches('\r').to_owned()
}

fn kv_entry_view(row: &app_kv_entry::Model) -> Value {
    json!({
        "key": row.key,
        "value": row.value,
        "expires_at": ts_opt(row.expires_at),
        "created_at": ts(row.created_at),
        "updated_at": ts(row.updated_at),
    })
}

fn is_expired(row: &app_kv_entry::Model, at: OffsetDateTime) -> bool {
    row.expires_at.is_some_and(|e| e <= at)
}

async fn purge_expired_kv(state: &AppState, project_id: &str) {
    let at = now();
    // best-effort cleanup
    let _ = app_kv_entry::Entity::delete_many()
        .filter(app_kv_entry::Column::ProjectId.eq(project_id.to_owned()))
        .filter(app_kv_entry::Column::ExpiresAt.lte(at))
        .exec(&state.db)
        .await;
}

#[derive(Debug, Deserialize)]
pub struct KvPutBody {
    pub value: String,
    pub ttl_seconds: Option<i64>,
}

/// GET /projects/{id}/services/kv (management list)
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/services/kv", operation_id = "app_services_kv_list", tag = "app-services", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn kv_list_management(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let _proj = project_for(&auth, &state, &id, Action::Read).await?;
    purge_expired_kv(&state, &id).await;
    let rows = app_kv_entry::Entity::find()
        .filter(app_kv_entry::Column::ProjectId.eq(id))
        .order_by_asc(app_kv_entry::Column::Key)
        .limit(500)
        .all(&state.db)
        .await?;
    Ok(Json(json!({"items": rows.iter().map(kv_entry_view).collect::<Vec<_>>()})))
}

/// GET /app-services/v1/{project_id}/kv (SDK list)
#[instrument(skip_all)]
#[utoipa::path(get, path = "/app-services/v1/{project_id}/kv", operation_id = "sdk_kv_list", tag = "app-services", params(("project_id" = String, Path)), responses((status = 200, body = Object)))]
pub async fn sdk_kv_list(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let row = authenticate_service(&state, &project_id, &headers).await?;
    ensure_enabled(&row, "kv", row.kv_enabled)?;
    purge_expired_kv(&state, &project_id).await;
    let rows = app_kv_entry::Entity::find()
        .filter(app_kv_entry::Column::ProjectId.eq(project_id))
        .order_by_asc(app_kv_entry::Column::Key)
        .limit(500)
        .all(&state.db)
        .await?;
    Ok(Json(json!({"items": rows.iter().map(kv_entry_view).collect::<Vec<_>>()})))
}

/// GET /app-services/v1/{project_id}/kv/{key}
#[instrument(skip_all)]
#[utoipa::path(get, path = "/app-services/v1/{project_id}/kv/{key}", operation_id = "sdk_kv_get", tag = "app-services", params(("project_id" = String, Path), ("key" = String, Path)), responses((status = 200, body = Object)))]
pub async fn sdk_kv_get(
    State(state): State<AppState>,
    Path((project_id, key)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let row = authenticate_service(&state, &project_id, &headers).await?;
    ensure_enabled(&row, "kv", row.kv_enabled)?;
    if let Some(redis) = maybe_kv_redis(&state, &row).await? {
        let rkey = KvRedis::key(&project_id, &key);
        let out = redis.client.run_text(&["GET".to_owned(), rkey.clone()]).await?;
        if redis_is_nil(&out) {
            return Err(ApiError::NotFound("key not found".to_owned()));
        }
        let val = redis_value(&out);
        let ttl_out = redis.client.run_text(&["PTTL".to_owned(), rkey]).await?;
        let pttl = ttl_out.trim().parse::<i64>().unwrap_or(-1);
        let expires_at =
            if pttl > 0 { Some(ts(now() + Duration::milliseconds(pttl))) } else { None };
        return Ok(Json(
            json!({"key": key, "value": val, "expires_at": expires_at, "backend":"redis"}),
        ));
    }
    let found = app_kv_entry::Entity::find()
        .filter(app_kv_entry::Column::ProjectId.eq(project_id.clone()))
        .filter(app_kv_entry::Column::Key.eq(key.clone()))
        .one(&state.db)
        .await?;
    let Some(entry) = found else {
        return Err(ApiError::NotFound("key not found".to_owned()));
    };
    if is_expired(&entry, now()) {
        let _ = entry.delete(&state.db).await;
        return Err(ApiError::NotFound("key not found".to_owned()));
    }
    Ok(Json(kv_entry_view(&entry)))
}

/// PUT /app-services/v1/{project_id}/kv/{key}
#[instrument(skip_all)]
#[utoipa::path(put, path = "/app-services/v1/{project_id}/kv/{key}", operation_id = "sdk_kv_put", tag = "app-services", params(("project_id" = String, Path), ("key" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn sdk_kv_put(
    State(state): State<AppState>,
    Path((project_id, key)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<KvPutBody>,
) -> Result<Json<Value>, ApiError> {
    let row = authenticate_service(&state, &project_id, &headers).await?;
    ensure_enabled(&row, "kv", row.kv_enabled)?;
    if !svc::valid_key_name(&key) {
        return Err(refused("key", "invalid key".into()));
    }
    let value_bytes = i64::try_from(body.value.len()).unwrap_or(i64::MAX);
    if value_bytes > svc::MAX_KV_VALUE_BYTES {
        return Err(ApiError::PayloadTooLarge(svc::quota_exceeded_message("kv value")));
    }
    let at = now();
    let expires_at = body.ttl_seconds.map(|s| at + Duration::seconds(s.max(1)));

    if let Some(redis) = maybe_kv_redis(&state, &row).await? {
        let rkey = KvRedis::key(&project_id, &key);
        let existing = redis.client.run_text(&["GET".to_owned(), rkey.clone()]).await?;
        let old_val = existing.trim_end_matches('\n').to_string();
        // --raw: missing key may return empty/nil depending; treat "(nil)" as missing
        let old_size = if existing.trim() == "(nil)" {
            0i64
        } else {
            i64::try_from(old_val.len()).unwrap_or(i64::MAX)
        };
        let new_used = row.kv_used_bytes - old_size + value_bytes;
        if new_used > row.kv_quota_bytes {
            return Err(ApiError::PayloadTooLarge(svc::quota_exceeded_message("kv")));
        }
        // no partial write: only persist after quota passes
        let mut args = vec!["SET".to_owned(), rkey, body.value.clone()];
        if let Some(ttl) = body.ttl_seconds {
            args.push("EX".to_owned());
            args.push(ttl.max(1).to_string());
        }
        redis.client.run_text(&args).await?;
        let mut settings_active = row.into_active_model();
        settings_active.kv_used_bytes = Set(new_used.max(0));
        settings_active.updated_at = Set(at);
        settings_active.update(&state.db).await?;
        return Ok(Json(json!({
            "key": key,
            "value": body.value,
            "expires_at": expires_at.map(|v| ts(v)),
            "backend": "redis"
        })));
    }

    let existing = app_kv_entry::Entity::find()
        .filter(app_kv_entry::Column::ProjectId.eq(project_id.clone()))
        .filter(app_kv_entry::Column::Key.eq(key.clone()))
        .one(&state.db)
        .await?;
    let old_size =
        existing.as_ref().map_or(0_i64, |e| i64::try_from(e.value.len()).unwrap_or(i64::MAX));
    let new_used = row.kv_used_bytes - old_size + value_bytes;
    if new_used > row.kv_quota_bytes {
        return Err(ApiError::PayloadTooLarge(svc::quota_exceeded_message("kv")));
    }
    // no partial write: only persist after quota passes
    let saved = if let Some(existing) = existing {
        let mut active = existing.into_active_model();
        active.value = Set(body.value.clone());
        active.expires_at = Set(expires_at);
        active.updated_at = Set(at);
        active.update(&state.db).await?
    } else {
        app_kv_entry::ActiveModel {
            id: Set(new_id()),
            project_id: Set(project_id.clone()),
            key: Set(key.clone()),
            value: Set(body.value.clone()),
            expires_at: Set(expires_at),
            created_at: Set(at),
            updated_at: Set(at),
        }
        .insert(&state.db)
        .await?
    };
    // update usage
    let mut settings_active = row.into_active_model();
    settings_active.kv_used_bytes = Set(new_used.max(0));
    settings_active.updated_at = Set(at);
    settings_active.update(&state.db).await?;
    Ok(Json(kv_entry_view(&saved)))
}

/// DELETE /app-services/v1/{project_id}/kv/{key}
#[instrument(skip_all)]
#[utoipa::path(delete, path = "/app-services/v1/{project_id}/kv/{key}", operation_id = "sdk_kv_delete", tag = "app-services", params(("project_id" = String, Path), ("key" = String, Path)), responses((status = 200, body = Object)))]
pub async fn sdk_kv_delete(
    State(state): State<AppState>,
    Path((project_id, key)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let row = authenticate_service(&state, &project_id, &headers).await?;
    ensure_enabled(&row, "kv", row.kv_enabled)?;
    if let Some(redis) = maybe_kv_redis(&state, &row).await? {
        let rkey = KvRedis::key(&project_id, &key);
        let existing = redis.client.run_text(&["GET".to_owned(), rkey.clone()]).await?;
        let old_val = existing.trim_end_matches('\n').to_string();
        let old_size = if existing.trim() == "(nil)" {
            0i64
        } else {
            i64::try_from(old_val.len()).unwrap_or(i64::MAX)
        };
        redis.client.run_text(&["DEL".to_owned(), rkey]).await?;
        if existing.trim() != "(nil)" {
            let mut settings_active = row.into_active_model();
            settings_active.kv_used_bytes =
                Set((settings_active.kv_used_bytes.as_ref() - old_size).max(0));
            settings_active.updated_at = Set(now());
            settings_active.update(&state.db).await?;
        }
        return Ok(Json(json!({"deleted": true, "backend": "redis"})));
    }
    let found = app_kv_entry::Entity::find()
        .filter(app_kv_entry::Column::ProjectId.eq(project_id.clone()))
        .filter(app_kv_entry::Column::Key.eq(key.clone()))
        .one(&state.db)
        .await?;
    if let Some(entry) = found {
        let freed = i64::try_from(entry.value.len()).unwrap_or(i64::MAX);
        entry.delete(&state.db).await?;
        let mut settings_active = row.into_active_model();
        settings_active.kv_used_bytes =
            Set((settings_active.kv_used_bytes.as_ref() - freed).max(0));
        settings_active.updated_at = Set(now());
        settings_active.update(&state.db).await?;
    }
    Ok(Json(json!({"deleted": true})))
}

#[derive(Debug, Deserialize)]
pub struct KvIncrBody {
    pub by: Option<i64>,
}

/// POST /app-services/v1/{project_id}/kv/{key}/incr
#[instrument(skip_all)]
#[utoipa::path(post, path = "/app-services/v1/{project_id}/kv/{key}/incr", operation_id = "sdk_kv_incr", tag = "app-services", params(("project_id" = String, Path), ("key" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn sdk_kv_incr(
    State(state): State<AppState>,
    Path((project_id, key)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<KvIncrBody>,
) -> Result<Json<Value>, ApiError> {
    let row = authenticate_service(&state, &project_id, &headers).await?;
    ensure_enabled(&row, "kv", row.kv_enabled)?;
    if !svc::valid_key_name(&key) {
        return Err(refused("key", "invalid key".into()));
    }
    let by = body.by.unwrap_or(1);
    let at = now();

    if let Some(redis) = maybe_kv_redis(&state, &row).await? {
        let rkey = KvRedis::key(&project_id, &key);
        let existing = redis.client.run_text(&["GET".to_owned(), rkey.clone()]).await?;
        let old_val = existing.trim_end_matches('\n').to_string();
        let old_missing = existing.trim() == "(nil)";
        let current: i64 = if old_missing { 0 } else { old_val.parse().unwrap_or(0) };
        let old_size =
            if old_missing { 0i64 } else { i64::try_from(old_val.len()).unwrap_or(i64::MAX) };
        let new_val = current.saturating_add(by);
        let new_val_str = new_val.to_string();
        let value_bytes = i64::try_from(new_val_str.len()).unwrap_or(i64::MAX);
        let new_used = row.kv_used_bytes - old_size + value_bytes;
        if new_used > row.kv_quota_bytes {
            return Err(ApiError::PayloadTooLarge(svc::quota_exceeded_message("kv")));
        }
        // Atomic increment in Redis. If key is missing, INCRBY creates it.
        let out = redis.client.run_text(&["INCRBY".to_owned(), rkey, by.to_string()]).await?;
        let got = out.trim().parse::<i64>().unwrap_or(new_val);
        // If another writer raced and pushed us over quota, roll back (no partial write).
        let got_bytes = i64::try_from(got.to_string().len()).unwrap_or(i64::MAX);
        let actual_used = row.kv_used_bytes - old_size + got_bytes;
        if actual_used > row.kv_quota_bytes {
            let _ = redis
                .client
                .run_text(&[
                    "INCRBY".to_owned(),
                    KvRedis::key(&project_id, &key),
                    (-by).to_string(),
                ])
                .await;
            return Err(ApiError::PayloadTooLarge(svc::quota_exceeded_message("kv")));
        }
        let mut settings_active = row.into_active_model();
        settings_active.kv_used_bytes = Set(actual_used.max(0));
        settings_active.updated_at = Set(at);
        settings_active.update(&state.db).await?;
        return Ok(Json(json!({"key": key, "value": got, "backend":"redis"})));
    }

    // transaction for atomicity
    let txn = state.db.begin().await?;
    let found = app_kv_entry::Entity::find()
        .filter(app_kv_entry::Column::ProjectId.eq(project_id.clone()))
        .filter(app_kv_entry::Column::Key.eq(key.clone()))
        .one(&txn)
        .await?;
    let (current, existing) = match found {
        Some(e) if !is_expired(&e, at) => {
            let v = e.value.parse::<i64>().unwrap_or(0);
            (v, Some(e))
        }
        Some(e) => {
            let _ = e.clone().delete(&txn).await;
            (0i64, None)
        }
        None => (0i64, None),
    };
    let new_val = current.saturating_add(by);
    let value_str = new_val.to_string();
    let value_bytes = i64::try_from(value_str.len()).unwrap_or(i64::MAX);
    let old_size =
        existing.as_ref().map_or(0_i64, |e| i64::try_from(e.value.len()).unwrap_or(i64::MAX));
    let new_used = row.kv_used_bytes - old_size + value_bytes;
    if new_used > row.kv_quota_bytes {
        return Err(ApiError::PayloadTooLarge(svc::quota_exceeded_message("kv")));
    }
    let saved = if let Some(e) = existing {
        let mut a = e.into_active_model();
        a.value = Set(value_str);
        a.updated_at = Set(at);
        a.update(&txn).await?
    } else {
        app_kv_entry::ActiveModel {
            id: Set(new_id()),
            project_id: Set(project_id.clone()),
            key: Set(key.clone()),
            value: Set(value_str),
            expires_at: Set(None),
            created_at: Set(at),
            updated_at: Set(at),
        }
        .insert(&txn)
        .await?
    };
    let mut settings_active = row.into_active_model();
    settings_active.kv_used_bytes = Set(new_used.max(0));
    settings_active.updated_at = Set(at);
    settings_active.update(&txn).await?;
    txn.commit().await?;
    Ok(Json(json!({"key": saved.key, "value": saved.value.parse::<i64>().unwrap_or(0)})))
}

// ---------- Blob (SVC-004) ----------

fn blob_view(row: &app_blob_object::Model) -> Value {
    json!({
        "key": row.key,
        "content_type": row.content_type,
        "size_bytes": row.size_bytes,
        "created_at": ts(row.created_at),
        "updated_at": ts(row.updated_at),
    })
}

fn blob_storage_key(row: &app_service_settings::Model, key: &str) -> String {
    let prefix = row.blob_prefix.trim_matches('/');
    if prefix.is_empty() {
        format!("projects/{}/blobs/{}", row.project_id, key.trim_start_matches('/'))
    } else {
        format!("{}/projects/{}/blobs/{}", prefix, row.project_id, key.trim_start_matches('/'))
    }
}

async fn build_s3(
    state: &AppState,
    row: &app_service_settings::Model,
) -> Result<oxploy_infra::s3::S3Service, ApiError> {
    if row.blob_bucket.is_empty() {
        return Err(ApiError::BadRequest("blob bucket is not configured".to_owned()));
    }
    let secret = if row.blob_secret_key_encrypted.is_empty() {
        String::new()
    } else {
        decrypt_secret(state, &row.blob_secret_key_encrypted)?
    };
    let endpoint =
        if row.blob_endpoint.is_empty() { None } else { Some(row.blob_endpoint.as_str()) };
    oxploy_infra::s3::S3Service::new(
        endpoint,
        &row.blob_region,
        &row.blob_bucket,
        &row.blob_access_key_id,
        &secret,
    )
    .await
    .map_err(|e| ApiError::Internal(format!("s3 client error: {e}")))
}

/// GET /projects/{id}/services/blob (management list)
#[instrument(skip_all)]
#[utoipa::path(get, path = "/projects/{id}/services/blob", operation_id = "app_services_blob_list", tag = "app-services", params(("id" = String, Path)), responses((status = 200, body = Object)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn blob_list_management(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let _proj = project_for(&auth, &state, &id, Action::Read).await?;
    let rows = app_blob_object::Entity::find()
        .filter(app_blob_object::Column::ProjectId.eq(id))
        .order_by_asc(app_blob_object::Column::Key)
        .limit(500)
        .all(&state.db)
        .await?;
    Ok(Json(json!({"items": rows.iter().map(blob_view).collect::<Vec<_>>()})))
}

/// GET /app-services/v1/{project_id}/blob
#[instrument(skip_all)]
#[utoipa::path(get, path = "/app-services/v1/{project_id}/blob", operation_id = "sdk_blob_list", tag = "app-services", params(("project_id" = String, Path)), responses((status = 200, body = Object)))]
pub async fn sdk_blob_list(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let row = authenticate_service(&state, &project_id, &headers).await?;
    ensure_enabled(&row, "blob", row.blob_enabled)?;
    let rows = app_blob_object::Entity::find()
        .filter(app_blob_object::Column::ProjectId.eq(project_id))
        .order_by_asc(app_blob_object::Column::Key)
        .limit(500)
        .all(&state.db)
        .await?;
    Ok(Json(json!({"items": rows.iter().map(blob_view).collect::<Vec<_>>()})))
}

/// PUT /app-services/v1/{project_id}/blob/{key}
#[instrument(skip_all)]
#[utoipa::path(put, path = "/app-services/v1/{project_id}/blob/{key}", operation_id = "sdk_blob_put", tag = "app-services", params(("project_id" = String, Path), ("key" = String, Path)), responses((status = 200, body = Object)))]
pub async fn sdk_blob_put(
    State(state): State<AppState>,
    Path((project_id, key)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let row = authenticate_service(&state, &project_id, &headers).await?;
    ensure_enabled(&row, "blob", row.blob_enabled)?;
    if !svc::valid_key_name(&key) {
        return Err(refused("key", "invalid key".into()));
    }
    let size = i64::try_from(body.len()).unwrap_or(i64::MAX);
    if size > svc::MAX_BLOB_BYTES {
        return Err(ApiError::PayloadTooLarge(svc::quota_exceeded_message("blob object")));
    }
    let existing = app_blob_object::Entity::find()
        .filter(app_blob_object::Column::ProjectId.eq(project_id.clone()))
        .filter(app_blob_object::Column::Key.eq(key.clone()))
        .one(&state.db)
        .await?;
    let old_size = existing.as_ref().map_or(0_i64, |e| e.size_bytes);
    let new_used = row.blob_used_bytes - old_size + size;
    if new_used > row.blob_quota_bytes {
        return Err(ApiError::PayloadTooLarge(svc::quota_exceeded_message("blob")));
    }
    let storage_key = blob_storage_key(&row, &key);
    let s3 = build_s3(&state, &row).await?;
    s3.put_object(&storage_key, &body)
        .await
        .map_err(|e| ApiError::Internal(format!("blob put failed: {e}")))?;
    let at = now();
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_owned();
    let saved = if let Some(existing) = existing {
        let mut a = existing.into_active_model();
        a.content_type = Set(content_type);
        a.size_bytes = Set(size);
        a.storage_key = Set(storage_key);
        a.updated_at = Set(at);
        a.update(&state.db).await?
    } else {
        app_blob_object::ActiveModel {
            id: Set(new_id()),
            project_id: Set(project_id.clone()),
            key: Set(key.clone()),
            content_type: Set(content_type),
            size_bytes: Set(size),
            storage_key: Set(storage_key),
            created_at: Set(at),
            updated_at: Set(at),
        }
        .insert(&state.db)
        .await?
    };
    let mut settings_active = row.into_active_model();
    settings_active.blob_used_bytes = Set(new_used.max(0));
    settings_active.updated_at = Set(at);
    settings_active.update(&state.db).await?;
    Ok(Json(blob_view(&saved)))
}

/// GET /app-services/v1/{project_id}/blob/{key}
#[instrument(skip_all)]
#[utoipa::path(get, path = "/app-services/v1/{project_id}/blob/{key}", operation_id = "sdk_blob_get", tag = "app-services", params(("project_id" = String, Path), ("key" = String, Path)), responses((status = 200, body = Object)))]
pub async fn sdk_blob_get(
    State(state): State<AppState>,
    Path((project_id, key)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let row = authenticate_service(&state, &project_id, &headers).await?;
    ensure_enabled(&row, "blob", row.blob_enabled)?;
    let found = app_blob_object::Entity::find()
        .filter(app_blob_object::Column::ProjectId.eq(project_id.clone()))
        .filter(app_blob_object::Column::Key.eq(key.clone()))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("blob not found".to_owned()))?;
    let s3 = build_s3(&state, &row).await?;
    let data = s3
        .get_object(&found.storage_key)
        .await
        .map_err(|e| ApiError::Internal(format!("blob get failed: {e}")))?;
    Ok(([(header::CONTENT_TYPE, found.content_type.clone())], Bytes::from(data)).into_response())
}

/// DELETE /app-services/v1/{project_id}/blob/{key}
#[instrument(skip_all)]
#[utoipa::path(delete, path = "/app-services/v1/{project_id}/blob/{key}", operation_id = "sdk_blob_delete", tag = "app-services", params(("project_id" = String, Path), ("key" = String, Path)), responses((status = 200, body = Object)))]
pub async fn sdk_blob_delete(
    State(state): State<AppState>,
    Path((project_id, key)): Path<(String, String)>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let row = authenticate_service(&state, &project_id, &headers).await?;
    ensure_enabled(&row, "blob", row.blob_enabled)?;
    let found = app_blob_object::Entity::find()
        .filter(app_blob_object::Column::ProjectId.eq(project_id.clone()))
        .filter(app_blob_object::Column::Key.eq(key.clone()))
        .one(&state.db)
        .await?;
    if let Some(obj) = found {
        let s3 = build_s3(&state, &row).await?;
        s3.delete_object(&obj.storage_key)
            .await
            .map_err(|e| ApiError::Internal(format!("blob delete failed: {e}")))?;
        let freed = obj.size_bytes;
        obj.delete(&state.db).await?;
        let mut settings_active = row.into_active_model();
        settings_active.blob_used_bytes =
            Set((settings_active.blob_used_bytes.as_ref() - freed).max(0));
        settings_active.updated_at = Set(now());
        settings_active.update(&state.db).await?;
    }
    Ok(Json(json!({"deleted": true})))
}

// ---------- Feature flags (SVC-005) ----------

/// A feature flag as the API returns it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct FlagResponse {
    pub id: String,
    pub project_id: String,
    pub environment: String,
    pub key: String,
    pub kind: String,
    pub enabled: bool,
    pub percentage: i32,
    pub description: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Answer of `GET /projects/{id}/services/flags`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct FlagsResponse {
    pub items: Vec<FlagResponse>,
}

/// Answer of the SDK flags snapshot.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct FlagSnapshotResponse {
    pub environment: String,
    pub flags: Vec<FlagResponse>,
    pub evaluated: BTreeMap<String, bool>,
}

/// Answer of a delete route.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(as = AppServicesDeletedResponse)]
pub struct DeletedResponse {
    pub deleted: bool,
}

fn flag_view(row: &app_feature_flag::Model) -> FlagResponse {
    FlagResponse {
        id: row.id.clone(),
        project_id: row.project_id.clone(),
        environment: row.environment.clone(),
        key: row.key.clone(),
        kind: row.kind.clone(),
        enabled: row.enabled,
        percentage: row.percentage,
        description: row.description.clone(),
        created_at: ts(row.created_at),
        updated_at: ts(row.updated_at),
    }
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct FlagBody {
    pub key: String,
    pub environment: Option<String>,
    pub kind: Option<String>,
    pub enabled: Option<bool>,
    pub percentage: Option<i32>,
    pub description: Option<String>,
}

/// GET /projects/{id}/services/flags
#[instrument(skip_all)]
#[allow(clippy::implicit_hasher)]
#[utoipa::path(get, path = "/projects/{id}/services/flags", operation_id = "app_services_flags_list", tag = "app-services", params(("id" = String, Path), ("environment" = Option<String>, Query)), responses((status = 200, body = FlagsResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn list_flags(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Result<Json<FlagsResponse>, ApiError> {
    let _proj = project_for(&auth, &state, &id, Action::Read).await?;
    let mut find =
        app_feature_flag::Entity::find().filter(app_feature_flag::Column::ProjectId.eq(id));
    if let Some(env) = q.get("environment") {
        find = find.filter(app_feature_flag::Column::Environment.eq(env.clone()));
    }
    let rows = find.order_by_asc(app_feature_flag::Column::Key).all(&state.db).await?;
    Ok(Json(FlagsResponse { items: rows.iter().map(flag_view).collect() }))
}

/// POST /projects/{id}/services/flags
#[instrument(skip_all)]
#[utoipa::path(post, path = "/projects/{id}/services/flags", operation_id = "app_services_flags_create", tag = "app-services", params(("id" = String, Path)), request_body = FlagBody, responses((status = 200, body = FlagResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn create_flag(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<FlagBody>,
) -> Result<Json<FlagResponse>, ApiError> {
    let proj = project_for(&auth, &state, &id, Action::Update).await?;
    let key = body.key.trim().to_owned();
    if !svc::valid_flag_key(&key) {
        return Err(refused("key", "invalid flag key".into()));
    }
    let environment = body.environment.unwrap_or_else(|| "production".to_owned());
    if !svc::valid_env_name(&environment) {
        return Err(refused("environment", "invalid environment".into()));
    }
    let kind = svc::FlagKind::parse(body.kind.as_deref().unwrap_or("boolean"))
        .ok_or_else(|| refused("kind", "must be boolean or percentage".into()))?;
    let percentage = svc::clamp_percentage(body.percentage.unwrap_or(0));
    let at = now();
    let row = app_feature_flag::ActiveModel {
        id: Set(new_id()),
        project_id: Set(proj.project_id.clone()),
        environment: Set(environment),
        key: Set(key),
        kind: Set(kind.as_str().to_owned()),
        enabled: Set(body.enabled.unwrap_or(false)),
        percentage: Set(percentage),
        description: Set(body.description.unwrap_or_default()),
        created_at: Set(at),
        updated_at: Set(at),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(flag_view(&row)))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct FlagPatchBody {
    pub enabled: Option<bool>,
    pub percentage: Option<i32>,
    pub description: Option<String>,
    pub kind: Option<String>,
}

/// PATCH /projects/{id}/services/flags/{flag_id}
#[instrument(skip_all)]
#[utoipa::path(patch, path = "/projects/{id}/services/flags/{flag_id}", operation_id = "app_services_flags_update", tag = "app-services", params(("id" = String, Path), ("flag_id" = String, Path)), request_body = FlagPatchBody, responses((status = 200, body = FlagResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn update_flag(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, flag_id)): Path<(String, String)>,
    Json(body): Json<FlagPatchBody>,
) -> Result<Json<FlagResponse>, ApiError> {
    let _proj = project_for(&auth, &state, &id, Action::Update).await?;
    let row = app_feature_flag::Entity::find_by_id(flag_id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("flag not found".to_owned()))?;
    if row.project_id != id {
        return Err(ApiError::NotFound("flag not found".to_owned()));
    }
    let mut active = row.into_active_model();
    if let Some(v) = body.enabled {
        active.enabled = Set(v);
    }
    if let Some(v) = body.percentage {
        active.percentage = Set(svc::clamp_percentage(v));
    }
    if let Some(v) = body.description {
        active.description = Set(v);
    }
    if let Some(v) = body.kind {
        let kind = svc::FlagKind::parse(&v)
            .ok_or_else(|| refused("kind", "must be boolean or percentage".into()))?;
        active.kind = Set(kind.as_str().to_owned());
    }
    active.updated_at = Set(now());
    let row = active.update(&state.db).await?;
    Ok(Json(flag_view(&row)))
}

/// DELETE /projects/{id}/services/flags/{flag_id}
#[instrument(skip_all)]
#[utoipa::path(delete, path = "/projects/{id}/services/flags/{flag_id}", operation_id = "app_services_flags_delete", tag = "app-services", params(("id" = String, Path), ("flag_id" = String, Path)), responses((status = 200, body = DeletedResponse)), security(("sessionCookie" = []), ("bearerAuth" = [])))]
pub async fn delete_flag(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, flag_id)): Path<(String, String)>,
) -> Result<Json<DeletedResponse>, ApiError> {
    let _proj = project_for(&auth, &state, &id, Action::Delete).await?;
    let row = app_feature_flag::Entity::find_by_id(flag_id.clone())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("flag not found".to_owned()))?;
    if row.project_id != id {
        return Err(ApiError::NotFound("flag not found".to_owned()));
    }
    row.delete(&state.db).await?;
    Ok(Json(DeletedResponse { deleted: true }))
}

#[derive(Debug, Deserialize)]
pub struct SnapshotQuery {
    pub environment: Option<String>,
    pub subject: Option<String>,
}

/// GET /app-services/v1/{project_id}/flags (SDK snapshot + evaluation)
#[instrument(skip_all)]
#[utoipa::path(get, path = "/app-services/v1/{project_id}/flags", operation_id = "sdk_flags_snapshot", tag = "app-services", params(("project_id" = String, Path)), responses((status = 200, body = FlagSnapshotResponse)))]
pub async fn sdk_flags_snapshot(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<SnapshotQuery>,
) -> Result<Json<FlagSnapshotResponse>, ApiError> {
    let row = authenticate_service(&state, &project_id, &headers).await?;
    if !row.enabled {
        return Err(ApiError::Forbidden(
            "app services are not enabled for this project".to_owned(),
        ));
    }
    let env = q.environment.unwrap_or_else(|| "production".to_owned());
    let rows = app_feature_flag::Entity::find()
        .filter(app_feature_flag::Column::ProjectId.eq(project_id.clone()))
        .filter(app_feature_flag::Column::Environment.eq(env.clone()))
        .order_by_asc(app_feature_flag::Column::Key)
        .all(&state.db)
        .await?;
    let flags: Vec<svc::FlagSnapshot> = rows
        .iter()
        .map(|r| svc::FlagSnapshot {
            key: r.key.clone(),
            kind: r.kind.clone(),
            enabled: r.enabled,
            percentage: r.percentage,
        })
        .collect();
    let subject = q.subject.unwrap_or_default();
    let evaluated =
        if subject.is_empty() { BTreeMap::new() } else { svc::evaluate_snapshot(&flags, &subject) };
    // exposure events into P23 (best-effort) when a subject is present
    if !subject.is_empty() {
        record_flag_exposures(&state, &project_id, &env, &subject, &evaluated).await;
    }
    Ok(Json(FlagSnapshotResponse {
        environment: env,
        flags: rows.iter().map(flag_view).collect(),
        evaluated,
    }))
}

async fn record_flag_exposures(
    state: &AppState,
    project_id: &str,
    environment: &str,
    subject: &str,
    evaluated: &BTreeMap<String, bool>,
) {
    // Insert exposure into P23 analytics_event when observability settings exist.
    let Ok(Some(obs)) = oxploy_infra::db::entities::obs_settings::Entity::find()
        .filter(
            oxploy_infra::db::entities::obs_settings::Column::ProjectId.eq(project_id.to_owned()),
        )
        .one(&state.db)
        .await
    else {
        return;
    };
    if !obs.enabled || !obs.analytics_enabled {
        return;
    }
    let at = now();
    for (key, value) in evaluated {
        let _ = oxploy_infra::db::entities::analytics_event::ActiveModel {
            id: Set(new_id()),
            settings_id: Set(obs.id.clone()),
            project_id: Set(project_id.to_owned()),
            kind: Set("custom".to_owned()),
            visitor_hash: Set(svc::sha256_hex(subject)),
            session_hash: Set(None),
            ip_hash: Set(None),
            page_path: Set(None),
            page_url: Set(None),
            referrer_host: Set(None),
            source: Set("sdk".to_owned()),
            medium: Set(Some("feature-flag".to_owned())),
            campaign: Set(None),
            event_name: Set(Some(format!("flag:{key}"))),
            browser: Set(String::new()),
            os: Set(String::new()),
            device: Set(String::new()),
            is_bot: Set(false),
            metrics: Set(json!({})),
            properties: Set(json!({"flag": key, "value": value, "environment": environment, "subject_hash": svc::sha256_hex(subject)})),
            created_at: Set(at),
        }
        .insert(&state.db)
        .await;
    }
}
