//! Outbound agent transport endpoints (P21.S01, MSH-001/002).
//!
//! The agent of a server dials this panel and holds the connection open
//! (WebSocket, authenticated with the token of its server); exec, file and
//! Docker frames then travel down it (see oxploy-infra agent_transport).
//! Onboarding keys are single-use: the agent enrolls with one and receives
//! the long-lived token of its server in answer, once. A rotated or revoked
//! token drops the live connection at once, so a revoked agent cannot
//! reconnect (the connect gate reads the token hash on every dial).

use axum::Json;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header::AUTHORIZATION};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use oxploy_domain::mesh::{
    AgentFrame, CredentialState, ONBOARDING_KEY_TTL_SECS, TRANSPORT_PROTOCOL_VERSION,
    TransportKind, credential_state,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{agent_onboarding_key, server};
use oxploy_infra::db::services::core::{find_server_by_id, generate_id};
use oxploy_infra::server::agent_transport::{AgentHub, note_connected};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

fn refused(field: &str, reason: String) -> ApiError {
    crate::routers::field_validation_error(field, reason)
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Bearer credentials of a header value, scheme matched case-insensitively.
fn bearer_credentials(authorization: Option<&str>) -> Option<&str> {
    let mut parts = authorization?.splitn(2, ' ');
    let scheme = parts.next()?;
    let token = parts.next()?.trim();
    if scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() { Some(token) } else { None }
}

fn presented_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| bearer_credentials(Some(value)))
}

/// The server a transport request names, or the 422/404 the caller gets.
async fn server_of(state: &AppState, id: &str) -> Result<server::Model, ApiError> {
    if oxploy_infra::server::is_local_server_id(Some(id)) {
        return Err(refused(
            "server_id",
            "the agent transport is for a remote server: the local host is reached directly"
                .to_owned(),
        ));
    }
    find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))
}

/// Query of the agent connect endpoint.
#[derive(Debug, Deserialize)]
pub struct ConnectQuery {
    /// The server the agent runs for.
    pub server_id: String,
}

/// What a transport status answer says.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct TransportStatus {
    /// The server.
    pub server_id: String,
    /// ssh or agent.
    pub transport: String,
    /// Whether an agent is connected right now.
    pub connected: bool,
    /// When the current connection was made, seconds since the epoch.
    pub connected_at: Option<i64>,
    /// Transport protocol version this panel speaks.
    pub protocol_version: u16,
}

fn transport_status(server_row: &server::Model) -> TransportStatus {
    let hub = AgentHub::shared();
    TransportStatus {
        server_id: server_row.server_id.clone(),
        transport: TransportKind::parse(&server_row.transport).as_str().to_owned(),
        connected: hub.is_connected(&server_row.server_id),
        connected_at: hub.connected_at(&server_row.server_id).or(server_row.transport_connected_at),
        protocol_version: TRANSPORT_PROTOCOL_VERSION,
    }
}

/// Request body of POST /servers/{id}/transport.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SetTransportRequest {
    /// ssh or agent.
    pub transport: String,
}

/// POST /servers/{id}/transport: choose how this panel reaches the server.
///
/// Switching to agent while its agent is not connected is allowed (the
/// agent enrolls, then connects); operations fail loudly until it does.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/transport",
    operation_id = "mesh_set_transport",
    tag = "mesh",
    params(("id" = String, Path)),
    request_body = SetTransportRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_transport(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetTransportRequest>,
) -> Result<Json<TransportStatus>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let kind = match body.transport.trim().to_ascii_lowercase().as_str() {
        "ssh" => TransportKind::Ssh,
        "agent" => TransportKind::Agent,
        other => {
            return Err(refused("transport", format!("transport must be ssh or agent: {other:?}")));
        }
    };
    let server_row = server_of(&state, &id).await?;
    let mut active: server::ActiveModel = server_row.into();
    active.transport = Set(kind.as_str().to_owned());
    active.updated_at = Set(chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.fZ").to_string());
    let updated = active.update(&state.db).await?;
    if kind == TransportKind::Ssh {
        // Leaving the agent behind: drop its live connection so nothing
        // keeps talking over a transport the panel no longer uses.
        AgentHub::shared().unregister(&id);
    }
    Ok(Json(transport_status(&updated)))
}

/// GET /servers/{id}/transport: transport kind and live connection state.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/transport",
    operation_id = "mesh_transport_status",
    tag = "mesh",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn status(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TransportStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server_row = server_of(&state, &id).await?;
    Ok(Json(transport_status(&server_row)))
}

/// Request body of POST /servers/{id}/agent/onboarding-key.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct OnboardingKeyRequest {
    /// Lifetime in seconds, 60 to 86400. None is one hour.
    pub ttl_secs: Option<i64>,
}

/// Answer of an onboarding key issue: the key exists here once.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct OnboardingKeyIssued {
    /// The server the key enrolls (null: any one server, named at enroll).
    pub server_id: Option<String>,
    /// The single-use key. Shown once, stored only as its hash.
    pub key: String,
    /// When it stops working, seconds since the epoch.
    pub expires_at: i64,
}

/// POST /servers/{id}/agent/onboarding-key: make a single-use key the agent
/// of this server enrolls with. The key is answered once.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/agent/onboarding-key",
    operation_id = "mesh_agent_onboarding_key",
    tag = "mesh",
    params(("id" = String, Path)),
    request_body = OnboardingKeyRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn issue_onboarding_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<OnboardingKeyRequest>,
) -> Result<Json<OnboardingKeyIssued>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server_row = server_of(&state, &id).await?;
    let ttl = body.ttl_secs.unwrap_or(ONBOARDING_KEY_TTL_SECS);
    if !(60..=86_400).contains(&ttl) {
        return Err(refused("ttl_secs", format!("ttl_secs must be from 60 to 86400: {ttl}")));
    }
    let key = oxploy_auth::generate_api_key("oak")
        .map_err(|e| ApiError::Internal(format!("the onboarding key could not be made: {e}")))?;
    let expires_at = now() + ttl;
    let row = agent_onboarding_key::ActiveModel {
        id: Set(generate_id()),
        server_id: Set(Some(server_row.server_id.clone())),
        token_hash: Set(oxploy_auth::hash_api_key(&key)),
        expires_at: Set(expires_at),
        used_at: Set(None),
        created_at: Set(now()),
    };
    row.insert(&state.db).await?;
    Ok(Json(OnboardingKeyIssued { server_id: Some(server_row.server_id), key, expires_at }))
}

/// Request body of POST /agent-transport/enroll.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct EnrollRequest {
    /// The single-use onboarding key.
    pub key: String,
    /// The server to enroll, where the key does not name one.
    pub server_id: Option<String>,
}

/// Answer of a successful enroll: the long-lived token, this once.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EnrollAnswer {
    /// The server enrolled.
    pub server_id: String,
    /// The token of the server for the transport connection, shown once.
    pub token: String,
    /// Connect WebSocket path to dial with that token.
    pub connect_path: String,
    /// Protocol version spoken.
    pub protocol_version: u16,
}

/// The onboarding key row a presented key names, where it is usable now.
async fn usable_key(
    state: &AppState,
    presented: &str,
) -> Result<Option<agent_onboarding_key::Model>, ApiError> {
    let rows = agent_onboarding_key::Entity::find()
        .filter(agent_onboarding_key::Column::UsedAt.is_null())
        .all(&state.db)
        .await?;
    for row in rows {
        if oxploy_auth::verify_api_key(presented, &row.token_hash).unwrap_or(false) {
            return Ok(match credential_state(true, row.used_at, row.expires_at, now()) {
                CredentialState::Active => Some(row),
                _ => None,
            });
        }
    }
    Ok(None)
}

/// POST /agent-transport/enroll: an agent with a fresh onboarding key trades
/// it for the long-lived token of its server. The key works exactly once;
///
/// a replay is refused. No session: the key is the credential.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/agent-transport/enroll",
    operation_id = "mesh_agent_enroll",
    tag = "mesh",
    request_body = EnrollRequest,
    responses((status = OK, body = Object)),
)]
pub async fn enroll(
    State(state): State<AppState>,
    Json(body): Json<EnrollRequest>,
) -> Result<Json<EnrollAnswer>, ApiError> {
    let Some(key_row) = usable_key(&state, &body.key).await? else {
        return Err(ApiError::Unauthorized);
    };
    let server_id = key_row.server_id.clone().or_else(|| body.server_id.clone());
    let Some(server_id) = server_id.filter(|s| !s.trim().is_empty()) else {
        return Err(refused(
            "server_id",
            "this onboarding key names no server: send the server_id it enrolls".to_owned(),
        ));
    };
    let server_row = server_of(&state, &server_id).await?;
    // Spend the key first, in one write, then issue. A second enroll with
    // the same key now finds it used and is refused.
    let mut spent: agent_onboarding_key::ActiveModel = key_row.into();
    spent.used_at = Set(Some(now()));
    spent.update(&state.db).await?;
    let token = oxploy_infra::server::agent::issue_token(&state.db, &server_row.server_id).await?;
    let mut active: server::ActiveModel = server_row.into();
    active.transport = Set(TransportKind::Agent.as_str().to_owned());
    active.update(&state.db).await?;
    Ok(Json(EnrollAnswer {
        connect_path: format!("/api/v1/agent-transport/connect?server_id={server_id}"),
        server_id,
        token,
        protocol_version: TRANSPORT_PROTOCOL_VERSION,
    }))
}

/// Request body of POST /servers/agent/tokens/rotate-all.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RotateAllRequest {
    /// Has to be true: every agent token changes and every live agent
    /// connection drops; agents must be restarted (or reinstalled) with
    /// their new token.
    pub confirm: bool,
}

/// Answer of a rotate-all.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RotateAllAnswer {
    /// How many server tokens were rotated.
    pub rotated: usize,
    /// What the operators of those agents must do next.
    pub message: String,
}

/// POST /servers/agent/tokens/rotate-all: rotation for one server or all
/// (MSH-002). Every live agent connection of a rotated server drops at
///
/// once, so the old token stops working mid-flight, not at next dial.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/servers/agent/tokens/rotate-all",
    operation_id = "mesh_agent_rotate_all",
    tag = "mesh",
    request_body = RotateAllRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn rotate_all_tokens(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<RotateAllRequest>,
) -> Result<Json<RotateAllAnswer>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let reaches_all = crate::tenancy::is_operator(&auth, &state.db).await?;
    if !body.confirm {
        return Err(refused(
            "confirm",
            "must be true: every agent token changes and every live agent connection drops"
                .to_owned(),
        ));
    }
    let servers = server::Entity::find()
        .filter(server::Column::AgentTokenHash.is_not_null())
        .all(&state.db)
        .await?
        .into_iter()
        .filter(|row| {
            reaches_all
                || (auth.organization_id().as_deref() == Some(row.organization_id.as_str())
                    && auth.can_access_server(&row.server_id))
        })
        .collect::<Vec<_>>();
    let mut rotated = 0usize;
    for server_row in &servers {
        oxploy_infra::server::agent::issue_token(&state.db, &server_row.server_id).await?;
        AgentHub::shared().unregister(&server_row.server_id);
        rotated += 1;
    }
    Ok(Json(RotateAllAnswer {
        rotated,
        message: "Every agent token was rotated and every live agent connection dropped. \
                  Restart each agent with its new token (reinstall resends one, and \
                  answers it once)."
            .to_owned(),
    }))
}

/// Auth gate of the agent connect endpoint.
///
/// Extracted before the upgrade: an anonymous dial is refused 401 here,
/// before the WebSocket upgrade validation could answer 400.
#[derive(Debug)]
pub struct AgentConnectGate;

impl axum::extract::FromRequestParts<AppState> for AgentConnectGate {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &AppState,
    ) -> Result<Self, ApiError> {
        let server_id = parts
            .uri
            .query()
            .unwrap_or_default()
            .split('&')
            .find_map(|pair| pair.strip_prefix("server_id="))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let authorized = match (presented_token(&parts.headers), server_id) {
            (Some(token), Some(server_id)) => {
                oxploy_infra::server::agent::server_for_token(&state.db, server_id, token).await?
            }
            _ => None,
        };
        if authorized.is_none() {
            tracing::warn!(
                server_id = %server_id.unwrap_or("?"),
                "an agent tried to connect without the token of its server"
            );
            return Err(ApiError::Unauthorized);
        }
        Ok(Self)
    }
}

/// GET /agent-transport/connect: the WebSocket an agent holds open.
///
/// Authenticated with the token of its server (Authorization: Bearer), the
/// same token metrics pushes use. A revoked or rotated token cannot dial:
/// the hash on the row no longer matches.
#[instrument(skip_all, fields(server_id = %query.server_id))]
#[utoipa::path(
    get,
    path = "/agent-transport/connect",
    operation_id = "mesh_agent_connect",
    tag = "mesh",
    params(("server_id" = String, Query)),
    responses((status = 101, description = "WebSocket upgrade")),
)]
pub async fn connect(
    _gate: AgentConnectGate,
    State(state): State<AppState>,
    Query(query): Query<ConnectQuery>,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    let server_id = query.server_id.clone();
    Ok(ws
        .max_message_size(16 * 1024 * 1024)
        .max_frame_size(16 * 1024 * 1024)
        .on_upgrade(move |socket| async move {
            handle_socket(socket, state, server_id).await;
        })
        .into_response())
}

async fn handle_socket(socket: WebSocket, state: AppState, server_id: String) {
    let (mut sender, mut receiver) = socket.split();
    let (panel_tx, mut panel_rx) = tokio::sync::mpsc::channel::<AgentFrame>(256);
    let hub = AgentHub::shared();
    let connected_at = hub.register(&server_id, panel_tx.clone());
    if let Err(e) = note_connected(&state.db, &server_id, connected_at).await {
        tracing::warn!(server_id, error = %e, "the agent connection time could not be recorded");
    }
    // One loop for both directions, no detached task: frames the panel
    // sends (panel_rx) go out, frames the agent sends are dispatched.
    // Cancellation safety: mpsc::Receiver::recv and Stream::next are
    // cancel-safe here (a message is only consumed once polled ready, and
    // the underlying tungstenite stream buffers partial reads internally).
    loop {
        tokio::select! {
            frame = panel_rx.recv() => {
                match frame {
                    Some(frame) => {
                        let Ok(text) = serde_json::to_string(&frame) else { continue };
                        if sender.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
            message = receiver.next() => {
                match message {
                    Some(Ok(Message::Text(text))) => {
                        match serde_json::from_str::<AgentFrame>(&text) {
                            Ok(frame) => {
                                if matches!(frame, AgentFrame::Ping)
                                    && sender.send(Message::Pong(Vec::new().into())).await.is_err()
                                {
                                    break;
                                }
                                hub.dispatch(&server_id, frame);
                            }
                            Err(e) => {
                                tracing::warn!(server_id, error = %e, "an agent sent a frame this panel cannot read");
                                break;
                            }
                        }
                    }
                    Some(Ok(Message::Ping(_data))) => {
                        if sender.send(Message::Pong(Vec::new().into())).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => {}
                }
            }
        }
    }
    hub.unregister(&server_id);
}
