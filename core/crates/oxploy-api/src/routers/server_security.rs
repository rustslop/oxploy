//! The security tools of a server (SRV-006 to SRV-009).
//!
//! fail2ban: its status, its configuration, on or off, and an address banned
//! by hand or unbanned. The ports a server exposes. The settings of `sshd`
//! and the keys allowed to log in, a change to the settings being committed
//! only when a session opened after it still reaches the server. The sessions
//! logged in, the logins and the failed logins, and ending a session.
//!
//! The patching of a server is here as well (SRV-010 to SRV-012): the updates
//! waiting, updating one package or every one as a job, automatic security
//! updates, and a reboot as a job that waits for the server to come back.
//!
//! The controls of its terminal too (SRV-020): whether a terminal of the
//! panel may open a shell on the server, and from which addresses.
//!
//! Maps to: `dokploy/apps/dokploy/server/api/routers/server-security.ts`

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::JobKind;
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::server::ServerContext;
use oxploy_infra::server::patching::{self, is_package_name, is_time_of_day};
use oxploy_infra::server::security::{
    self as tools, Fail2banConfig, PermitRootLogin, SecurityError, SshSettings, is_fingerprint,
    is_ip, is_ip_or_cidr, is_jail_name,
};
use oxploy_jobs::queue::Actor;
use oxploy_jobs::server_patching::{self, JobLog, ServerRebootJob, ServerUpdateJob};
use sea_orm::{ActiveModelTrait, Set};
use serde::Deserialize;
use tracing::{instrument, warn};

use super::proxy_ops::{proxy_job_in_flight, server_ref};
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
#[derive(utoipa::ToSchema)]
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
#[derive(utoipa::ToSchema)]
pub struct SetFail2banEnabledRequest {
    /// Whether fail2ban should run, and start at boot.
    pub enabled: bool,
}

/// Request body for banning an address by hand.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[derive(utoipa::ToSchema)]
pub struct BanIpRequest {
    /// The address to ban.
    pub ip: String,
}

/// Request body for lifting the ban of an address.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[derive(utoipa::ToSchema)]
pub struct UnbanIpRequest {
    /// The jail that banned the address.
    pub jail: String,
    /// The banned address.
    pub ip: String,
}

/// Schema mirror of `PermitRootLogin` (`oxploy-infra`).
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "kebab-case")]
#[schema(as = PermitRootLogin)]
pub enum PermitRootLoginSchema {
    /// With a password or a key.
    Yes,
    /// With a key only.
    ProhibitPassword,
    /// Never.
    No,
}

/// Request body for changing the settings of `sshd`.
#[derive(Debug, Deserialize, garde::Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateSshSettingsRequest {
    /// Whether a password may log in.
    #[garde(skip)]
    pub password_authentication: bool,
    /// Whether `root` may log in: `yes`, `prohibit-password` or `no`.
    #[garde(skip)]
    #[schema(value_type = PermitRootLoginSchema)]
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

/// Request body for updating one package.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[derive(utoipa::ToSchema)]
pub struct UpdatePackageRequest {
    /// The package to update, by the name the check lists it under.
    pub package: String,
}

/// Request body for rebooting a server.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[derive(utoipa::ToSchema)]
pub struct RebootServerRequest {
    /// Must be `true`: a reboot stops every container on the server.
    pub confirm: bool,
}

/// Request body for turning automatic security updates on or off.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[derive(utoipa::ToSchema)]
pub struct ConfigureAutomaticUpdatesRequest {
    /// Whether the server installs its security updates on its own.
    pub enabled: bool,
    /// The time of day it does, as `HH:MM`; left out where the timer of the
    /// distribution keeps its own. It counts only when they are turned on.
    pub time: Option<String>,
}

/// The answer of a mutation.
fn done() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "ok": true }))
}

/// What a request that put a job on the queue answers.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct ServerJobResponse {
    /// The id of the job on the queue.
    pub job_id: String,
    /// The status of the job.
    pub status: String,
    /// The server the job runs on; `None` for the local host.
    pub server_id: Option<String>,
}

/// The log of a job of a server and its status.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct JobLogResponse {
    /// What the job has written to its log.
    pub logs: String,
    /// The status of the job.
    pub status: String,
}

/// The answer of a request that put a job on the queue.
fn accepted(job_id: String, server_id: Option<String>) -> (StatusCode, Json<ServerJobResponse>) {
    (
        StatusCode::ACCEPTED,
        Json(ServerJobResponse { job_id, status: "queued".to_owned(), server_id }),
    )
}

/// Read fail2ban on a server: installed, running, its jails, the addresses
/// banned and the configuration saved from Oxploy. A server without fail2ban
/// answers `installed: false` and a message, not an error.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/{id}/security/fail2ban",
    operation_id = "server_security_fail2ban_status",
    tag = "server_security",
    params(("id" = String, Path)),
    responses((status = OK, body = tools::Fail2banStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn fail2ban_status(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<tools::Fail2banStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let ctx = context_of(&state, &id).await?;
    let status = tools::fail2ban_status(&ctx).await;
    ctx.close().await;
    Ok(Json(status?))
}

/// Save the configuration of fail2ban on a server, installing fail2ban where
/// it is missing.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/servers/{id}/security/fail2ban",
    operation_id = "server_security_configure_fail2ban",
    tag = "server_security",
    params(("id" = String, Path)),
    request_body = ConfigureFail2banRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn configure_fail2ban(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ConfigureFail2banRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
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
#[utoipa::path(
    post,
    path = "/servers/{id}/security/fail2ban/enabled",
    operation_id = "server_security_set_fail2ban_enabled",
    tag = "server_security",
    params(("id" = String, Path)),
    request_body = SetFail2banEnabledRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_fail2ban_enabled(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetFail2banEnabledRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let ctx = context_of(&state, &id).await?;
    let changed = tools::set_fail2ban_enabled(&ctx, body.enabled).await;
    ctx.close().await;
    changed?;
    Ok(done())
}

/// Ban an address on a server by hand: on every port, until it is unbanned.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/servers/{id}/security/fail2ban/ban",
    operation_id = "server_security_ban_ip",
    tag = "server_security",
    params(("id" = String, Path)),
    request_body = BanIpRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn ban_ip(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<BanIpRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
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
#[utoipa::path(
    post,
    path = "/servers/{id}/security/fail2ban/unban",
    operation_id = "server_security_unban_ip",
    tag = "server_security",
    params(("id" = String, Path)),
    request_body = UnbanIpRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn unban_ip(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UnbanIpRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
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
#[utoipa::path(
    get,
    path = "/servers/{id}/security/exposed-ports",
    operation_id = "server_security_exposed_ports",
    tag = "server_security",
    params(("id" = String, Path)),
    responses((status = OK, body = tools::ExposedPorts)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn exposed_ports(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<tools::ExposedPorts>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let ctx = context_of(&state, &id).await?;
    let ports = tools::exposed_ports(&ctx).await;
    ctx.close().await;
    Ok(Json(ports?))
}

/// Read the settings of `sshd` on a server and the keys allowed to log in
/// as the user Oxploy reaches it with.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/{id}/security/ssh",
    operation_id = "server_security_ssh_security",
    tag = "server_security",
    params(("id" = String, Path)),
    responses((status = OK, body = tools::SshSecurity)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn ssh_security(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<tools::SshSecurity>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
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
#[utoipa::path(
    put,
    path = "/servers/{id}/security/ssh/settings",
    operation_id = "server_security_update_ssh_settings",
    tag = "server_security",
    params(("id" = String, Path)),
    request_body = UpdateSshSettingsRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_ssh_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSshSettingsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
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
#[utoipa::path(
    delete,
    path = "/servers/{id}/security/ssh/authorized-keys/{fingerprint}",
    operation_id = "server_security_remove_authorized_key",
    tag = "server_security",
    params(("id" = String, Path), ("fingerprint" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_authorized_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, fingerprint)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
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

/// Read the updates waiting on a server.
///
/// They come from the package manager of its distribution, after its lists
/// of packages are refreshed. What was found is kept on the row of a remote
/// server, as the daily check keeps it.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/{id}/security/updates",
    operation_id = "server_security_pending_updates",
    tag = "server_security",
    params(("id" = String, Path)),
    responses((status = OK, body = patching::PendingUpdates)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn pending_updates(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<patching::PendingUpdates>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let ctx = context_of(&state, &id).await?;
    let found = patching::check_updates(&ctx).await;
    let kept = match &found {
        Ok(waiting) => server_patching::keep(&state.db, ctx.server_id(), Ok(waiting)).await,
        Err(_) => Ok(()),
    };
    ctx.close().await;
    let pending = found?;
    if let Err(e) = kept {
        warn!(error = %e, "the result of the check could not be kept");
    }
    Ok(Json(pending))
}

/// `POST /servers/{id}/security/updates/package`: update one package on a
/// server, as a job.
///
/// The job runs the update without waiting for an answer, writes what the
/// package manager said to its log, and reads what is still waiting
/// afterwards. Arch supports no partial upgrade: there every package is
/// updated together or none.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/servers/{id}/security/updates/package",
    operation_id = "server_security_update_package",
    tag = "server_security",
    params(("id" = String, Path)),
    request_body = UpdatePackageRequest,
    responses((status = ACCEPTED, body = ServerJobResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_package(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdatePackageRequest>,
) -> Result<(StatusCode, Json<ServerJobResponse>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let package = body.package.trim();
    if !is_package_name(package) {
        return Err(refused("package", "holds letters, digits and . _ + : - alone"));
    }
    let server_id = server_ref(&state, &id).await?;
    if job_in_flight(&state.db, server_id.as_deref()).await? {
        return Err(in_flight("update"));
    }
    let payload = ServerUpdateJob {
        server_id: server_id.clone(),
        package: Some(package.to_owned()),
        data_dir: state.config.data_dir.clone(),
    };
    let job_id = server_patching::enqueue_update(&state.db, &payload, Actor::User(auth.user_id()))
        .await
        .map_err(ApiError::from)?;
    Ok(accepted(job_id, server_id))
}

/// `POST /servers/{id}/security/updates/all`: update every package on a
/// server, as a job.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/servers/{id}/security/updates/all",
    operation_id = "server_security_update_all_packages",
    tag = "server_security",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = ServerJobResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_all_packages(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<ServerJobResponse>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let server_id = server_ref(&state, &id).await?;
    if job_in_flight(&state.db, server_id.as_deref()).await? {
        return Err(in_flight("update"));
    }
    let payload = ServerUpdateJob {
        server_id: server_id.clone(),
        package: None,
        data_dir: state.config.data_dir.clone(),
    };
    let job_id = server_patching::enqueue_update(&state.db, &payload, Actor::User(auth.user_id()))
        .await
        .map_err(ApiError::from)?;
    Ok(accepted(job_id, server_id))
}

/// `POST /servers/{id}/security/reboot`: reboot a server, as a job.
///
/// The job starts the reboot, then waits until SSH answers again from
/// another boot and until Docker answers after it, ten minutes at most for
/// each. The request needs `confirm: true`, and the local host is refused:
/// its reboot would end the job that waits for it.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/servers/{id}/security/reboot",
    operation_id = "server_security_reboot_server",
    tag = "server_security",
    params(("id" = String, Path)),
    request_body = RebootServerRequest,
    responses((status = ACCEPTED, body = ServerJobResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn reboot_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RebootServerRequest>,
) -> Result<(StatusCode, Json<ServerJobResponse>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    if !body.confirm {
        return Err(refused(
            "confirm",
            "must be true: a reboot stops every container on the server",
        ));
    }
    if oxploy_infra::server::is_local_server_id(Some(id.as_str())) {
        return Err(ApiError::Conflict(
            "the local host cannot be rebooted from Oxploy: its reboot would end the job that              waits for it"
                .to_owned(),
        ));
    }
    let server = find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    if job_in_flight(&state.db, Some(&server.server_id)).await? {
        return Err(in_flight("reboot or an update of the packages"));
    }
    let payload = ServerRebootJob {
        server_id: server.server_id.clone(),
        data_dir: state.config.data_dir.clone(),
    };
    let job_id = server_patching::enqueue_reboot(&state.db, &payload, Actor::User(auth.user_id()))
        .await
        .map_err(ApiError::from)?;
    Ok(accepted(job_id, Some(server.server_id)))
}

/// `GET /servers/{id}/security/jobs/{job_id}/logs`: the log of the update or
/// the reboot a job ran on a server.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/{id}/security/jobs/{job_id}/logs",
    operation_id = "server_security_read_job_logs",
    tag = "server_security",
    params(("id" = String, Path), ("job_id" = String, Path)),
    responses((status = OK, body = JobLogResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_job_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, job_id)): Path<(String, String)>,
) -> Result<Json<JobLogResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let server_id = server_ref(&state, &id).await?;
    let job = oxploy_jobs::queue::find_job(&state.db, &job_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("job {job_id} not found")))?;
    let patches = matches!(job.kind, JobKind::ServerUpdate | JobKind::ServerReboot);
    if !patches || job.server_id != server_id {
        return Err(ApiError::NotFound(format!(
            "job {job_id} is not a patching job of this server"
        )));
    }
    let log = JobLog::new(&state.config.data_dir, server_id.as_deref(), &job.id)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let logs = tokio::fs::read_to_string(log.path()).await.unwrap_or_default();
    Ok(Json(JobLogResponse { logs, status: job.status.to_string() }))
}

/// Read what a server does about security updates on its own.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/{id}/security/updates/automatic",
    operation_id = "server_security_automatic_security_updates",
    tag = "server_security",
    params(("id" = String, Path)),
    responses((status = OK, body = patching::AutomaticSecurityUpdates)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn automatic_security_updates(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<patching::AutomaticSecurityUpdates>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let ctx = context_of(&state, &id).await?;
    let read = patching::automatic_security_updates(&ctx).await;
    ctx.close().await;
    Ok(Json(read?))
}

/// `PUT /servers/{id}/security/updates/automatic`: turn automatic security
/// updates on or off on a server.
///
/// On Debian and Ubuntu it is `unattended-upgrades` with a file of Oxploy's
/// that allows the security origins alone; on Fedora and the RHEL family it
/// is `dnf-automatic`. Another distribution is refused.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/servers/{id}/security/updates/automatic",
    operation_id = "server_security_configure_automatic_security_updates",
    tag = "server_security",
    params(("id" = String, Path)),
    request_body = ConfigureAutomaticUpdatesRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn configure_automatic_security_updates(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ConfigureAutomaticUpdatesRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    if let Some(time) = body.time.as_deref()
        && !is_time_of_day(time)
    {
        return Err(refused("time", "must be a time of day as HH:MM, 00:00 to 23:59"));
    }
    let ctx = context_of(&state, &id).await?;
    let configured =
        patching::configure_automatic_security_updates(&ctx, body.enabled, body.time.as_deref())
            .await;
    ctx.close().await;
    configured?;
    Ok(done())
}

/// Whether an update or a reboot is queued or running on `server_id`: the
/// two exclude each other, as a reboot would cut an upgrade in half.
async fn job_in_flight(
    db: &sea_orm::DatabaseConnection,
    server_id: Option<&str>,
) -> Result<bool, ApiError> {
    Ok(proxy_job_in_flight(db, JobKind::ServerUpdate, server_id).await?
        || proxy_job_in_flight(db, JobKind::ServerReboot, server_id).await?)
}

/// The `409` of a second patching job on a server.
fn in_flight(what: &str) -> ApiError {
    ApiError::Conflict(format!("a {what} of this server is already queued or running"))
}

/// End a session logged in on a server, banning an address first where one
/// is given.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/servers/{id}/security/sessions/{terminal}/disconnect",
    operation_id = "server_security_disconnect_session",
    tag = "server_security",
    params(("id" = String, Path), ("terminal" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn disconnect_session(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, terminal)): Path<(String, String)>,
    body: Option<Json<DisconnectSessionRequest>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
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
#[utoipa::path(
    get,
    path = "/servers/{id}/security/activity",
    operation_id = "server_security_server_activity",
    tag = "server_security",
    params(("id" = String, Path)),
    responses((status = OK, body = tools::ServerActivity)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn server_activity(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<tools::ServerActivity>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let ctx = context_of(&state, &id).await?;
    let activity = tools::server_activity(&ctx).await;
    ctx.close().await;
    Ok(Json(activity?))
}

/// The terminal controls of a server (SRV-020): whether its terminal is on,
/// and the addresses a terminal may connect from.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct TerminalControls {
    /// Whether a terminal of the panel may open a shell on the server.
    pub enabled: bool,
    /// The addresses a terminal may connect from, each an address or a
    /// network; empty lets every address in.
    pub allowed_ips: Vec<String>,
}

/// Request body for changing the terminal controls of a server.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
#[derive(utoipa::ToSchema)]
pub struct UpdateTerminalControlsRequest {
    /// Whether a terminal of the panel may open a shell on the server.
    pub enabled: Option<bool>,
    /// The addresses a terminal may connect from, each an address or a
    /// network; an empty list lets every address in.
    pub allowed_ips: Option<Vec<String>>,
}

/// The most addresses the allow-list of a terminal holds.
const MAX_TERMINAL_ALLOWED_IPS: usize = 100;

/// Read the terminal controls of a server.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/{id}/security/terminal",
    operation_id = "server_security_terminal_controls",
    tag = "server_security",
    params(("id" = String, Path)),
    responses((status = OK, body = TerminalControls)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn terminal_controls(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TerminalControls>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let server = find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    Ok(Json(controls_of(&server)))
}

/// Turn the terminal of a server on or off, and set the addresses it may
/// connect from.
///
/// A field left out keeps its value. The change holds from the next
/// connection on: it says whether a terminal opens, not whether one already
/// open closes.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/servers/{id}/security/terminal",
    operation_id = "server_security_update_terminal_controls",
    tag = "server_security",
    params(("id" = String, Path)),
    request_body = UpdateTerminalControlsRequest,
    responses((status = OK, body = TerminalControls)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_terminal_controls(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateTerminalControlsRequest>,
) -> Result<Json<TerminalControls>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let allowed_ips = body.allowed_ips.map(|list| {
        list.into_iter()
            .map(|entry| entry.trim().to_owned())
            .filter(|entry| !entry.is_empty())
            .collect::<Vec<_>>()
    });
    if allowed_ips.as_ref().is_some_and(|list| list.len() > MAX_TERMINAL_ALLOWED_IPS) {
        return Err(refused("allowedIps", format!("at most {MAX_TERMINAL_ALLOWED_IPS} addresses")));
    }
    if let Some(bad) = allowed_ips.iter().flatten().find(|entry| !is_ip_or_cidr(entry)) {
        return Err(refused("allowedIps", format!("{bad} is no IP address or network")));
    }
    let server = find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    let mut active: oxploy_infra::db::entities::server::ActiveModel = server.into();
    if let Some(enabled) = body.enabled {
        active.terminal_enabled = Set(enabled);
    }
    if let Some(list) = allowed_ips {
        active.terminal_allowed_ips = Set(Some(serde_json::json!(list)));
    }
    let updated = active.update(&state.db).await?;
    Ok(Json(controls_of(&updated)))
}

/// The terminal controls as a server row saves them.
fn controls_of(server: &oxploy_infra::db::entities::server::Model) -> TerminalControls {
    TerminalControls {
        enabled: server.terminal_enabled,
        allowed_ips: crate::terminal::allowed_ips_of(server),
    }
}
