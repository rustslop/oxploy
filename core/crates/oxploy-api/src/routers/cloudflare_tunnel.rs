//! The Cloudflare Tunnel of a server (DNS-008, P09.S09).
//!
//! `cloudflared` runs as a container Oxploy manages on the server, from a
//! token stored encrypted. Enabling starts it, disabling removes it and the
//! token, the status says how its container is, and updating pulls the image
//! and replaces the container from the stored token. The tunnel and the
//! hostnames it carries are configured at Cloudflare: `ssh_hostname` is the
//! one that carries the server's SSH, and where it is given, SSH to the
//! server goes through the tunnel from then on, by `cloudflared access`.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_domain::validate::validate_hostname;
use oxploy_infra::db::entities::server;
use oxploy_infra::db::services::core::{find_server_by_id, update_server};
use oxploy_infra::server::cloudflared::{self, Connector};
use oxploy_infra::server::is_local_server_id;
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// The most a tunnel token may be long.
const MAX_TOKEN_CHARS: usize = 8192;

/// The Cloudflare Tunnel of a server, and what a request did to it.
#[derive(Debug, Serialize)]
pub struct TunnelResponse {
    /// The server.
    pub server_id: String,
    /// A token is stored: the tunnel was enabled and not disabled since.
    pub enabled: bool,
    /// SSH to the server goes through the tunnel.
    pub ssh_via_tunnel: bool,
    /// The hostname of the tunnel that carries the server's SSH.
    pub ssh_hostname: Option<String>,
    /// The connector container as last read: `None` where there is none, or
    /// where the server could not be reached to read it.
    pub container: Option<Connector>,
    /// What did not go as asked: a connector that could not be read, or
    /// removed as asked.
    pub warning: Option<String>,
    /// What a request did.
    pub message: Option<String>,
}

/// Request body of `POST /servers/{id}/cloudflare-tunnel/enable`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnableTunnelRequest {
    /// The token Cloudflare gives the tunnel, as `cloudflared tunnel create`
    /// or its dashboard prints it.
    pub token: String,
    /// The public hostname of the tunnel that carries the server's SSH
    /// (`ssh://localhost:<port>` among the tunnel's hostnames). Where given,
    /// SSH to the server goes through the tunnel from the next connection on.
    pub ssh_hostname: Option<String>,
}

/// The `422` of one field.
fn refused(field: &str, reason: String) -> ApiError {
    ApiError::Validation { fields: HashMap::from([(field.to_owned(), vec![reason])]) }
}

/// The server of a tunnel request.
///
/// The local host has none: its token has no row to be kept in, as the local
/// host has no row in `server`, and it is reached without SSH, so a tunnel
/// could carry nothing for it.
async fn server_of(state: &AppState, id: &str) -> Result<server::Model, ApiError> {
    if is_local_server_id(Some(id)) {
        return Err(refused(
            "server_id",
            "the Cloudflare Tunnel is for a remote server: the local host has no server row to \
             keep the token in"
                .to_owned(),
        ));
    }
    find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))
}

/// The token of a request: as Cloudflare prints it, with no space in it.
fn token_of(raw: &str) -> Result<String, ApiError> {
    let token = raw.trim();
    if token.is_empty() {
        return Err(refused(
            "token",
            "token is the token Cloudflare gives the tunnel, and must not be empty".to_owned(),
        ));
    }
    if token.len() > MAX_TOKEN_CHARS {
        return Err(refused(
            "token",
            format!("token must be at most {MAX_TOKEN_CHARS} characters"),
        ));
    }
    if !token.chars().all(|c| c.is_ascii_graphic()) {
        return Err(refused(
            "token",
            "token must be the token as Cloudflare prints it, with no space or line break"
                .to_owned(),
        ));
    }
    Ok(token.to_owned())
}

/// The hostname of a request: a hostname, in lower case; `None` where none is
/// given.
fn hostname_of(raw: Option<&str>) -> Result<Option<String>, ApiError> {
    let Some(hostname) = raw.map(str::trim).filter(|hostname| !hostname.is_empty()) else {
        return Ok(None);
    };
    validate_hostname(hostname).map_err(|e| {
        refused(
            "ssh_hostname",
            format!("ssh_hostname must be a hostname such as ssh.example.com: {e}"),
        )
    })?;
    Ok(Some(hostname.to_ascii_lowercase()))
}

/// Store the token under the data key, as `enc:` and the ciphertext.
///
/// Without `OXPLOY_DATA_KEY` there is nothing to encrypt with, and a token in
/// the clear is what the rule on secrets forbids, so the answer is `503` and
/// nothing is stored, as for the token of a DNS provider (DNS-006).
fn seal(state: &AppState, token: &str) -> Result<String, ApiError> {
    let Some(key) = state.encryption_key.as_deref() else {
        return Err(ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not configured or invalid: the token of the Cloudflare Tunnel is \
             not stored unencrypted. Set it to a 32-byte hex AES-256 key (see \
             docs/configuration.md) and restart the server."
                .to_owned(),
        ));
    };
    crate::crypto::encrypt_value(Some(key), token).map_err(ApiError::from)
}

/// What the row of `server` says of its tunnel.
fn response_of(server: &server::Model) -> TunnelResponse {
    TunnelResponse {
        server_id: server.server_id.clone(),
        enabled: server.cloudflare_tunnel_token.is_some(),
        ssh_via_tunnel: server.cloudflare_tunnel_ssh_hostname.is_some(),
        ssh_hostname: server.cloudflare_tunnel_ssh_hostname.clone(),
        container: None,
        warning: None,
        message: None,
    }
}

/// Read the connector of `server` into `response`, through the route its row
/// names now. A server that cannot be reached, or whose connector cannot be
/// read, is said in `warning` and is not an error: the status of a tunnel that
/// is down is what its status is for.
async fn read_connector(state: &AppState, server: &server::Model, response: &mut TunnelResponse) {
    let ctx = match state.resolve_server(Some(&server.server_id)).await {
        Ok(ctx) => ctx,
        Err(e) => {
            response.warning = Some(format!(
                "the server could not be reached to read its Cloudflare Tunnel connector: {e}"
            ));
            return;
        }
    };
    let read = cloudflared::status(&ctx).await;
    ctx.close().await;
    match read {
        Ok(found) => {
            response.container = found.connector;
            if found.replaced_present {
                response.warning = Some(
                    "a container named oxploy-cloudflared-replaced is still on the server, left \
                     by an enable or an update whose old connector could not be confirmed \
                     removed; the next enable, update or disable removes it"
                        .to_owned(),
                );
            }
        }
        Err(e) => {
            response.warning = Some(format!(
                "the Cloudflare Tunnel connector of the server could not be read: {e}"
            ));
        }
    }
}

/// Forget `token` and `hostname` on the row of `server`, and drop the session
/// pooled for it, so that the next connection takes the route of the new row.
async fn store(
    state: &AppState,
    server: &server::Model,
    token: Option<String>,
    hostname: Option<String>,
) -> Result<server::Model, ApiError> {
    let mut active: server::ActiveModel = server.clone().into();
    active.cloudflare_tunnel_token = Set(token);
    active.cloudflare_tunnel_ssh_hostname = Set(hostname);
    let updated = update_server(&state.db, active).await?;
    oxploy_infra::ssh::SshPool::global().evict(&updated.server_id).await;
    Ok(updated)
}

/// `GET /servers/{id}/cloudflare-tunnel`: whether the tunnel is enabled,
/// whether SSH to the server goes through it, and how its connector is.
#[instrument(skip_all, fields(server_id = %id))]
pub async fn status(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TunnelResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let mut response = response_of(&server);
    read_connector(&state, &server, &mut response).await;
    Ok(Json(response))
}

/// `POST /servers/{id}/cloudflare-tunnel/enable`: start the connector of the
/// server with a token, and store the token encrypted.
///
/// The connector is started through the route the row names now: a server
/// reachable only through its tunnel is enabled once over its address, and
/// reached through the tunnel from the next connection on. A connector that
/// stops at once, as one with a token Cloudflare refuses, is removed and
/// nothing is stored.
#[instrument(skip_all, fields(server_id = %id))]
pub async fn enable(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<EnableTunnelRequest>,
) -> Result<Json<TunnelResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let token = token_of(&body.token)?;
    let hostname = hostname_of(body.ssh_hostname.as_deref())?;
    let sealed = seal(&state, &token)?;

    let ctx = state.resolve_server(Some(&server.server_id)).await.map_err(|e| {
        ApiError::Upstream(format!(
            "the server could not be reached to start its Cloudflare Tunnel connector: {e}"
        ))
    })?;
    let started = cloudflared::start(&ctx, &token).await;
    ctx.close().await;
    let started = started.map_err(|e| {
        ApiError::Upstream(format!("the Cloudflare Tunnel connector could not be started: {e}"))
    })?;

    let server = store(&state, &server, Some(sealed), hostname).await?;
    let mut response = response_of(&server);
    response.message = Some(
        match started {
            cloudflared::Started::Created => "The Cloudflare Tunnel connector was started",
            cloudflared::Started::Replaced => "The Cloudflare Tunnel connector was replaced",
            cloudflared::Started::ReplacedUnconfirmed => {
                "The Cloudflare Tunnel connector was replaced. The connection to this server \
                 goes through the tunnel, so it closed while the old connector was being removed: \
                 its removal could not be confirmed"
            }
        }
        .to_owned(),
    );
    if response.ssh_via_tunnel {
        response.message = Some(format!(
            "{}. SSH to the server goes through the tunnel from now on.",
            response.message.as_deref().unwrap_or_default()
        ));
    }
    read_connector(&state, &server, &mut response).await;
    Ok(Json(response))
}

/// `POST /servers/{id}/cloudflare-tunnel/disable`: remove the connector of the
/// server, and the token with it.
///
/// The token and the hostname are forgotten whatever came of the container,
/// so that a server whose tunnel is down is reached by its address again. The
/// answer says whether the connector was removed, whether its removal could
/// not be confirmed because the connection to the server goes through it, or
/// that the server could not be reached.
#[instrument(skip_all, fields(server_id = %id))]
pub async fn disable(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TunnelResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    if server.cloudflare_tunnel_token.is_none() {
        let mut response = response_of(&server);
        response.message = Some("The Cloudflare Tunnel was not enabled".to_owned());
        return Ok(Json(response));
    }

    let stopped = async {
        let ctx = state.resolve_server(Some(&server.server_id)).await.map_err(|e| {
            format!(
                "the server could not be reached to remove its Cloudflare Tunnel connector: {e}"
            )
        })?;
        let stopped = cloudflared::stop(&ctx).await;
        ctx.close().await;
        stopped.map_err(|e| format!("the Cloudflare Tunnel connector could not be removed: {e}"))
    }
    .await;

    let server = store(&state, &server, None, None).await?;
    let mut response = response_of(&server);
    match stopped {
        Ok(cloudflared::Stopped::Removed) => {
            response.message = Some(
                "The Cloudflare Tunnel connector was removed and its token forgotten".to_owned(),
            );
        }
        Ok(cloudflared::Stopped::None) => {
            response.message = Some(
                "There was no Cloudflare Tunnel connector to remove; its token was forgotten"
                    .to_owned(),
            );
        }
        Ok(cloudflared::Stopped::Unconfirmed) => {
            response.message = Some(
                "The Cloudflare Tunnel connector was asked to go and its token was forgotten. \
                 The connection to this server goes through the tunnel, so it closed while the \
                 connector was being removed"
                    .to_owned(),
            );
            response.warning = Some(
                "the removal of the connector could not be confirmed. Where the container \
                 oxploy-cloudflared is still on the server, remove it by hand"
                    .to_owned(),
            );
        }
        Err(reason) => {
            response.message = Some("The token of the Cloudflare Tunnel was forgotten".to_owned());
            response.warning = Some(reason);
        }
    }
    Ok(Json(response))
}

/// `POST /servers/{id}/cloudflare-tunnel/update`: pull the image of the
/// connector of the server and replace its container, from the stored token.
///
/// The new connector is started beside the old one and the old one is removed
/// after, so the tunnel keeps a connector throughout; where the panel reaches
/// the server through it, the answer says that the removal of the old one
/// could not be confirmed.
#[instrument(skip_all, fields(server_id = %id))]
pub async fn update(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TunnelResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let stored = server.cloudflare_tunnel_token.as_deref().ok_or_else(|| {
        ApiError::Conflict(
            "the Cloudflare Tunnel is not enabled on this server: there is no token to start its \
             connector from"
                .to_owned(),
        )
    })?;
    let token = cloudflared::stored_token(stored).map_err(|e| {
        ApiError::Unavailable(format!("the token of the Cloudflare Tunnel could not be read: {e}"))
    })?;

    let ctx = state.resolve_server(Some(&server.server_id)).await.map_err(|e| {
        ApiError::Upstream(format!(
            "the server could not be reached to update its Cloudflare Tunnel connector: {e}"
        ))
    })?;
    let started = cloudflared::start(&ctx, &token).await;
    ctx.close().await;
    let started = started.map_err(|e| {
        ApiError::Upstream(format!("the Cloudflare Tunnel connector could not be replaced: {e}"))
    })?;

    let mut response = response_of(&server);
    response.message = Some(
        match started {
            cloudflared::Started::Created => {
                "There was no Cloudflare Tunnel connector: one was started from the stored token"
            }
            cloudflared::Started::Replaced => "The Cloudflare Tunnel connector was replaced",
            cloudflared::Started::ReplacedUnconfirmed => {
                "The Cloudflare Tunnel connector was replaced. The connection to this server \
                 goes through the tunnel, so it closed while the old connector was being removed: \
                 its removal could not be confirmed"
            }
        }
        .to_owned(),
    );
    read_connector(&state, &server, &mut response).await;
    Ok(Json(response))
}
