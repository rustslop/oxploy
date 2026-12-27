//! Telemetry providers (OBS-018; P12.S05).
//!
//! An organization keeps a provider for each backend it wants to know what
//! its servers measure and what their containers write. A server sends to
//! the providers chosen for it from one OpenTelemetry Collector container
//! Oxploy manages on it ([`oxploy_infra::server::telemetry`]).
//!
//! The settings are saved with their keys encrypted under `OXPLOY_DATA_KEY`.
//! A request never sees a key back: the answer says whether there is one,
//! and a request that leaves a key out keeps the one saved.

use std::fmt::Write as _;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use base64::Engine as _;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{server, telemetry_provider};
use oxploy_infra::db::services::core::{find_server_by_id, find_servers_by_organization};
use oxploy_infra::server::telemetry::{self, Field, Kind, Settings, Signal, Target};
use oxploy_infra::server::{ServerContext, is_local_server_id};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// How long one request of a connection test may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// How long reading the collector of one server may take.
const SERVER_TIMEOUT: Duration = Duration::from_secs(5);

/// The settings of a provider as an answer shows them: each key is
/// replaced by whether there is one. Fields the kind does not use are left
/// out.
#[derive(Debug, Deserialize, Serialize, utoipa::ToSchema)]
pub struct ProviderSettingsResponse {
    /// The endpoint of the backend.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// The user name, where the backend takes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Whether an API key is saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<bool>,
    /// The tenant id, where the backend takes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    /// Whether a license key is saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license_key: Option<bool>,
    /// The region, where the backend takes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// The organization, where the backend takes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub org: Option<String>,
    /// The bucket, where the backend takes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bucket: Option<String>,
    /// The site, where the backend takes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    /// Whether an access key id is saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_key_id: Option<bool>,
    /// Whether a secret access key is saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_access_key: Option<bool>,
    /// The log group, where the backend takes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_group: Option<String>,
    /// The log stream, where the backend takes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_stream: Option<String>,
    /// The index, where the backend takes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    /// The source type, where the backend takes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sourcetype: Option<String>,
    /// The metrics index, where the backend takes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics_index: Option<String>,
}

/// The settings of a provider as a request gives them. A key left out keeps
/// the one saved.
#[derive(Debug, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProviderSettingsRequest {
    /// The endpoint of the backend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// The user name, where the backend takes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// The API key or token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// The tenant id, where the backend takes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant_id: Option<String>,
    /// The license key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_key: Option<String>,
    /// The region, where the backend takes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// The organization, where the backend takes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub org: Option<String>,
    /// The bucket, where the backend takes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket: Option<String>,
    /// The site, where the backend takes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    /// Access key id of an IAM user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_key_id: Option<String>,
    /// Secret access key of that user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_access_key: Option<String>,
    /// The log group name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_group: Option<String>,
    /// The log stream name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_stream: Option<String>,
    /// The index for logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    /// The source type for logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sourcetype: Option<String>,
    /// The index for metrics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics_index: Option<String>,
}

/// A provider, as a request sees it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(as = TelemetryProviderResponse)]
pub struct ProviderResponse {
    /// ULID of the provider.
    pub id: String,
    /// The organization it belongs to.
    pub organization_id: String,
    /// Name the organization gives it.
    pub name: String,
    /// Which backend.
    pub kind: Kind,
    /// Which signals go to it.
    pub signals: Vec<Signal>,
    /// Whether it ships.
    pub enabled: bool,
    /// The settings as saved, with each key replaced by whether there is
    /// one.
    pub settings: ProviderSettingsResponse,
    /// When the provider was made, in seconds since the epoch.
    pub created_at: i64,
}

/// A provider and what changing or removing it did to the collectors that
/// sent to it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ChangeResponse {
    /// The provider.
    #[serde(flatten)]
    pub provider: ProviderResponse,
    /// What did not go as asked.
    pub warning: Option<String>,
    /// Whether the collector of a server was started again from the change.
    pub reapplied: bool,
}

/// One kind of backend, and what its settings are.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TypeResponse {
    /// The kind.
    pub kind: Kind,
    /// What a person calls the backend.
    pub label: &'static str,
    /// The signals the collector can send to it.
    pub signals: &'static [Signal],
    /// The names of the fields that hold a key.
    pub key_fields: Vec<&'static str>,
    /// The fields of the settings.
    pub fields: &'static [Field],
}

/// The collector of one server, as last read.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServerStatus {
    /// The server.
    pub server_id: String,
    /// Its name.
    pub name: String,
    /// Its address.
    pub ip_address: String,
    /// The providers chosen for it.
    pub telemetry_provider_ids: Vec<String>,
    /// `running`, `not-running` (a collector is there and does not run),
    /// `stopped` (there is none), or `unknown` (the server could not be
    /// asked).
    pub status: &'static str,
    /// The container as last read, where it could be.
    pub container: Option<telemetry::CollectorContainer>,
    /// What did not go as asked.
    pub warning: Option<String>,
    /// What a request did.
    pub message: Option<String>,
}

/// What a connection test came to.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TestResponse {
    /// Whether the backend answered as it should.
    pub success: bool,
    /// What was asked and answered.
    pub message: String,
}

/// Request body of `POST /telemetry/providers`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = TelemetryCreateProviderRequest)]
pub struct CreateProviderRequest {
    /// Name of the provider.
    pub name: String,
    /// Which backend.
    pub kind: Kind,
    /// Which signals go to it; at least one.
    pub signals: Vec<Signal>,
    /// Whether it ships; `true` where left out.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The settings of the backend.
    pub settings: ProviderSettingsRequest,
}

/// Request body of `PATCH /telemetry/providers/{id}`.
#[derive(Debug, Default, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateProviderRequest {
    /// A new name.
    pub name: Option<String>,
    /// Another backend; its settings are then needed.
    pub kind: Option<Kind>,
    /// Other signals.
    pub signals: Option<Vec<Signal>>,
    /// Whether it ships.
    pub enabled: Option<bool>,
    /// The settings; a key left out keeps the one saved.
    pub settings: Option<ProviderSettingsRequest>,
}

/// Request body of `POST /telemetry/providers/test`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TestProviderRequest {
    /// Which backend.
    pub kind: Kind,
    /// Which signals would go to it.
    pub signals: Vec<Signal>,
    /// The settings of the backend.
    pub settings: ProviderSettingsRequest,
}

/// Request body of `POST /telemetry/providers/{id}/test`.
#[derive(Debug, Default, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TestSavedRequest {
    /// Other signals than those saved.
    pub signals: Option<Vec<Signal>>,
}

/// Request body of `PUT /servers/{id}/telemetry`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
#[schema(as = TelemetryDeployRequest)]
pub struct DeployRequest {
    /// The providers the server sends to; at least one.
    pub provider_ids: Vec<String>,
}

fn yes() -> bool {
    true
}

fn refused(field: &str, reason: String) -> ApiError {
    crate::routers::field_validation_error(field, reason)
}

fn internal(error: impl std::fmt::Display) -> ApiError {
    ApiError::Internal(error.to_string())
}

fn key_of(state: &AppState) -> Option<&[u8]> {
    state.encryption_key.as_deref().map(Vec::as_slice)
}

fn kind_of(saved: &str) -> Result<Kind, ApiError> {
    serde_json::from_value::<Kind>(Value::String(saved.to_owned()))
        .map_err(|_| internal(format!("a provider is saved as {saved}, which is not a kind")))
}

fn signals_of(saved: &Value) -> Result<Vec<Signal>, ApiError> {
    serde_json::from_value::<Vec<Signal>>(saved.clone())
        .map_err(|_| internal("a provider is saved with signals that are not known"))
}

fn response_of(row: &telemetry_provider::Model) -> Result<ProviderResponse, ApiError> {
    let kind = kind_of(&row.kind)?;
    let settings = masked(&row.settings, kind)?;
    Ok(ProviderResponse {
        id: row.telemetry_provider_id.clone(),
        organization_id: row.organization_id.clone(),
        name: row.name.clone(),
        kind,
        signals: signals_of(&row.signals)?,
        enabled: row.enabled,
        settings,
        created_at: row.created_at.unix_timestamp(),
    })
}

/// The settings as a request sees them: each key replaced by whether there
/// is one.
fn masked(saved: &Value, kind: Kind) -> Result<ProviderSettingsResponse, ApiError> {
    let mut shown = saved.clone();
    let part = shown
        .as_object_mut()
        .ok_or_else(|| internal("a provider is saved with settings that are not an object"))?;
    for field in kind.key_fields() {
        let there = part.get(field).and_then(Value::as_str).is_some_and(|value| !value.is_empty());
        if part.contains_key(field) {
            part.insert(field.to_owned(), Value::Bool(there));
        }
    }
    serde_json::from_value(shown)
        .map_err(|e| internal(format!("a provider is saved with settings that do not fit: {e}")))
}

/// The settings of a request as JSON, the shape `Settings::parse` and the
/// row keep.
fn request_settings(settings: &ProviderSettingsRequest) -> Result<Value, ApiError> {
    serde_json::to_value(settings).map_err(internal)
}

/// The settings as the row keeps them: `given`, with each key sealed.
fn sealed_of(kind: Kind, given: &Value, sealed: &Settings) -> Result<Value, ApiError> {
    let tagged = serde_json::to_value(sealed).map_err(internal)?;
    let mut kept = given.clone();
    for field in kind.key_fields() {
        let value = tagged.get(kind.as_str()).and_then(|part| part.get(field));
        let part = kept.as_object_mut().filter(|part| part.contains_key(field));
        if let (Some(value), Some(part)) = (value, part) {
            part.insert(field.to_owned(), value.clone());
        }
    }
    Ok(kept)
}

fn check_name(name: &str) -> Result<(), ApiError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        Err(refused("name", "must be 1 to 100 characters".to_owned()))
    } else {
        Ok(())
    }
}

fn check_signals(kind: Kind, signals: &[Signal]) -> Result<(), ApiError> {
    if signals.is_empty() {
        return Err(refused("signals", "choose at least one signal".to_owned()));
    }
    if signals.iter().enumerate().any(|(at, signal)| signals[..at].contains(signal)) {
        return Err(refused("signals", "a signal can only be chosen once".to_owned()));
    }
    let taken = kind.signals();
    if signals.iter().any(|signal| !taken.contains(signal)) {
        return Err(refused(
            "signals",
            format!("{} takes {} alone", kind.label(), names_of(taken)),
        ));
    }
    Ok(())
}

fn names_of(signals: &[Signal]) -> String {
    signals
        .iter()
        .map(|signal| match signal {
            Signal::Logs => "logs",
            Signal::Metrics => "metrics",
        })
        .collect::<Vec<_>>()
        .join(" and ")
}

async fn organization_of(auth: &AuthUser, state: &AppState) -> String {
    auth.resolve_organization_id(&state.db).await
}

async fn providers_of(
    state: &AppState,
    organization_id: &str,
) -> Result<Vec<telemetry_provider::Model>, ApiError> {
    Ok(telemetry_provider::Entity::find()
        .filter(telemetry_provider::Column::OrganizationId.eq(organization_id))
        .all(&state.db)
        .await?)
}

async fn provider_of(
    state: &AppState,
    organization_id: &str,
    id: &str,
) -> Result<telemetry_provider::Model, ApiError> {
    let row = telemetry_provider::Entity::find_by_id(id.to_owned())
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("telemetry provider {id} not found")))?;
    if row.organization_id != organization_id {
        return Err(ApiError::NotFound(format!("telemetry provider {id} not found")));
    }
    Ok(row)
}

/// The servers of an organization that send to the provider `id`.
async fn servers_sending_to(
    state: &AppState,
    organization_id: &str,
    id: &str,
) -> Result<Vec<server::Model>, ApiError> {
    let mut sending = Vec::new();
    for server in find_servers_by_organization(&state.db, organization_id).await? {
        if telemetry::selection_of(server.telemetry_provider_ids.as_ref())
            .iter()
            .any(|chosen| chosen == id)
        {
            sending.push(server);
        }
    }
    Ok(sending)
}

/// Reach `server` and do on it what `what` does, through the
/// [`ServerContext`] of the server, which is closed after, whatever came of
/// it.
async fn on_server<T>(
    state: &AppState,
    server: &server::Model,
    what: impl AsyncFnOnce(&ServerContext) -> Result<T, oxploy_infra::error::InfraError>,
) -> Result<T, String> {
    let ctx = state
        .resolve_server(Some(&server.server_id))
        .await
        .map_err(|e| format!("the server could not be reached: {e}"))?;
    let outcome = what(&ctx).await;
    ctx.close().await;
    outcome.map_err(|e| e.to_string())
}

/// Make the server match the providers chosen for it: start its collector
/// from the providers that are enabled, or remove it where there is none.
async fn reconcile(
    state: &AppState,
    server: &server::Model,
    organization_id: &str,
) -> Result<bool, String> {
    let chosen = telemetry::selection_of(server.telemetry_provider_ids.as_ref());
    let mut targets: Vec<Target> = Vec::new();
    let mut cloudwatch = 0usize;
    for row in providers_of(state, organization_id).await.map_err(|e| format!("{e:?}"))? {
        if !row.enabled || !chosen.contains(&row.telemetry_provider_id) {
            continue;
        }
        let kind = kind_of(&row.kind).map_err(|e| format!("{e:?}"))?;
        if kind == Kind::AwsCloudwatch {
            cloudwatch += 1;
        }
        let signals: Vec<Signal> = signals_of(&row.signals)
            .map_err(|e| format!("{e:?}"))?
            .into_iter()
            .filter(|signal| kind.signals().contains(signal))
            .collect();
        if signals.is_empty() {
            continue;
        }
        let sealed = Settings::parse(kind, &signals, &row.settings)
            .map_err(|e| format!("the settings of provider \"{}\" are not valid: {e}", row.name))?;
        let opened = telemetry::open(&sealed, key_of(state))
            .map_err(|e| format!("the keys of provider \"{}\" cannot be read: {e}", row.name))?;
        targets.push(Target { ordinal: targets.len(), settings: opened, signals });
    }
    // The collector takes the keys of AWS from one pair of variables.
    if cloudwatch > 1 {
        return Err("one aws_cloudwatch provider at most can be chosen for a server".to_owned());
    }
    if targets.is_empty() {
        return on_server(state, server, async |ctx| telemetry::stop(ctx).await)
            .await
            .map(|_| false);
    }
    let (id, name) = (server.server_id.clone(), server.name.clone());
    on_server(state, server, async move |ctx| telemetry::start(ctx, &id, &name, &targets).await)
        .await
        .map(|_| true)
}

/// Start the collectors of `servers` again, and say which could not be.
async fn reapply(
    state: &AppState,
    servers: &[server::Model],
    organization_id: &str,
) -> Option<String> {
    let mut failures = Vec::new();
    for server in servers {
        if let Err(e) = reconcile(state, server, organization_id).await {
            failures.push(format!("{}: {e}", server.name));
        }
    }
    (!failures.is_empty())
        .then(|| format!("the collector could not be applied on {}", failures.join("; ")))
}

/// The server of a request that deploys or removes a collector.
async fn target_server(
    state: &AppState,
    organization_id: &str,
    id: &str,
) -> Result<server::Model, ApiError> {
    if is_local_server_id(Some(id)) {
        return Err(refused(
            "server_id",
            "the telemetry collector runs on a remote server: the host of the panel is not a target"
                .to_owned(),
        ));
    }
    let server = find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    if server.organization_id != organization_id {
        return Err(ApiError::NotFound(format!("server {id} not found")));
    }
    Ok(server)
}

/// Save `chosen` as the providers `server` sends to.
async fn choose(
    state: &AppState,
    server_id: &str,
    chosen: Option<Vec<String>>,
) -> Result<(), ApiError> {
    server::ActiveModel {
        server_id: Set(server_id.to_owned()),
        telemetry_provider_ids: Set(
            chosen.map(|chosen| Value::Array(chosen.into_iter().map(Value::String).collect()))
        ),
        ..Default::default()
    }
    .update(&state.db)
    .await?;
    Ok(())
}

/// Read the collector of `server`; a server that cannot be asked is `unknown`
/// and is not an error.
async fn status_of(state: &AppState, server: &server::Model) -> ServerStatus {
    let read = tokio::time::timeout(SERVER_TIMEOUT, async {
        let ctx = state
            .resolve_server(Some(&server.server_id))
            .await
            .map_err(|e| format!("the server could not be reached: {e}"))?;
        let read = telemetry::status(&ctx).await;
        ctx.close().await;
        read.map_err(|e| e.to_string())
    })
    .await;
    let mut warning = None;
    let (status, container) = match read {
        Ok(Ok(Some(collector))) => {
            let status = if collector.running && collector.restart_count == 0 {
                "running"
            } else {
                "not-running"
            };
            (status, Some(collector))
        }
        Ok(Ok(None)) => ("stopped", None),
        Ok(Err(e)) => {
            warning = Some(format!("the telemetry collector of the server could not be read: {e}"));
            ("unknown", None)
        }
        Err(_) => {
            warning =
                Some("the telemetry collector of the server could not be read in time".to_owned());
            ("unknown", None)
        }
    };
    ServerStatus {
        server_id: server.server_id.clone(),
        name: server.name.clone(),
        ip_address: server.ip_address.clone(),
        telemetry_provider_ids: telemetry::selection_of(server.telemetry_provider_ids.as_ref()),
        status,
        container,
        warning,
        message: None,
    }
}

/// `GET /telemetry/providers/types`: the kinds of backend, and what each
/// takes.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/telemetry/providers/types",
    operation_id = "telemetry_provider_types",
    tag = "telemetry_provider",
    responses((status = OK, body = Vec<TypeResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn types(auth: AuthUser) -> Result<Json<Vec<TypeResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    Ok(Json(
        Kind::all()
            .iter()
            .map(|kind| TypeResponse {
                kind: *kind,
                label: kind.label(),
                signals: kind.signals(),
                key_fields: kind.key_fields(),
                fields: kind.fields(),
            })
            .collect(),
    ))
}

/// `GET /telemetry/providers`: the providers of the organization.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/telemetry/providers",
    operation_id = "telemetry_provider_list",
    tag = "telemetry_provider",
    responses((status = OK, body = Vec<ProviderResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<ProviderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let organization_id = organization_of(&auth, &state).await;
    let mut providers = Vec::new();
    for row in providers_of(&state, &organization_id).await? {
        providers.push(response_of(&row)?);
    }
    Ok(Json(providers))
}

/// `POST /telemetry/providers`: keep a provider. Nothing is sent until a
/// server is told to send to it.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/telemetry/providers",
    operation_id = "telemetry_provider_create",
    tag = "telemetry_provider",
    request_body = CreateProviderRequest,
    responses((status = OK, body = ProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateProviderRequest>,
) -> Result<Json<ProviderResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let organization_id = organization_of(&auth, &state).await;
    check_name(&body.name)?;
    check_signals(body.kind, &body.signals)?;
    let given = request_settings(&body.settings)?;
    let settings = Settings::parse(body.kind, &body.signals, &given)
        .map_err(|e| refused(e.field, e.reason))?;
    let sealed = telemetry::seal(&settings, key_of(&state)).map_err(internal)?;
    let row = telemetry_provider::ActiveModel {
        telemetry_provider_id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(organization_id),
        name: Set(body.name.trim().to_owned()),
        kind: Set(body.kind.as_str().to_owned()),
        signals: Set(json!(body.signals)),
        settings: Set(sealed_of(body.kind, &given, &sealed)?),
        enabled: Set(body.enabled),
        ..Default::default()
    }
    .insert(&state.db)
    .await?;
    Ok(Json(response_of(&row)?))
}

/// `GET /telemetry/providers/{id}`.
#[instrument(skip_all, fields(provider_id = %id))]
#[utoipa::path(
    get,
    path = "/telemetry/providers/{id}",
    operation_id = "telemetry_provider_one",
    tag = "telemetry_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = ProviderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn one(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ProviderResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let organization_id = organization_of(&auth, &state).await;
    Ok(Json(response_of(&provider_of(&state, &organization_id, &id).await?)?))
}

/// `PATCH /telemetry/providers/{id}`: change a provider. Where what it ships
/// changes, the collectors of the servers that send to it are started again.
#[instrument(skip_all, fields(provider_id = %id))]
#[utoipa::path(
    patch,
    path = "/telemetry/providers/{id}",
    operation_id = "telemetry_provider_update",
    tag = "telemetry_provider",
    params(("id" = String, Path)),
    request_body = UpdateProviderRequest,
    responses((status = OK, body = ChangeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateProviderRequest>,
) -> Result<Json<ChangeResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let organization_id = organization_of(&auth, &state).await;
    let row = provider_of(&state, &organization_id, &id).await?;
    let saved_kind = kind_of(&row.kind)?;
    let saved_signals = signals_of(&row.signals)?;
    let kind = body.kind.unwrap_or(saved_kind);
    let signals = body.signals.unwrap_or_else(|| saved_signals.clone());
    check_signals(kind, &signals)?;
    if let Some(name) = &body.name {
        check_name(name)?;
    }
    // A key left out keeps the one saved; another kind brings its own settings.
    let settings_json = match (&body.settings, kind == saved_kind) {
        (Some(given), true) => {
            let mut merged = request_settings(given)?;
            for field in kind.key_fields() {
                let left_out = merged.get(field).is_none_or(|value| {
                    value.is_null() || value.as_str().is_some_and(str::is_empty)
                });
                let kept = row.settings.get(field);
                if let (true, Some(kept)) = (left_out, kept) {
                    merged[field] = kept.clone();
                }
            }
            merged
        }
        (Some(given), false) => request_settings(given)?,
        (None, true) => row.settings.clone(),
        (None, false) => {
            return Err(refused(
                "settings",
                format!("the settings of a {} provider are needed", kind.label()),
            ));
        }
    };
    let settings =
        Settings::parse(kind, &signals, &settings_json).map_err(|e| refused(e.field, e.reason))?;
    let sealed = telemetry::seal(&settings, key_of(&state)).map_err(internal)?;
    let sealed_json = sealed_of(kind, &settings_json, &sealed)?;
    let enabled = body.enabled.unwrap_or(row.enabled);
    let updated = telemetry_provider::ActiveModel {
        telemetry_provider_id: Set(id.clone()),
        name: Set(body.name.map_or_else(|| row.name.clone(), |name| name.trim().to_owned())),
        kind: Set(kind.as_str().to_owned()),
        signals: Set(json!(signals)),
        settings: Set(sealed_json.clone()),
        enabled: Set(enabled),
        ..Default::default()
    }
    .update(&state.db)
    .await?;
    let ships_changed = kind != saved_kind
        || signals != saved_signals
        || enabled != row.enabled
        || sealed_json != row.settings;
    let targets = if ships_changed {
        servers_sending_to(&state, &organization_id, &id).await?
    } else {
        Vec::new()
    };
    let reapplied = !targets.is_empty();
    let warning = reapply(&state, &targets, &organization_id).await;
    Ok(Json(ChangeResponse { provider: response_of(&updated)?, warning, reapplied }))
}

/// `DELETE /telemetry/providers/{id}`: forget a provider, with its keys. The
/// servers that sent to it send to the rest, or to none.
#[instrument(skip_all, fields(provider_id = %id))]
#[utoipa::path(
    delete,
    path = "/telemetry/providers/{id}",
    operation_id = "telemetry_provider_remove",
    tag = "telemetry_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = ChangeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ChangeResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    let organization_id = organization_of(&auth, &state).await;
    let row = provider_of(&state, &organization_id, &id).await?;
    let targets = servers_sending_to(&state, &organization_id, &id).await?;
    let provider = response_of(&row)?;
    telemetry_provider::Entity::delete_by_id(row.telemetry_provider_id.clone())
        .exec(&state.db)
        .await?;
    let mut failures = Vec::new();
    for server in &targets {
        let rest: Vec<String> = telemetry::selection_of(server.telemetry_provider_ids.as_ref())
            .into_iter()
            .filter(|chosen| chosen != &id)
            .collect();
        let rest = (!rest.is_empty()).then_some(rest);
        choose(&state, &server.server_id, rest).await?;
        if let Err(e) = reconcile(&state, server, &organization_id).await {
            failures.push(format!("{}: {e}", server.name));
        }
    }
    let warning = (!failures.is_empty())
        .then(|| format!("the collector could not be applied on {}", failures.join("; ")));
    Ok(Json(ChangeResponse { provider, warning, reapplied: !targets.is_empty() }))
}

/// `GET /telemetry/providers/servers`: every server of the organization and
/// how its collector is.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/telemetry/providers/servers",
    operation_id = "telemetry_provider_server_status",
    tag = "telemetry_provider",
    responses((status = OK, body = Vec<ServerStatus>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn server_status(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<ServerStatus>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let organization_id = organization_of(&auth, &state).await;
    let servers = find_servers_by_organization(&state.db, &organization_id)
        .await?
        .into_iter()
        .filter(|server| auth.can_access_server(&server.server_id))
        .collect::<Vec<_>>();
    let mut statuses = Vec::new();
    for server in &servers {
        statuses.push(status_of(&state, server).await);
    }
    Ok(Json(statuses))
}

/// `POST /telemetry/providers/test`: ask a backend whether it takes what
/// would be sent to it, before the provider is saved. A test sends a real
/// point, or a real log line, to the backend.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/telemetry/providers/test",
    operation_id = "telemetry_provider_test",
    tag = "telemetry_provider",
    request_body = TestProviderRequest,
    responses((status = OK, body = TestResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test(
    auth: AuthUser,
    Json(body): Json<TestProviderRequest>,
) -> Result<Json<TestResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    check_signals(body.kind, &body.signals)?;
    let given = request_settings(&body.settings)?;
    let settings = Settings::parse(body.kind, &body.signals, &given)
        .map_err(|e| refused(e.field, e.reason))?;
    probe(&body.kind, &body.signals, &settings).await
}

/// `POST /telemetry/providers/{id}/test`: the same, from what is saved.
#[instrument(skip_all, fields(provider_id = %id))]
#[utoipa::path(
    post,
    path = "/telemetry/providers/{id}/test",
    operation_id = "telemetry_provider_test_saved",
    tag = "telemetry_provider",
    params(("id" = String, Path)),
    request_body = TestSavedRequest,
    responses((status = OK, body = TestResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_saved(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<TestSavedRequest>>,
) -> Result<Json<TestResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let organization_id = organization_of(&auth, &state).await;
    let row = provider_of(&state, &organization_id, &id).await?;
    let kind = kind_of(&row.kind)?;
    let signals = match body.and_then(|body| body.0.signals) {
        Some(signals) => signals,
        None => signals_of(&row.signals)?,
    };
    check_signals(kind, &signals)?;
    let sealed = Settings::parse(kind, &signals, &row.settings)
        .map_err(|e| internal(format!("the saved settings are not valid: {e}")))?;
    let opened = telemetry::open(&sealed, key_of(&state)).map_err(internal)?;
    probe(&kind, &signals, &opened).await
}

/// `PUT /servers/{id}/telemetry`: choose the providers the server sends to,
/// and run its collector from them.
///
/// The choice is saved first; where the server then cannot be reached, or
/// the collector cannot run, the answer says so.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    put,
    path = "/servers/{id}/telemetry",
    operation_id = "telemetry_provider_deploy",
    tag = "telemetry_provider",
    params(("id" = String, Path)),
    request_body = DeployRequest,
    responses((status = OK, body = ServerStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DeployRequest>,
) -> Result<Json<ServerStatus>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let organization_id = organization_of(&auth, &state).await;
    let server = target_server(&state, &organization_id, &id).await?;
    if body.provider_ids.is_empty() {
        return Err(refused(
            "provider_ids",
            "name at least one provider; to send to none, remove the collector".to_owned(),
        ));
    }
    let known = providers_of(&state, &organization_id).await?;
    for chosen in &body.provider_ids {
        let Some(provider) = known.iter().find(|row| &row.telemetry_provider_id == chosen) else {
            return Err(ApiError::NotFound(format!("telemetry provider {chosen} not found")));
        };
        if !provider.enabled {
            return Err(refused(
                "provider_ids",
                format!("provider \"{}\" is disabled, and ships nothing", provider.name),
            ));
        }
    }
    choose(&state, &server.server_id, Some(body.provider_ids.clone())).await?;
    let server = find_server_by_id(&state.db, &server.server_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    reconcile(&state, &server, &organization_id).await.map_err(|e| {
        ApiError::Upstream(format!(
            "the choice is saved, but the telemetry collector does not run on the server: {e}"
        ))
    })?;
    let mut response = status_of(&state, &server).await;
    response.message = Some(
        "The telemetry collector of the server was started from the providers chosen".to_owned(),
    );
    Ok(Json(response))
}

/// `DELETE /servers/{id}/telemetry`: stop sending from a server: its
/// collector is removed, and its choice forgotten.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    delete,
    path = "/servers/{id}/telemetry",
    operation_id = "telemetry_provider_remove_on_server",
    tag = "telemetry_provider",
    params(("id" = String, Path)),
    responses((status = OK, body = ServerStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_on_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ServerStatus>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    let organization_id = organization_of(&auth, &state).await;
    let server = target_server(&state, &organization_id, &id).await?;
    choose(&state, &server.server_id, None).await?;
    let server = find_server_by_id(&state.db, &server.server_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    reconcile(&state, &server, &organization_id).await.map_err(|e| {
        ApiError::Upstream(format!(
            "the telemetry collector could not be removed from the server: {e}"
        ))
    })?;
    let mut response = status_of(&state, &server).await;
    response.message = Some(
        "The telemetry collector was removed from the server, and its choice forgotten".to_owned(),
    );
    Ok(Json(response))
}

/// The seconds and the nanoseconds of now, as OTLP and the backends write
/// them.
fn now() -> (i64, i64) {
    let now = chrono::Utc::now();
    (now.timestamp(), now.timestamp_nanos_opt().unwrap_or_default())
}

/// Send one request of a connection test, and answer the status.
async fn send(
    client: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    headers: &[(&'static str, String)],
    body: Option<(&'static str, String)>,
) -> Result<u16, ApiError> {
    let mut request = client.request(method, url);
    for (name, value) in headers {
        request = request.header(*name, value);
    }
    if let Some((content_type, body)) = body {
        request = request.header(reqwest::header::CONTENT_TYPE, content_type).body(body);
    }
    match request.send().await {
        Ok(response) => Ok(response.status().as_u16()),
        Err(e) => Err(ApiError::Upstream(format!(
            "the connection test failed: could not reach {url}: {e}"
        ))),
    }
}

/// Whether a status is one an endpoint answers to a test it took.
fn took(status: u16, what: &str) -> Result<String, String> {
    if (200..300).contains(&status) {
        Ok(format!("{what} took the test"))
    } else {
        Err(format!("{what} answered {status}"))
    }
}

/// Percent-encode what goes into a query string.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The base of an address: what stands before its path, without the slash.
fn base(endpoint: &str) -> &str {
    endpoint.trim_end_matches('/')
}

/// The `Authorization` header of basic auth.
fn basic(user: &str, password: &str) -> String {
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
    )
}

/// The headers a bearer token goes with.
fn bearer(api_key: Option<&str>) -> Vec<(&'static str, String)> {
    api_key.map_or_else(Vec::new, |key| vec![("Authorization", format!("Bearer {key}"))])
}

/// Ask the backend whether it takes what would be sent to it.
async fn probe(
    kind: &Kind,
    signals: &[Signal],
    settings: &Settings,
) -> Result<Json<TestResponse>, ApiError> {
    // The CloudWatch Logs API answers a request signed with Signature V4
    // alone, which the panel does not make for it yet.
    if *kind == Kind::AwsCloudwatch {
        return Err(ApiError::NotImplemented(
            "the connection of an AWS CloudWatch provider cannot be tested from the panel yet: the \\
             CloudWatch Logs API takes a signed request alone. The collector itself ships to it"
                .to_owned(),
        ));
    }
    let client = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(internal)?;
    let (secs, nanos) = now();
    let json = "application/json";
    let outcome = match settings {
        Settings::Otlp(s) => {
            let taken = "the OTLP/HTTP endpoint took the test";
            let outcome = if signals.contains(&Signal::Metrics) {
                let body = format!(
                    "{{\"resourceMetrics\":[{{\"resource\":{{\"attributes\":[]}},\"scopeMetrics\":[{{\"scope\":{{\"name\":\"oxploy\"}},\"metrics\":[{{\"name\":\"oxploy.test\",\"gauge\":{{\"dataPoints\":[{{\"timeUnixNano\":\"{nanos}\",\"asDouble\":1}}]}}}}]}}]}}]}}"
                );
                let status = send(
                    &client,
                    reqwest::Method::POST,
                    &format!("{}/v1/metrics", base(&s.endpoint)),
                    &bearer(s.api_key.as_deref()),
                    Some((json, body)),
                )
                .await?;
                took(status, "the OTLP/HTTP metrics endpoint")
            } else {
                Ok(String::from(taken))
            };
            if signals.contains(&Signal::Logs) {
                let body = format!(
                    "{{\"resourceLogs\":[{{\"resource\":{{\"attributes\":[]}},\"scopeLogs\":[{{\"scope\":{{\"name\":\"oxploy\"}},\"logRecords\":[{{\"timeUnixNano\":\"{nanos}\",\"severityNumber\":9,\"severityText\":\"INFO\",\"body\":{{\"stringValue\":\"oxploy-connection-test\"}}}}]}}]}}]}}"
                );
                let status = send(
                    &client,
                    reqwest::Method::POST,
                    &format!("{}/v1/logs", base(&s.endpoint)),
                    &bearer(s.api_key.as_deref()),
                    Some((json, body)),
                )
                .await?;
                took(status, "the OTLP/HTTP logs endpoint")
            } else {
                outcome
            }
        }
        Settings::Loki(s) => {
            let body = format!(
                "{{\"streams\":[{{\"stream\":{{\"oxploy_test\":\"true\"}},\"values\":[[\"{nanos}\",\"oxploy-connection-test\"]]}}]}}"
            );
            let mut headers = Vec::new();
            if let Some(key) = s.api_key.as_deref().filter(|key| !key.is_empty()) {
                let credentials = basic(s.username.as_deref().unwrap_or_default(), key);
                headers.push(("Authorization", credentials));
            }
            if let Some(tenant) = s.tenant_id.as_deref().filter(|tenant| !tenant.is_empty()) {
                headers.push(("X-Scope-OrgID", tenant.to_owned()));
            }
            let status = send(
                &client,
                reqwest::Method::POST,
                &format!("{}/loki/api/v1/push", base(&s.endpoint)),
                &headers,
                Some((json, body)),
            )
            .await?;
            took(status, "Loki")
        }
        Settings::PrometheusRemoteWrite(s) => {
            let mut headers = Vec::new();
            if let Some(key) = s.api_key.as_deref().filter(|key| !key.is_empty()) {
                let authorization = match s.username.as_deref().filter(|user| !user.is_empty()) {
                    Some(user) => basic(user, key),
                    None => format!("Bearer {key}"),
                };
                headers.push(("Authorization", authorization));
            }
            if let Some(tenant) = s.tenant_id.as_deref().filter(|tenant| !tenant.is_empty()) {
                headers.push(("X-Scope-OrgID", tenant.to_owned()));
            }
            headers.push(("X-Prometheus-Remote-Write-Version", "0.1.0".to_owned()));
            // Remote write needs snappy protobuf, so the empty test body gets
            // a 400 once the address, the path and the credentials pass.
            let status = send(
                &client,
                reqwest::Method::POST,
                &s.endpoint,
                &headers,
                Some(("application/x-protobuf", String::new())),
            )
            .await?;
            if (200..300).contains(&status) || status == 400 {
                Ok("the remote write endpoint took the test".to_owned())
            } else {
                Err(format!("the remote write endpoint answered {status}"))
            }
        }
        Settings::NewRelic(s) => {
            let host = if s.region.as_deref() == Some("eu") {
                "metric-api.eu.newrelic.com"
            } else {
                "metric-api.newrelic.com"
            };
            let body = format!(
                "[{{\"metrics\":[{{\"name\":\"oxploy.test\",\"type\":\"gauge\",\"value\":1,\"timestamp\":{secs},\"attributes\":{{\"oxploy_test\":\"true\"}}}}]}}]"
            );
            let status = send(
                &client,
                reqwest::Method::POST,
                &format!("https://{host}/metric/v1"),
                &[("Api-Key", s.license_key.clone())],
                Some((json, body)),
            )
            .await?;
            took(status, "New Relic")
        }
        Settings::Influxdb(s) => {
            let body = format!("oxploy_test,oxploy_test=true value=1 {secs}");
            let status = send(
                &client,
                reqwest::Method::POST,
                &format!(
                    "{}/api/v2/write?org={}&bucket={}&precision=s",
                    base(&s.endpoint),
                    encode(&s.org),
                    encode(&s.bucket)
                ),
                &[("Authorization", format!("Token {}", s.api_key))],
                Some(("text/plain; charset=utf-8", body)),
            )
            .await?;
            took(status, "InfluxDB")
        }
        Settings::Datadog(s) => {
            let site = s.site.clone().unwrap_or_else(|| "datadoghq.com".to_owned());
            let status = send(
                &client,
                reqwest::Method::GET,
                &format!("https://api.{site}/api/v1/validate"),
                &[("DD-API-KEY", s.api_key.clone())],
                None,
            )
            .await?;
            took(status, "Datadog")
        }
        // Refused before anything is sent; here for the match to be whole.
        Settings::AwsCloudwatch(_) => Err("AWS CloudWatch cannot be tested".to_owned()),
        Settings::SplunkHec(s) => {
            let authorization = ("Authorization", format!("Splunk {}", s.api_key));
            let outcome = if signals.contains(&Signal::Logs) {
                let status = send(
                    &client,
                    reqwest::Method::GET,
                    &format!("{}/services/collector/health", base(&s.endpoint)),
                    std::slice::from_ref(&authorization),
                    None,
                )
                .await?;
                took(status, "Splunk HEC")
            } else {
                Ok(String::from("Splunk HEC took the test"))
            };
            if signals.contains(&Signal::Metrics) {
                let index = s.metrics_index.as_deref().unwrap_or_default();
                let body = format!(
                    "{{\"time\":{secs},\"event\":\"metric\",\"source\":\"oxploy\",\"index\":\"{index}\",\"fields\":{{\"metric_name\":\"oxploy.test\",\"_value\":1}}}}"
                );
                let status = send(
                    &client,
                    reqwest::Method::POST,
                    &format!("{}/services/collector", base(&s.endpoint)),
                    &[authorization],
                    Some((json, body)),
                )
                .await?;
                took(status, "the metrics index of Splunk HEC")
            } else {
                outcome
            }
        }
        Settings::Elasticsearch(s) => {
            let mut headers = Vec::new();
            let user = s.username.as_deref().filter(|user| !user.is_empty());
            if let Some(key) = s.api_key.as_deref().filter(|key| !key.is_empty()) {
                let authorization = match user {
                    Some(user) => basic(user, key),
                    None => format!("ApiKey {key}"),
                };
                headers.push(("Authorization", authorization));
            }
            let status =
                send(&client, reqwest::Method::GET, base(&s.endpoint), &headers, None).await?;
            took(status, "Elasticsearch")
        }
        Settings::Betterstack(s) => {
            let host = s.endpoint.as_deref().filter(|host| !host.is_empty()).map_or_else(
                || "telemetry.betterstack.com".to_owned(),
                |host| base(host.trim_start_matches("https://")).to_owned(),
            );
            let authorization = ("Authorization", format!("Bearer {}", s.api_key));
            let outcome = if signals.contains(&Signal::Logs) {
                let status = send(
                    &client,
                    reqwest::Method::POST,
                    &format!("https://{host}/"),
                    std::slice::from_ref(&authorization),
                    Some((
                        json,
                        "{\"message\":\"oxploy-connection-test\",\"oxploy_test\":true}".to_owned(),
                    )),
                )
                .await?;
                took(status, "Better Stack")
            } else {
                Ok(String::from("Better Stack took the test"))
            };
            if signals.contains(&Signal::Metrics) {
                let status = send(
                    &client,
                    reqwest::Method::POST,
                    &format!("https://{host}/metrics"),
                    &[authorization],
                    Some((json, "[{\"name\":\"oxploy_test\",\"gauge\":{\"value\":1}}]".to_owned())),
                )
                .await?;
                took(status, "the metrics endpoint of Better Stack")
            } else {
                outcome
            }
        }
    };
    let message = outcome
        .map_err(|reason| ApiError::Upstream(format!("the connection test failed: {reason}")))?;
    Ok(Json(TestResponse { success: true, message }))
}
