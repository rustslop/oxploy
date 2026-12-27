//! The Cloudflare Tunnel of a server (DNS-008, P09.S09; DNS-015, P09.S30).
//!
//! `cloudflared` runs as a container Oxploy manages on the server, from a
//! token stored encrypted. Enabling starts it, disabling removes it and the
//! token, the status says how its container is, and updating pulls the image
//! and replaces the container from the stored token. `ssh_hostname` is the
//! hostname that carries the server's SSH, and where it is given, SSH to the
//! server goes through the tunnel from then on, by `cloudflared access`.
//!
//! The tunnel itself stands at Cloudflare in one of two ways. Given a
//! `token`, it is the one Cloudflare gives a tunnel configured there by hand.
//! Given a Cloudflare DNS provider and an `ssh_hostname` under one of its
//! zones, Oxploy makes it there ([`made`]): the tunnel named for the server,
//! the hostname routed to the server's SSH port, and a proxied record pointing
//! at the tunnel, which `disable` deletes with it.

mod made;

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_domain::validate::validate_hostname;
use oxploy_infra::db::entities::managed_dns_record;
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
#[derive(Debug, Serialize, utoipa::ToSchema)]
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
    /// The tunnel Oxploy made at Cloudflare through a DNS provider, where one
    /// stands: enabled, or left there by a disable that could not delete it.
    pub tunnel: Option<MadeTunnel>,
    /// What did not go as asked: a connector that could not be read, or
    /// removed as asked, or a record or a tunnel Cloudflare kept.
    pub warning: Option<String>,
    /// What a request did.
    pub message: Option<String>,
}

/// A tunnel Oxploy made at Cloudflare through a DNS provider (DNS-015).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct MadeTunnel {
    /// The id of the tunnel at Cloudflare.
    pub id: String,
    /// Its name there: `oxploy-`, then the id of the server.
    pub name: String,
    /// The Cloudflare account it is in.
    pub account_id: Option<String>,
    /// The DNS provider whose token made it, and whose zone carries its record.
    pub dns_provider_id: Option<String>,
    /// The hostname the tunnel routes to the server's SSH, with the id of its
    /// record at the provider where Oxploy still tracks one.
    pub hostname: Option<MadeHostname>,
}

/// The hostname of a tunnel Oxploy made.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct MadeHostname {
    /// The hostname.
    pub hostname: String,
    /// The id of the record for it at the provider, where Oxploy tracks one.
    pub record_id: Option<String>,
}

/// Request body of `POST /servers/{id}/cloudflare-tunnel/enable`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct EnableTunnelRequest {
    /// The token Cloudflare gives a tunnel configured there by hand, as
    /// `cloudflared tunnel create` or its dashboard prints it. Sent alone:
    /// not with `dns_provider_id`.
    pub token: Option<String>,
    /// A Cloudflare DNS provider (P09.S08) in whose hands the tunnel is made
    /// (DNS-015): it needs `ssh_hostname` under one of its zones, and its
    /// token the permission `Account → Cloudflare Tunnel → Edit` beside what a
    /// record needs. Not with `token`.
    pub dns_provider_id: Option<String>,
    /// The public hostname of the tunnel that carries the server's SSH
    /// (`ssh://localhost:<port>` among the tunnel's hostnames). Where given,
    /// SSH to the server goes through the tunnel from the next connection on;
    /// with `dns_provider_id` it is what the tunnel is made for.
    pub ssh_hostname: Option<String>,
}

/// How a tunnel comes to the server.
#[derive(Debug)]
enum How<'a> {
    /// By the token Cloudflare gives a tunnel configured there by hand.
    Given { token: String },
    /// Made by Oxploy at Cloudflare, through the DNS provider.
    Made { provider_id: &'a str },
}

/// The `422` of one field.
pub(super) fn refused(field: &str, reason: String) -> ApiError {
    ApiError::Validation { fields: HashMap::from([(field.to_owned(), vec![reason])]) }
}

/// What a request asks for from what it names.
fn how_of(body: &EnableTunnelRequest) -> Result<How<'_>, ApiError> {
    match (&body.token, &body.dns_provider_id) {
        (Some(_), Some(_)) => Err(refused(
            "dns_provider_id",
            "send either token, or dns_provider_id with ssh_hostname: not both".to_owned(),
        )),
        (Some(token), None) => Ok(How::Given { token: token_of(token)? }),
        (None, Some(provider_id)) => {
            let provider_id = provider_id.trim();
            if provider_id.is_empty() {
                return Err(refused(
                    "dns_provider_id",
                    "dns_provider_id names the Cloudflare DNS provider that makes the tunnel, and \
                     must not be empty"
                        .to_owned(),
                ));
            }
            Ok(How::Made { provider_id })
        }
        (None, None) => Err(refused(
            "token",
            "send the token Cloudflare gives the tunnel, or dns_provider_id with ssh_hostname to \
             have Oxploy make the tunnel at Cloudflare"
                .to_owned(),
        )),
    }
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

/// The key secrets are encrypted with.
///
/// Without `OXPLOY_DATA_KEY` there is nothing to encrypt with, and a token in
/// the clear is what the rule on secrets forbids, so the answer is `503` and
/// nothing is stored, as for the token of a DNS provider (DNS-006).
fn require_key(state: &AppState) -> Result<&Vec<u8>, ApiError> {
    state.encryption_key.as_deref().ok_or_else(|| {
        ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not configured or invalid: the token of the Cloudflare Tunnel is \
             not stored unencrypted. Set it to a 32-byte hex AES-256 key (see \
             docs/configuration.md) and restart the server."
                .to_owned(),
        )
    })
}

/// Store a token under the data key, as `enc:` and the ciphertext.
fn seal(key: &Vec<u8>, token: &str) -> Result<String, ApiError> {
    crate::crypto::encrypt_value(Some(key), token).map_err(ApiError::from)
}

/// What the row of `server` keeps of its tunnel; what it says now, where a
/// request leaves it.
#[derive(Debug, Clone, Copy, Default)]
struct Kept<'a> {
    token: Option<&'a str>,
    hostname: Option<&'a str>,
    /// The tunnel Oxploy made at Cloudflare, and where: gone together once
    /// the tunnel is deleted there.
    id: Option<&'a str>,
    account_id: Option<&'a str>,
    dns_provider_id: Option<&'a str>,
}

impl<'a> Kept<'a> {
    /// The tunnel Oxploy made at Cloudflare, as the row keeps it, and nothing
    /// of the token and the hostname: a disable that could not delete it.
    fn with_tunnel_of(server: &'a server::Model) -> Self {
        Self {
            token: None,
            hostname: None,
            id: server.cloudflare_tunnel_id.as_deref(),
            account_id: server.cloudflare_tunnel_account_id.as_deref(),
            dns_provider_id: server.cloudflare_tunnel_dns_provider_id.as_deref(),
        }
    }
}

/// What the row of `server` says of its tunnel.
fn response_of(server: &server::Model) -> TunnelResponse {
    TunnelResponse {
        server_id: server.server_id.clone(),
        enabled: server.cloudflare_tunnel_token.is_some(),
        ssh_via_tunnel: server.cloudflare_tunnel_ssh_hostname.is_some(),
        ssh_hostname: server.cloudflare_tunnel_ssh_hostname.clone(),
        tunnel: None,
        container: None,
        warning: None,
        message: None,
    }
}

/// Say in `response` what stands at Cloudflare for the server's tunnel, from
/// the records tracked for it ([`made::records_of`]).
fn say_made(
    response: &mut TunnelResponse,
    server: &server::Model,
    records: &[managed_dns_record::Model],
) {
    let Some(id) = server.cloudflare_tunnel_id.clone() else {
        return;
    };
    let hostname = server
        .cloudflare_tunnel_ssh_hostname
        .clone()
        .or_else(|| records.first().map(|row| row.name.clone()));
    response.tunnel = Some(MadeTunnel {
        name: made::tunnel_name(&server.server_id),
        id,
        account_id: server.cloudflare_tunnel_account_id.clone(),
        dns_provider_id: server.cloudflare_tunnel_dns_provider_id.clone(),
        hostname: hostname.map(|hostname| MadeHostname {
            record_id: records
                .iter()
                .find(|row| row.name == hostname)
                .map(|row| row.provider_record_id.clone()),
            hostname,
        }),
    });
}

/// Add `text` to what did not go as asked.
fn warn(response: &mut TunnelResponse, text: String) {
    response.warning = Some(match response.warning.take() {
        Some(kept) => format!("{kept}; {text}"),
        None => text,
    });
}

/// Read the connector of `server` into `response`, through the route its row
/// names now. A server that cannot be reached, or whose connector cannot be
/// read, is said in `warning` and is not an error: the status of a tunnel that
/// is down is what its status is for.
async fn read_connector(state: &AppState, server: &server::Model, response: &mut TunnelResponse) {
    let ctx = match state.resolve_server(Some(&server.server_id)).await {
        Ok(ctx) => ctx,
        Err(e) => {
            warn(
                response,
                format!(
                    "the server could not be reached to read its Cloudflare Tunnel connector: {e}"
                ),
            );
            return;
        }
    };
    let read = cloudflared::status(&ctx).await;
    ctx.close().await;
    match read {
        Ok(found) => {
            response.container = found.connector;
            if found.replaced_present {
                warn(
                    response,
                    "a container named oxploy-cloudflared-replaced is still on the server, left \
                     by an enable or an update whose old connector could not be confirmed \
                     removed; the next enable, update or disable removes it"
                        .to_owned(),
                );
            }
        }
        Err(e) => {
            warn(
                response,
                format!("the Cloudflare Tunnel connector of the server could not be read: {e}"),
            );
        }
    }
}

/// Keep `kept` of the tunnel on the row of `server`, forgetting the rest, and
/// drop the session pooled for it, so that the next connection takes the
/// route of the new row.
async fn store(
    state: &AppState,
    server: &server::Model,
    kept: Kept<'_>,
) -> Result<server::Model, ApiError> {
    let mut active: server::ActiveModel = server.clone().into();
    active.cloudflare_tunnel_token = Set(kept.token.map(str::to_owned));
    active.cloudflare_tunnel_ssh_hostname = Set(kept.hostname.map(str::to_owned));
    active.cloudflare_tunnel_id = Set(kept.id.map(str::to_owned));
    active.cloudflare_tunnel_account_id = Set(kept.account_id.map(str::to_owned));
    active.cloudflare_tunnel_dns_provider_id = Set(kept.dns_provider_id.map(str::to_owned));
    let updated = update_server(&state.db, active).await?;
    oxploy_infra::ssh::SshPool::global().evict(&updated.server_id).await;
    Ok(updated)
}

/// Start the connector of `server` with `token`, through the route its row
/// names now: a server reachable only through its tunnel is enabled once over
/// its address, and reached through the tunnel from the next connection on.
async fn start_connector(
    state: &AppState,
    server: &server::Model,
    token: &str,
) -> Result<cloudflared::Started, ApiError> {
    let ctx = state.resolve_server(Some(&server.server_id)).await.map_err(|e| {
        ApiError::Upstream(format!(
            "the server could not be reached to start its Cloudflare Tunnel connector: {e}"
        ))
    })?;
    let started = cloudflared::start(&ctx, token).await;
    ctx.close().await;
    started.map_err(|e| {
        ApiError::Upstream(format!("the Cloudflare Tunnel connector could not be started: {e}"))
    })
}

/// Remove the connector of `server`, through the route its row names now. The
/// reason it could not, in words for the answer: a server that cannot be
/// reached, a connector Docker refused to remove, or no answer because the
/// connection to the server goes through it.
async fn stop_connector(
    state: &AppState,
    server: &server::Model,
) -> Result<cloudflared::Stopped, String> {
    let ctx = state.resolve_server(Some(&server.server_id)).await.map_err(|e| {
        format!("the server could not be reached to remove its Cloudflare Tunnel connector: {e}")
    })?;
    let stopped = cloudflared::stop(&ctx).await;
    ctx.close().await;
    stopped.map_err(|e| format!("the Cloudflare Tunnel connector could not be removed: {e}"))
}

/// What `enable` says of a connector it started.
fn started_message(started: cloudflared::Started) -> &'static str {
    match started {
        cloudflared::Started::Created => "The Cloudflare Tunnel connector was started",
        cloudflared::Started::Replaced => "The Cloudflare Tunnel connector was replaced",
        cloudflared::Started::ReplacedUnconfirmed => {
            "The Cloudflare Tunnel connector was replaced. The connection to this server goes \
             through the tunnel, so it closed while the old connector was being removed: its \
             removal could not be confirmed"
        }
    }
}

/// The row `server` would have with the tunnel `made` through
/// `provider_id`: what [`made::delete_tunnel`] reads.
fn row_of_made(server: &server::Model, provider_id: &str, made: &made::Made) -> server::Model {
    let mut row = server.clone();
    row.cloudflare_tunnel_id = Some(made.id.clone());
    row.cloudflare_tunnel_account_id = Some(made.account_id.clone());
    row.cloudflare_tunnel_dns_provider_id = Some(provider_id.to_owned());
    row
}

/// Take away at Cloudflare what was made for a tunnel whose connector could
/// not be started, so that nothing of it is left that nothing tracks. Says
/// what had to stay there, after a `;` where something did.
async fn abandon(
    state: &AppState,
    server: &server::Model,
    provider_id: &str,
    made: &made::Made,
) -> String {
    let released = made::release_records(state, server, None).await;
    let left = match made::delete_tunnel(state, &row_of_made(server, provider_id, made)).await {
        made::Deleted::Gone => None,
        made::Deleted::Kept(reason) => Some(reason),
    };
    let mut left: Vec<String> = released.notes.into_iter().chain(left).collect();
    if left.is_empty() {
        String::new()
    } else {
        left.push("delete what is left of it at Cloudflare".to_owned());
        format!("; what was made at Cloudflare could not all be taken away: {}", left.join("; "))
    }
}

/// `GET /servers/{id}/cloudflare-tunnel`: whether the tunnel is enabled,
/// whether SSH to the server goes through it, and how its connector is.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/cloudflare-tunnel",
    operation_id = "cloudflare_tunnel_status",
    tag = "cloudflare_tunnel",
    params(("id" = String, Path)),
    responses((status = OK, body = TunnelResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn status(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TunnelResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let mut response = response_of(&server);
    if server.cloudflare_tunnel_id.is_some() {
        say_made(&mut response, &server, &made::records_of(&state, &server.server_id).await?);
    }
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
///
/// Given `dns_provider_id` and `ssh_hostname` instead of `token`, the tunnel
/// is made at Cloudflare through that provider first ([`enable_made`], DNS-015).
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/cloudflare-tunnel/enable",
    operation_id = "cloudflare_tunnel_enable",
    tag = "cloudflare_tunnel",
    params(("id" = String, Path)),
    request_body = EnableTunnelRequest,
    responses((status = OK, body = TunnelResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn enable(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<EnableTunnelRequest>,
) -> Result<Json<TunnelResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let how = how_of(&body)?;
    let hostname = hostname_of(body.ssh_hostname.as_deref())?;
    let key = require_key(&state)?;
    match how {
        How::Given { token } => {
            // A tunnel made at Cloudflare is not left behind for a token: it
            // goes by `disable`, which deletes it and its record there.
            if server.cloudflare_tunnel_id.is_some() {
                return Err(ApiError::Conflict(
                    "the Cloudflare Tunnel of this server was made at Cloudflare through a DNS \
                     provider: disable it first, which deletes that tunnel and its record, to \
                     enable one with a token instead"
                        .to_owned(),
                ));
            }
            let sealed = seal(key, &token)?;
            let started = start_connector(&state, &server, &token).await?;
            let server = store(
                &state,
                &server,
                Kept { token: Some(&sealed), hostname: hostname.as_deref(), ..Kept::default() },
            )
            .await?;
            let mut response = response_of(&server);
            response.message = Some(started_message(started).to_owned());
            if response.ssh_via_tunnel {
                response.message = Some(format!(
                    "{}. SSH to the server goes through the tunnel from now on.",
                    response.message.as_deref().unwrap_or_default()
                ));
            }
            read_connector(&state, &server, &mut response).await;
            Ok(Json(response))
        }
        How::Made { provider_id } => {
            use sea_orm::EntityTrait;
            if let Some(provider) =
                oxploy_infra::db::entities::dns_provider::Entity::find_by_id(provider_id)
                    .one(&state.db)
                    .await?
            {
                crate::tenancy::require_org(
                    &auth,
                    Some(&provider.organization_id),
                    "dns provider",
                )?;
            }
            let Some(hostname) = hostname else {
                return Err(refused(
                    "ssh_hostname",
                    "ssh_hostname is what the tunnel is made for, and is required with \
                     dns_provider_id: the public hostname that carries the server's SSH"
                        .to_owned(),
                ));
            };
            // Making the tunnel and its record at Cloudflare goes through the
            // token of the provider, as making a record there does.
            auth.require_permission(Action::Create, ResourceType::Settings)?;
            enable_made(&state, key, &server, provider_id, &hostname).await
        }
    }
}

/// Enable the tunnel by making it at Cloudflare through the DNS provider
/// `provider_id`, for `hostname`, and starting its connector with the token
/// Cloudflare gives it (DNS-015).
///
/// The tunnel named for the server is created or reused, `hostname` is routed
/// to the server's SSH port, and a proxied `CNAME` for it points at the
/// tunnel; then the connector is started as for a token, and the row keeps
/// the tunnel with the token. A connector that cannot be started takes the
/// tunnel and the record away again. The records of a hostname the tunnel
/// carried before go, as they do on disable.
async fn enable_made(
    state: &AppState,
    key: &Vec<u8>,
    server: &server::Model,
    provider_id: &str,
    hostname: &str,
) -> Result<Json<TunnelResponse>, ApiError> {
    if let Some(through) = server.cloudflare_tunnel_dns_provider_id.as_deref()
        && through != provider_id
    {
        return Err(ApiError::Conflict(format!(
            "the Cloudflare Tunnel of this server was made through another DNS provider \
             ({through}); disable it first, which deletes that tunnel and its record"
        )));
    }
    let made = made::make(state, server, provider_id, hostname).await?;
    let sealed = seal(key, &made.token)?;
    let started = match start_connector(state, server, &made.token).await {
        Ok(started) => started,
        Err(error) => {
            let left = abandon(state, server, provider_id, &made).await;
            let ApiError::Upstream(reason) = &error else {
                return Err(error);
            };
            return Err(ApiError::Upstream(format!("{reason}{left}")));
        }
    };
    let server = store(
        state,
        server,
        Kept {
            token: Some(&sealed),
            hostname: Some(hostname),
            id: Some(&made.id),
            account_id: Some(&made.account_id),
            dns_provider_id: Some(provider_id),
        },
    )
    .await?;
    let released = made::release_records(state, &server, Some(hostname)).await;
    let mut response = response_of(&server);
    say_made(&mut response, &server, std::slice::from_ref(&made.record));
    response.message = Some(format!(
        "{}. The tunnel {} was made at Cloudflare through the DNS provider, with {} routed to          the server's SSH and its record pointing at the tunnel. SSH to the server goes through          the tunnel from now on.",
        started_message(started),
        made.id,
        hostname
    ));
    for note in released.notes {
        warn(&mut response, note);
    }
    read_connector(state, &server, &mut response).await;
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
///
/// Where Oxploy made the tunnel at Cloudflare (DNS-015), the record that
/// points its hostname at it and the tunnel itself are deleted there through
/// the token of the provider that made them: the record as one nobody uses
/// goes, left alone once it was changed by hand, and the tunnel once its
/// connector is gone. A tunnel Cloudflare keeps stays on the row, so that
/// disabling again, or the next enable, takes it up.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/cloudflare-tunnel/disable",
    operation_id = "cloudflare_tunnel_disable",
    tag = "cloudflare_tunnel",
    params(("id" = String, Path)),
    responses((status = OK, body = TunnelResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn disable(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TunnelResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let was_made = server.cloudflare_tunnel_id.is_some();
    if server.cloudflare_tunnel_token.is_none() && !was_made {
        let mut response = response_of(&server);
        response.message = Some("The Cloudflare Tunnel was not enabled".to_owned());
        return Ok(Json(response));
    }
    if was_made {
        // Deleting the record and the tunnel at Cloudflare goes through the
        // token of the provider, as deleting a record there does.
        auth.require_permission(Action::Delete, ResourceType::Settings)?;
    }

    // Only a token says a connector was started: a tunnel Cloudflare kept is
    // asked to go again without one.
    let stopped = if server.cloudflare_tunnel_token.is_some() {
        Some(stop_connector(&state, &server).await)
    } else {
        None
    };

    let mut notes = Vec::new();
    let mut tunnel_left = None;
    if was_made {
        notes.extend(made::release_records(&state, &server, None).await.notes);
        if let made::Deleted::Kept(reason) = made::delete_tunnel(&state, &server).await {
            tunnel_left = Some(reason);
        }
    }
    let gone = tunnel_left.is_none();
    let server =
        store(&state, &server, if gone { Kept::default() } else { Kept::with_tunnel_of(&server) })
            .await?;

    let at_cloudflare = if !was_made {
        String::new()
    } else if gone {
        format!(
            ", and the tunnel {} was deleted at Cloudflare with its record",
            made::tunnel_name(&server.server_id)
        )
    } else {
        format!(
            ", and the tunnel {} could not be deleted at Cloudflare",
            made::tunnel_name(&server.server_id)
        )
    };
    let mut response = response_of(&server);
    if !gone {
        say_made(&mut response, &server, &made::records_of(&state, &server.server_id).await?);
    }
    let connector = match &stopped {
        None | Some(Err(_)) => "The token of the Cloudflare Tunnel was forgotten".to_owned(),
        Some(Ok(cloudflared::Stopped::Removed)) => {
            "The Cloudflare Tunnel connector was removed and its token forgotten".to_owned()
        }
        Some(Ok(cloudflared::Stopped::None)) => {
            "There was no Cloudflare Tunnel connector to remove; its token was forgotten".to_owned()
        }
        Some(Ok(cloudflared::Stopped::Unconfirmed)) => {
            "The Cloudflare Tunnel connector was asked to go and its token was forgotten. The \
             connection to this server goes through the tunnel, so it closed while the connector \
             was being removed"
                .to_owned()
        }
    };
    response.message = Some(format!("{connector}{at_cloudflare}"));
    for note in notes {
        warn(&mut response, note);
    }
    if let Some(reason) = tunnel_left {
        warn(
            &mut response,
            format!(
                "the tunnel is still at Cloudflare: {reason}. It stays on this server: disabling \
                 again deletes it, and enabling again reuses it"
            ),
        );
    }
    match stopped {
        Some(Ok(cloudflared::Stopped::Unconfirmed)) => warn(
            &mut response,
            "the removal of the connector could not be confirmed. Where the container \
             oxploy-cloudflared is still on the server, remove it by hand"
                .to_owned(),
        ),
        Some(Err(reason)) => warn(&mut response, reason),
        _ => {}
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
#[utoipa::path(
    post,
    path = "/servers/{id}/cloudflare-tunnel/update",
    operation_id = "cloudflare_tunnel_update",
    tag = "cloudflare_tunnel",
    params(("id" = String, Path)),
    responses((status = OK, body = TunnelResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
