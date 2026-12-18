//! The log drain of a server (OBS-014, OBS-015, OBS-016, OBS-017; P12.S04).
//!
//! A server sends what the containers that opted in write to Axiom, New
//! Relic, CloudWatch, or wherever a custom Fluent Bit config sends it: a
//! Fluent Bit container Oxploy manages on the server
//! ([`oxploy_infra::server::log_drain`]).
//!
//! The settings are saved on the row of the server with their keys encrypted
//! under `OXPLOY_DATA_KEY`. A request never sees a key back: the answer says
//! whether there is one, and a request that leaves a key out keeps the one
//! saved. A resource opts in with the label
//! [`oxploy_infra::server::log_drain::RESOURCE_LABEL`] set to `true`.

use axum::Json;
use axum::extract::{Path, Query, State};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::server;
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::error::InfraError;
use oxploy_infra::server::ServerContext;
use oxploy_infra::server::is_local_server_id;
use oxploy_infra::server::log_drain::{self, DrainContainer, Kind, LogDrain};
use sea_orm::{ActiveModelTrait, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// The fields that hold a key, by the part of the settings they are in. A
/// request that leaves one out keeps the one saved.
const KEY_FIELDS: [(&str, &str); 4] = [
    ("axiom", "api_key"),
    ("newrelic", "license_key"),
    ("cloudwatch", "access_key_id"),
    ("cloudwatch", "secret_access_key"),
];

/// The parts of the settings a kind is saved with, by the name of the kind
/// as the request spells it.
const PARTS: [&str; 4] = ["axiom", "newrelic", "cloudwatch", "custom"];

/// The Axiom settings as an answer shows them: the key is whether there is
/// one, never its value.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LogDrainAxiomView {
    /// Whether an API token is saved.
    pub api_key: bool,
    /// Name of the dataset.
    pub dataset: String,
    /// Where the Axiom API is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

/// The New Relic settings as an answer shows them.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LogDrainNewRelicView {
    /// Whether a license key is saved.
    pub license_key: bool,
    /// The Logs API.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_uri: Option<String>,
}

/// The CloudWatch settings as an answer shows them.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LogDrainCloudwatchView {
    /// Whether an access key id is saved.
    pub access_key_id: bool,
    /// Whether a secret access key is saved.
    pub secret_access_key: bool,
    /// The region the group is in.
    pub region: String,
    /// Name of the log group.
    pub group: String,
    /// What the log streams are named from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_prefix: Option<String>,
    /// Another endpoint for the CloudWatch Logs API.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
}

/// A custom Fluent Bit config as an answer shows it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LogDrainCustomView {
    /// The classic config.
    pub config: String,
    /// The parsers file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parsers: Option<String>,
}

/// The settings of a drain as an answer shows them.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LogDrainSettingsResponse {
    /// Which drain it is.
    pub kind: Kind,
    /// The Axiom settings, where saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axiom: Option<LogDrainAxiomView>,
    /// The New Relic settings, where saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub newrelic: Option<LogDrainNewRelicView>,
    /// The CloudWatch settings, where saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cloudwatch: Option<LogDrainCloudwatchView>,
    /// The custom config, where saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<LogDrainCustomView>,
}

/// Axiom settings of a request to save a drain. The key may be left out to
/// keep the one saved.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveLogDrainAxiom {
    /// The API token; left out or empty keeps the one saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Name of the dataset.
    pub dataset: String,
    /// Where the Axiom API is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

/// New Relic settings of a request to save a drain. The key may be left out
/// to keep the one saved.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveLogDrainNewRelic {
    /// The license key; left out or empty keeps the one saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license_key: Option<String>,
    /// The Logs API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_uri: Option<String>,
}

/// CloudWatch settings of a request to save a drain. The keys may be left
/// out to keep the saved ones.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveLogDrainCloudwatch {
    /// Access key id; left out or empty keeps the one saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_key_id: Option<String>,
    /// Secret access key; left out or empty keeps the one saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_access_key: Option<String>,
    /// The region the group is in.
    pub region: String,
    /// Name of the log group.
    pub group: String,
    /// What the log streams are named from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_prefix: Option<String>,
    /// Another endpoint for the CloudWatch Logs API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
}

/// Custom Fluent Bit config of a request to save a drain.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveLogDrainCustom {
    /// The classic config.
    pub config: String,
    /// The parsers file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parsers: Option<String>,
}

/// Request body of `PUT /servers/{id}/log-drain`.
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveLogDrainRequest {
    /// Which drain it is.
    pub kind: Kind,
    /// The Axiom settings, where the kind is `axiom`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axiom: Option<SaveLogDrainAxiom>,
    /// The New Relic settings, where the kind is `newrelic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newrelic: Option<SaveLogDrainNewRelic>,
    /// The CloudWatch settings, where the kind is `cloudwatch`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloudwatch: Option<SaveLogDrainCloudwatch>,
    /// The custom config, where the kind is `custom`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<SaveLogDrainCustom>,
}

/// The log drain of a server, and what a request did to it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct LogDrainStatus {
    /// The server.
    pub server_id: String,
    /// Which drain the server is saved to send to.
    pub kind: Kind,
    /// The settings as saved, with each key replaced by whether there is
    /// one; `None` where none are saved.
    pub settings: Option<LogDrainSettingsResponse>,
    /// The drain container as last read: `None` where there is none, or
    /// where the server could not be reached to read it.
    pub container: Option<DrainContainer>,
    /// The label a service of a compose file opts in with, set to `true`.
    pub resource_label: &'static str,
    /// What did not go as asked.
    pub warning: Option<String>,
    /// What a request did.
    pub message: Option<String>,
}

/// The query of `DELETE /servers/{id}/log-drain`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct RemoveQuery {
    /// Has to be `true`: the drain is removed from the server, and its
    /// settings, with their keys, are forgotten.
    pub confirm: Option<bool>,
}

fn refused(field: &str, reason: String) -> ApiError {
    crate::routers::field_validation_error(field, reason)
}

/// The server of a log drain request: its settings live on its row.
async fn server_of(state: &AppState, id: &str) -> Result<server::Model, ApiError> {
    if is_local_server_id(Some(id)) {
        return Err(refused(
            "server_id",
            "the settings of a log drain are saved on the row of a remote server: the local host \
             has none"
                .to_owned(),
        ));
    }
    find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))
}

/// The settings saved on the row of `server`, still sealed.
fn saved_of(server: &server::Model) -> Option<LogDrain> {
    server.log_drain.clone().and_then(|saved| serde_json::from_value(saved).ok())
}

/// The settings a request carries for the kind it names, with every key it
/// leaves out taken from what is saved. The settings of another kind are not
/// kept: a saved drain holds one kind.
fn settings_of(
    body: serde_json::Value,
    saved: Option<&serde_json::Value>,
) -> Result<LogDrain, ApiError> {
    let mut merged = body;
    let kind =
        merged.get("kind").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
    if PARTS.contains(&kind.as_str()) {
        let kind = kind.as_str();
        let Some(part) = merged.get_mut(kind).and_then(serde_json::Value::as_object_mut) else {
            return Err(refused("kind", format!("the settings of the {kind} drain are needed")));
        };
        for (in_part, key) in KEY_FIELDS {
            if in_part != kind {
                continue;
            }
            let left_out = part
                .get(key)
                .is_none_or(|value| value.is_null() || value.as_str().is_some_and(str::is_empty));
            let kept = saved.and_then(|saved| saved.get(in_part)).and_then(|part| part.get(key));
            if let (true, Some(kept)) = (left_out, kept) {
                part.insert(key.to_owned(), kept.clone());
            }
        }
    }
    let mut drain: LogDrain = serde_json::from_value(merged)
        .map_err(|e| refused("kind", format!("the body is not a log drain: {e}")))?;
    // A saved drain holds the settings of its kind alone.
    if drain.kind != Kind::Axiom {
        drain.axiom = None;
    }
    if drain.kind != Kind::NewRelic {
        drain.newrelic = None;
    }
    if drain.kind != Kind::Cloudwatch {
        drain.cloudwatch = None;
    }
    if drain.kind != Kind::Custom {
        drain.custom = None;
    }
    Ok(drain)
}

/// The settings as a request sees them: each key replaced by whether there
/// is one. A custom config is shown, to be edited.
fn view(drain: &LogDrain) -> LogDrainSettingsResponse {
    LogDrainSettingsResponse {
        kind: drain.kind,
        axiom: drain.axiom.as_ref().map(|axiom| LogDrainAxiomView {
            api_key: !axiom.api_key.is_empty(),
            dataset: axiom.dataset.clone(),
            domain: axiom.domain.clone(),
        }),
        newrelic: drain.newrelic.as_ref().map(|newrelic| LogDrainNewRelicView {
            license_key: !newrelic.license_key.is_empty(),
            base_uri: newrelic.base_uri.clone(),
        }),
        cloudwatch: drain.cloudwatch.as_ref().map(|cloudwatch| LogDrainCloudwatchView {
            access_key_id: !cloudwatch.access_key_id.is_empty(),
            secret_access_key: !cloudwatch.secret_access_key.is_empty(),
            region: cloudwatch.region.clone(),
            group: cloudwatch.group.clone(),
            stream_prefix: cloudwatch.stream_prefix.clone(),
            endpoint: cloudwatch.endpoint.clone(),
        }),
        custom: drain.custom.as_ref().map(|custom| LogDrainCustomView {
            config: custom.config.clone(),
            parsers: custom.parsers.clone(),
        }),
    }
}

/// What `GET /servers/{id}/log-drain` answers: the settings as saved and the
/// drain container as it is. A server that cannot be reached is said in
/// `warning` and is not an error.
async fn status_of(state: &AppState, server: &server::Model) -> LogDrainStatus {
    let mut warning = None;
    let mut settings = None;
    let mut kind = Kind::None;
    if let Some(sealed) = saved_of(server) {
        kind = sealed.kind;
        let opened = log_drain::open(&sealed, state.encryption_key.as_deref().map(Vec::as_slice));
        match opened {
            Ok(opened) => settings = Some(view(&opened)),
            Err(e) => {
                settings = Some(view(&sealed));
                warning = Some(format!("the keys of the log drain cannot be read: {e}"));
            }
        }
    }
    let container = match state.resolve_server(Some(&server.server_id)).await {
        Ok(ctx) => {
            let read = log_drain::status(&ctx).await;
            ctx.close().await;
            read.map_err(|e| e.to_string())
        }
        Err(e) => Err(format!("the server could not be reached to read its log drain: {e}")),
    };
    let container = match container {
        Ok(found) => found,
        Err(e) => {
            warn(&mut warning, format!("the log drain of the server could not be read: {e}"));
            None
        }
    };
    LogDrainStatus {
        server_id: server.server_id.clone(),
        kind,
        settings,
        container,
        resource_label: log_drain::RESOURCE_LABEL,
        warning,
        message: None,
    }
}

/// Add `text` to what did not go as asked.
fn warn(warning: &mut Option<String>, text: String) {
    *warning = Some(match warning.take() {
        Some(kept) => format!("{kept}; {text}"),
        None => text,
    });
}

/// Reach `server` and do to the drain on it what `what` does, through the
/// [`ServerContext`] of the server, which is closed after, whatever came of
/// it.
async fn on_server<T>(
    state: &AppState,
    server: &server::Model,
    what: impl AsyncFnOnce(&ServerContext) -> Result<T, InfraError>,
) -> Result<T, String> {
    let ctx = state
        .resolve_server(Some(&server.server_id))
        .await
        .map_err(|e| format!("the server could not be reached: {e}"))?;
    let outcome = what(&ctx).await;
    ctx.close().await;
    outcome.map_err(|e| e.to_string())
}

/// Keep `drain` sealed on the row of `server`, or none for `None`.
async fn keep(state: &AppState, server_id: &str, drain: Option<&LogDrain>) -> Result<(), ApiError> {
    let sealed = match drain {
        Some(drain) => {
            let sealed = log_drain::seal(drain, state.encryption_key.as_deref().map(Vec::as_slice))
                .map_err(|e| ApiError::Internal(e.to_string()))?;
            Some(serde_json::to_value(&sealed).map_err(|e| ApiError::Internal(e.to_string()))?)
        }
        None => None,
    };
    server::ActiveModel {
        server_id: Set(server_id.to_owned()),
        log_drain: Set(sealed),
        ..Default::default()
    }
    .update(&state.db)
    .await?;
    Ok(())
}

/// `GET /servers/{id}/log-drain`: the settings of the drain of a server and
/// how its container is.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/log-drain",
    operation_id = "log_drain_status",
    tag = "log_drain",
    params(("id" = String, Path)),
    responses((status = OK, body = LogDrainStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn status(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<LogDrainStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    Ok(Json(status_of(&state, &server).await))
}

/// `PUT /servers/{id}/log-drain`: save the settings of the drain and run it
/// from them; `kind` `none` saves no drain and removes the container.
///
/// The settings are saved first; where the server then cannot be reached, or
/// the container cannot run, the answer says so in `warning`.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    put,
    path = "/servers/{id}/log-drain",
    operation_id = "log_drain_save",
    tag = "log_drain",
    params(("id" = String, Path)),
    request_body = SaveLogDrainRequest,
    responses((status = OK, body = LogDrainStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SaveLogDrainRequest>,
) -> Result<Json<LogDrainStatus>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let body = serde_json::to_value(&body)
        .map_err(|e| ApiError::Internal(format!("the log drain could not be read: {e}")))?;
    let drain = settings_of(body, server.log_drain.as_ref())?;
    if let Err(e) = drain.check() {
        return Err(refused(e.field, e.reason));
    }
    keep(&state, &server.server_id, drain.kind.runs_container().then_some(&drain)).await?;
    let server = find_server_by_id(&state.db, &server.server_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {} not found", server.server_id)))?;
    if drain.kind == Kind::None {
        on_server(&state, &server, async |ctx| log_drain::stop(ctx).await).await.map_err(|e| {
            ApiError::Upstream(format!(
                "no log drain is saved, but the one on the server could not be removed: {e}"
            ))
        })?;
        let mut response = status_of(&state, &server).await;
        response.message =
            Some("No log drain is saved, and the one on the server is removed".to_owned());
        return Ok(Json(response));
    }

    let name = server.name.clone();
    let started =
        on_server(&state, &server, async |ctx| log_drain::start(ctx, &name, &drain).await).await;
    let mut response = status_of(&state, &server).await;
    match started {
        Ok(log_drain::Started::Created) => {
            response.message = Some("The log drain was started on the server".to_owned());
        }
        Ok(log_drain::Started::Replaced) => {
            response.message =
                Some("The log drain on the server was replaced with the saved settings".to_owned());
        }
        Err(e) => warn(
            &mut response.warning,
            format!("the settings are saved, but the log drain does not run on the server: {e}"),
        ),
    }
    Ok(Json(response))
}

/// `DELETE /servers/{id}/log-drain`: remove the drain from the server, then
/// forget its settings, with their keys.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    delete,
    path = "/servers/{id}/log-drain",
    operation_id = "log_drain_remove",
    tag = "log_drain",
    params(("id" = String, Path), RemoveQuery),
    responses((status = OK, body = LogDrainStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(params): Query<RemoveQuery>,
) -> Result<Json<LogDrainStatus>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    if params.confirm != Some(true) {
        return Err(refused(
            "confirm",
            "must be true: the log drain is removed from the server, and its keys are forgotten"
                .to_owned(),
        ));
    }
    let server = server_of(&state, &id).await?;
    let stopped =
        on_server(&state, &server, async |ctx| log_drain::stop(ctx).await).await.map_err(|e| {
            ApiError::Upstream(format!("the log drain could not be removed from the server: {e}"))
        })?;
    keep(&state, &server.server_id, None).await?;
    let server = find_server_by_id(&state.db, &server.server_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {} not found", server.server_id)))?;
    let mut response = status_of(&state, &server).await;
    response.message = Some(match stopped {
        log_drain::Stopped::Removed => {
            "The log drain was removed from the server, and its settings forgotten".to_owned()
        }
        log_drain::Stopped::None => {
            "There was no log drain on the server; its settings are forgotten".to_owned()
        }
    });
    Ok(Json(response))
}
