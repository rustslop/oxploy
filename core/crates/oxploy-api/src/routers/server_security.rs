//! The security tools of a server (SRV-006 to SRV-009).
//!
//! fail2ban: its status, its configuration, on or off, and an address banned
//! by hand or unbanned. The ports a server exposes. The settings of `sshd`
//! and the keys allowed to log in, a change to the settings being committed
//! only when a session opened after it still reaches the server. The sessions
//! logged in, the logins and the failed logins, and ending a session. The
//! updates `apt` has waiting is read here too, as the twelfth procedure of
//! upstream; the other package managers are SRV-010.
//!
//! Maps to: `dokploy/apps/dokploy/server/api/routers/server-security.ts`

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::server::ServerContext;
use oxploy_infra::server::security::{
    self as tools, Fail2banConfig, PermitRootLogin, SecurityError, SshSettings, is_fingerprint,
    is_ip, is_ip_or_cidr, is_jail_name,
};
use serde::Deserialize;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

impl From<SecurityError> for ApiError {
    fn from(err: SecurityError) -> Self {
        match err {
            SecurityError::Refused(reason) => Self::Conflict(reason),
            SecurityError::Failed(reason) => Self::Upstream(reason),
            SecurityError::Infra(err) => Self::from(err),
        }
    }
}

/// The `422` of one field.
fn refused(field: &str, reason: impl Into<String>) -> ApiError {
    ApiError::Validation { fields: HashMap::from([(field.to_owned(), vec![reason.into()])]) }
}

/// The server of a request and a context on it: the session of a remote
/// server, or the shell of the panel host for the local one (D-05).
///
/// A handler closes the context once it is done with it.
async fn context_of(state: &AppState, id: &str) -> Result<ServerContext, ApiError> {
    let server = find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    ServerContext::resolve(&state.db, Some(&server.server_id)).await.map_err(Into::into)
}

/// Request body for saving the configuration of fail2ban.
#[derive(Debug, Deserialize, garde::Validate)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct ConfigureFail2banRequest {
    /// Seconds a ban lasts; -1 until it is lifted by hand.
    #[garde(skip)]
    pub bantime: i64,
    /// Seconds in which the failures are counted.
    #[garde(range(min = 60, max = 86_400))]
    pub findtime: i64,
    /// Failures before a ban.
    #[garde(range(min = 1, max = 100))]
    pub maxretry: i64,
    /// Addresses and networks never banned.
    #[garde(length(max = 50))]
    pub ignoreip: Vec<String>,
}

/// Request body for turning fail2ban on or off.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SetFail2banEnabledRequest {
    /// Whether fail2ban should run, and start at boot.
    pub enabled: bool,
}

/// Request body for banning an address by hand.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct BanIpRequest {
    /// The address to ban.
    pub ip: String,
}

/// Request body for lifting the ban of an address.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct UnbanIpRequest {
    /// The jail that banned the address.
    pub jail: String,
    /// The banned address.
    pub ip: String,
}

/// Request body for changing the settings of `sshd`.
#[derive(Debug, Deserialize, garde::Validate)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct UpdateSshSettingsRequest {
    /// Whether a password may log in.
    #[garde(skip)]
    pub password_authentication: bool,
    /// Whether `root` may log in: `yes`, `prohibit-password` or `no`.
    #[garde(skip)]
    pub permit_root_login: PermitRootLogin,
    /// How many attempts to log in one connection allows.
    #[garde(range(min = 1, max = 10))]
    pub max_auth_tries: i64,
}

/// Request body for ending a session.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct DisconnectSessionRequest {
    /// An address to ban before the session ends, so that it cannot come
    /// back in between.
    pub ban_ip: Option<String>,
}

/// The answer of a mutation.
fn done() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "ok": true }))
}

/// Read fail2ban on a server: installed, running, its jails, the addresses
/// banned and the configuration saved from Oxploy. A server without fail2ban
/// answers `installed: false` and a message, not an error.
#[instrument(skip_all)]
pub async fn fail2ban_status(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<tools::Fail2banStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let ctx = context_of(&state, &id).await?;
    let status = tools::fail2ban_status(&ctx).await;
    ctx.close().await;
    Ok(Json(status?))
}

/// Save the configuration of fail2ban on a server, installing fail2ban where
/// it is missing.
#[instrument(skip_all)]
pub async fn configure_fail2ban(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ConfigureFail2banRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    body.validate()?;
    if body.bantime != -1 && !(60..=31_536_000).contains(&body.bantime) {
        return Err(refused("bantime", "must be -1, or between 60 and 31536000 seconds"));
    }
    if let Some(bad) = body.ignoreip.iter().find(|ip| !is_ip_or_cidr(ip)) {
        return Err(refused("ignoreip", format!("{bad} is no IP address or network")));
    }
    let config = Fail2banConfig {
        bantime: body.bantime,
        findtime: body.findtime,
        maxretry: body.maxretry,
        ignoreip: body.ignoreip,
    };
    let ctx = context_of(&state, &id).await?;
    let saved = tools::configure_fail2ban(&ctx, &config).await;
    ctx.close().await;
    saved?;
    Ok(done())
}

/// Turn fail2ban on or off on a server.
#[instrument(skip_all)]
pub async fn set_fail2ban_enabled(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetFail2banEnabledRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let ctx = context_of(&state, &id).await?;
    let changed = tools::set_fail2ban_enabled(&ctx, body.enabled).await;
    ctx.close().await;
    changed?;
    Ok(done())
}

/// Ban an address on a server by hand: on every port, until it is unbanned.
#[instrument(skip_all)]
pub async fn ban_ip(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<BanIpRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    if !is_ip(body.ip.trim()) {
        return Err(refused("ip", "must be an IPv4 or IPv6 address"));
    }
    let ctx = context_of(&state, &id).await?;
    let banned = tools::ban_ip(&ctx, body.ip.trim()).await;
    ctx.close().await;
    banned?;
    Ok(done())
}

/// Lift the ban of an address in a jail of a server.
#[instrument(skip_all)]
pub async fn unban_ip(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UnbanIpRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    if !is_jail_name(body.jail.trim()) {
        return Err(refused("jail", "must be the name of a jail"));
    }
    if !is_ip(body.ip.trim()) {
        return Err(refused("ip", "must be an IPv4 or IPv6 address"));
    }
    let ctx = context_of(&state, &id).await?;
    let unbanned = tools::unban_ip(&ctx, body.jail.trim(), body.ip.trim()).await;
    ctx.close().await;
    unbanned?;
    Ok(done())
}

/// Read the ports a server listens on for the network, the riskiest first,
/// and its firewall.
#[instrument(skip_all)]
pub async fn exposed_ports(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<tools::ExposedPorts>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let ctx = context_of(&state, &id).await?;
    let ports = tools::exposed_ports(&ctx).await;
    ctx.close().await;
    Ok(Json(ports?))
}

/// Read the settings of `sshd` on a server and the keys allowed to log in
/// as the user Oxploy reaches it with.
#[instrument(skip_all)]
pub async fn ssh_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<tools::SshSecurity>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let ctx = context_of(&state, &id).await?;
    let read = tools::ssh_security(&state.db, &ctx).await;
    ctx.close().await;
    Ok(Json(read?))
}

/// Change the settings of `sshd` on a server.
///
/// The change is committed only by a session opened after it that reaches
/// the server again; the server reverts it by itself otherwise.
#[instrument(skip_all)]
pub async fn update_ssh_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSshSettingsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    body.validate()?;
    let settings = SshSettings {
        password_authentication: body.password_authentication,
        permit_root_login: body.permit_root_login,
        max_auth_tries: body.max_auth_tries,
    };
    let ctx = context_of(&state, &id).await?;
    let changed = tools::update_ssh_settings(&state.db, &ctx, &settings).await;
    ctx.close().await;
    changed?;
    Ok(done())
}

/// Remove a key from the keys allowed to log in to a server. The key Oxploy
/// itself reaches the server with is refused.
#[instrument(skip_all)]
pub async fn remove_authorized_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, fingerprint)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    if !is_fingerprint(fingerprint.trim()) {
        return Err(refused(
            "fingerprint",
            "must be a SHA256 fingerprint, as ssh-keygen -l writes it",
        ));
    }
    let ctx = context_of(&state, &id).await?;
    let removed = tools::remove_authorized_key(&state.db, &ctx, fingerprint.trim()).await;
    ctx.close().await;
    removed?;
    Ok(done())
}

/// Read the updates `apt` has waiting on a server, from its lists of
/// packages as they stand.
#[instrument(skip_all)]
pub async fn pending_updates(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<tools::PendingUpdates>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let ctx = context_of(&state, &id).await?;
    let pending = tools::pending_updates(&ctx).await;
    ctx.close().await;
    Ok(Json(pending?))
}

/// End a session logged in on a server, banning an address first where one
/// is given.
#[instrument(skip_all)]
pub async fn disconnect_session(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, terminal)): Path<(String, String)>,
    body: Option<Json<DisconnectSessionRequest>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    let ban = body.and_then(|Json(body)| body.ban_ip);
    if let Some(ip) = ban.as_deref()
        && !is_ip(ip.trim())
    {
        return Err(refused("banIp", "must be an IPv4 or IPv6 address"));
    }
    let ctx = context_of(&state, &id).await?;
    let ended = tools::disconnect_session(&ctx, terminal.trim(), ban.as_deref()).await;
    ctx.close().await;
    ended?;
    Ok(done())
}

/// Read the sessions logged in on a server, the last logins and the
/// addresses that failed to log in.
#[instrument(skip_all)]
pub async fn server_activity(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<tools::ServerActivity>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let ctx = context_of(&state, &id).await?;
    let activity = tools::server_activity(&ctx).await;
    ctx.close().await;
    Ok(Json(activity?))
}
