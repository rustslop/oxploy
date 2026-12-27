//! WireGuard mesh and service DNS endpoints (P21.S02, MSH-004/005).
//!
//! Enabling the mesh allocates every server a mesh address, gathers the
//! public keys the servers generated on site, and writes each config
//! through its ServerContext. A preflight failure on any server stops the
//! setup and says why, before anything is written anywhere. Disabling
//! removes every config from every server.

use std::net::Ipv4Addr;

use axum::Json;
use axum::extract::{Path, State};
use oxploy_domain::mesh::{
    MESH_LISTEN_PORT, MeshPeer, allocate_mesh_ip, is_mesh_ip, is_valid_service_label,
    mesh_preflight, preflight_ok, service_logical_name,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{application, server, wireguard_mesh};
use oxploy_infra::db::services::core::{find_server_by_id, generate_id};
use oxploy_infra::server::mesh as mesh_ops;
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

/// The panel-wide mesh row, made on first use.
async fn mesh_row(state: &AppState) -> Result<wireguard_mesh::Model, ApiError> {
    if let Some(row) = wireguard_mesh::Entity::find().one(&state.db).await? {
        return Ok(row);
    }
    let row = wireguard_mesh::ActiveModel {
        id: Set(generate_id()),
        listen_port: Set(i32::from(MESH_LISTEN_PORT)),
        enabled: Set(false),
        updated_at: Set(now()),
    };
    Ok(row.insert(&state.db).await?)
}

/// One server as the mesh sees it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct MeshServerView {
    /// Server id.
    pub server_id: String,
    /// Server name.
    pub name: String,
    /// Mesh address, where allocated.
    pub mesh_ip: Option<String>,
    /// WireGuard public key, where the server made one.
    pub mesh_public_key: Option<String>,
    /// Whether the mesh interface is on for this server (panel record).
    pub mesh_enabled: bool,
    /// Whether the interface answers right now, where it could be read.
    pub mesh_up: Option<bool>,
}

/// GET /mesh: panel mesh state and every server's place in it.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/mesh",
    operation_id = "mesh_status",
    tag = "mesh",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn status(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let row = mesh_row(&state).await?;
    let servers = server::Entity::find().all(&state.db).await?;
    let views: Vec<MeshServerView> = servers
        .iter()
        .map(|s| MeshServerView {
            server_id: s.server_id.clone(),
            name: s.name.clone(),
            mesh_ip: s.mesh_ip.clone(),
            mesh_public_key: s.mesh_public_key.clone(),
            mesh_enabled: s.mesh_enabled,
            mesh_up: None,
        })
        .collect();
    Ok(Json(serde_json::json!({
        "enabled": row.enabled,
        "listen_port": row.listen_port,
        "servers": views,
        "experimental_note": "WireGuard mesh between the servers of this panel (P21.S02).",
    })))
}

/// Request body of POST /mesh/preflight.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct PreflightRequest {
    /// The server to check. None checks every server and answers per server.
    pub server_id: Option<String>,
    /// UDP listen port to check for. None is the mesh default.
    pub listen_port: Option<u16>,
}

/// One server's preflight verdict.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PreflightAnswer {
    /// Check name.
    pub name: String,
    /// Whether it passed.
    pub ok: bool,
    /// Why it failed, where it did.
    pub message: String,
}

/// POST /mesh/preflight: what is missing on a server (or every server)
/// before the mesh can be set up there.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mesh/preflight",
    operation_id = "mesh_preflight",
    tag = "mesh",
    request_body = PreflightRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn preflight(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<PreflightRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_host(
        &auth,
        &state.db,
        body.server_id.as_deref().filter(|id| !id.trim().is_empty()),
    )
    .await?;
    let port = body.listen_port.unwrap_or(MESH_LISTEN_PORT);
    let targets: Vec<String> =
        match body.server_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(id) => {
                find_server_by_id(&state.db, id)
                    .await?
                    .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
                vec![id.to_owned()]
            }
            None => server::Entity::find()
                .all(&state.db)
                .await?
                .into_iter()
                .map(|s| s.server_id)
                .collect(),
        };
    let mut per_server = Vec::new();
    for id in targets {
        let ctx = state.resolve_server(Some(&id)).await?;
        let checks = mesh_ops::preflight(&ctx, port).await;
        ctx.close().await;
        per_server.push(serde_json::json!({
            "server_id": id,
            "ok": preflight_ok(&checks),
            "checks": checks.iter().map(|c| PreflightAnswer {
                name: c.name.clone(),
                ok: c.ok,
                message: c.message.clone(),
            }).collect::<Vec<_>>(),
        }));
    }
    Ok(Json(serde_json::json!({ "listen_port": port, "servers": per_server })))
}

/// Request body of POST /mesh/enable.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct EnableMeshRequest {
    /// UDP listen port, 1024 to 65535. None keeps the stored one.
    pub listen_port: Option<u16>,
}

/// POST /mesh/enable: allocate addresses, gather public keys, and write
/// every server's WireGuard config through its ServerContext. A preflight
///
/// failure anywhere stops the whole setup with the reasons, and nothing
/// is written (the acceptance line of P21.S02).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mesh/enable",
    operation_id = "mesh_enable",
    tag = "mesh",
    request_body = EnableMeshRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn enable(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<EnableMeshRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let row = mesh_row(&state).await?;
    let listen_port = body
        .listen_port
        .unwrap_or_else(|| u16::try_from(row.listen_port).unwrap_or(MESH_LISTEN_PORT));
    if !(1024..=65535).contains(&listen_port) {
        return Err(refused(
            "listen_port",
            format!("listen_port must be from 1024 to 65535: {listen_port}"),
        ));
    }
    let servers = server::Entity::find().all(&state.db).await?;
    if servers.is_empty() {
        return Err(refused(
            "servers",
            "there is no remote server to mesh: add one first (the local host is not a mesh peer)"
                .to_owned(),
        ));
    }

    // Phase 1: preflight everywhere. Any failure stops the setup.
    let mut failures: Vec<String> = Vec::new();
    let mut facts_by_server = Vec::new();
    for server_row in &servers {
        let ctx = state.resolve_server(Some(&server_row.server_id)).await?;
        let facts = mesh_ops::facts(&ctx, listen_port).await;
        ctx.close().await;
        let checks = mesh_preflight(&facts);
        facts_by_server.push((server_row.server_id.clone(), checks));
    }
    for (server_id, checks) in &facts_by_server {
        if !preflight_ok(checks) {
            for check in checks.iter().filter(|c| !c.ok) {
                failures.push(format!("{server_id}: {}: {}", check.name, check.message));
            }
        }
    }
    if !failures.is_empty() {
        return Err(ApiError::Validation {
            fields: std::collections::HashMap::from([("mesh".to_owned(), failures)]),
        });
    }

    // Phase 2: keys and addresses.
    let mut taken: Vec<Ipv4Addr> = servers
        .iter()
        .filter_map(|s| s.mesh_ip.as_deref().and_then(|ip| ip.parse::<Ipv4Addr>().ok()))
        .collect();
    let mut peers: Vec<MeshPeer> = Vec::new();
    let mut prepared: Vec<(server::Model, Ipv4Addr, String)> = Vec::new();
    for server_row in &servers {
        let parsed_ip = server_row
            .mesh_ip
            .as_deref()
            .and_then(|raw| raw.parse::<Ipv4Addr>().ok())
            .filter(|ip| is_mesh_ip(*ip));
        let ip = if let Some(ip) = parsed_ip {
            ip
        } else {
            let allocated = allocate_mesh_ip(&taken)
                .ok_or_else(|| ApiError::Conflict("the mesh address pool is full".to_owned()))?;
            taken.push(allocated);
            allocated
        };
        let public_key = if let Some(key) =
            server_row.mesh_public_key.as_deref().filter(|k| !k.trim().is_empty())
        {
            key.trim().to_owned()
        } else {
            let ctx = state.resolve_server(Some(&server_row.server_id)).await?;
            let made = mesh_ops::ensure_public_key(&ctx).await;
            ctx.close().await;
            made.map_err(|e| ApiError::Upstream(format!("server {}: {e}", server_row.server_id)))?
        };
        peers.push(MeshPeer {
            server_id: server_row.server_id.clone(),
            public_key: public_key.clone(),
            mesh_ip: ip,
            endpoint: Some(server_row.ip_address.clone()),
        });
        prepared.push((server_row.clone(), ip, public_key));
    }

    // Phase 3: write configs. Each server gets every peer but itself.
    let mut applied: Vec<String> = Vec::new();
    for (server_row, ip, public_key) in &prepared {
        let others: Vec<MeshPeer> =
            peers.iter().filter(|p| p.server_id != server_row.server_id).cloned().collect();
        let ctx = state.resolve_server(Some(&server_row.server_id)).await?;
        let applied_now = mesh_ops::apply(&ctx, *ip, listen_port, &others).await;
        ctx.close().await;
        applied_now
            .map_err(|e| ApiError::Upstream(format!("server {}: {e}", server_row.server_id)))?;
        let mut active: server::ActiveModel = server_row.clone().into();
        active.mesh_ip = Set(Some(ip.to_string()));
        active.mesh_public_key = Set(Some(public_key.clone()));
        active.mesh_enabled = Set(true);
        active.update(&state.db).await?;
        applied.push(server_row.server_id.clone());
    }

    let mut active_row: wireguard_mesh::ActiveModel = row.into();
    active_row.enabled = Set(true);
    active_row.listen_port = Set(i32::from(listen_port));
    active_row.updated_at = Set(now());
    active_row.update(&state.db).await?;
    Ok(Json(serde_json::json!({
        "enabled": true,
        "listen_port": listen_port,
        "servers": applied,
        "message": "The WireGuard mesh is up on every server. Service names now resolve over it (see GET /mesh/service-dns).",
    })))
}

/// Request body of POST /mesh/disable.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct DisableMeshRequest {
    /// Has to be true: every mesh config is removed from every server.
    pub confirm: bool,
}

/// POST /mesh/disable: wg-quick down and every config removed, on every
/// server. Addresses stay allocated in the panel so re-enabling is stable.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/mesh/disable",
    operation_id = "mesh_disable",
    tag = "mesh",
    request_body = DisableMeshRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn disable(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<DisableMeshRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    if !body.confirm {
        return Err(refused(
            "confirm",
            "must be true: every mesh config is removed from every server".to_owned(),
        ));
    }
    let servers = server::Entity::find().all(&state.db).await?;
    let mut removed: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    for server_row in &servers {
        match state.resolve_server(Some(&server_row.server_id)).await {
            Ok(ctx) => {
                match mesh_ops::disable(&ctx).await {
                    Ok(()) => removed.push(server_row.server_id.clone()),
                    Err(e) => warnings.push(format!("{}: {e}", server_row.server_id)),
                }
                ctx.close().await;
            }
            Err(e) => warnings.push(format!("{}: {e}", server_row.server_id)),
        }
        let mut active: server::ActiveModel = server_row.clone().into();
        active.mesh_enabled = Set(false);
        let _ = active.update(&state.db).await;
    }
    let row = mesh_row(&state).await?;
    let mut active_row: wireguard_mesh::ActiveModel = row.into();
    active_row.enabled = Set(false);
    active_row.updated_at = Set(now());
    active_row.update(&state.db).await?;
    Ok(Json(serde_json::json!({
        "enabled": false,
        "removed_from": removed,
        "warnings": warnings,
    })))
}

/// GET /mesh/service-dns: the logical name of every application on a meshed
/// server, resolving to that server's mesh address.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/mesh/service-dns",
    operation_id = "mesh_service_dns_list",
    tag = "mesh",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn service_dns_list(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let servers = server::Entity::find().all(&state.db).await?;
    let mesh_ip_of: std::collections::HashMap<String, String> = servers
        .iter()
        .filter_map(|s| s.mesh_ip.clone().map(|ip| (s.server_id.clone(), ip)))
        .collect();
    let apps = application::Entity::find()
        .filter(application::Column::ServerId.is_not_null())
        .all(&state.db)
        .await?;
    let mut entries = Vec::new();
    for app in &apps {
        let Some(server_id) = app.server_id.as_deref() else { continue };
        let Some(ip) = mesh_ip_of.get(server_id) else { continue };
        entries.push(serde_json::json!({
            "service": app.app_name,
            "logical_name": service_logical_name(&app.app_name),
            "mesh_ip": ip,
            "server_id": server_id,
        }));
    }
    Ok(Json(serde_json::json!({ "entries": entries, "suffix": "mesh.oxploy.internal" })))
}

/// Request body of POST /servers/{id}/mesh/service-dns.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ApplyServiceDnsRequest {
    /// (service, mesh_ip) pairs to publish in this server's /etc/hosts.
    pub entries: Vec<ServiceDnsEntry>,
}

/// One service-DNS entry.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceDnsEntry {
    /// Service label.
    pub service: String,
    /// Mesh address it resolves to.
    pub mesh_ip: String,
}

/// POST /servers/{id}/mesh/service-dns: publish logical names in this
/// server's hosts file, replacing the managed block whole.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/mesh/service-dns",
    operation_id = "mesh_service_dns_apply",
    tag = "mesh",
    params(("id" = String, Path)),
    request_body = ApplyServiceDnsRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn service_dns_apply(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ApplyServiceDnsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    let server_row = find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    let mut entries: Vec<(String, Ipv4Addr)> = Vec::new();
    for entry in &body.entries {
        if !is_valid_service_label(&entry.service) {
            return Err(refused(
                "service",
                format!("not a valid service label: {:?}", entry.service),
            ));
        }
        let ip: Ipv4Addr = entry
            .mesh_ip
            .parse()
            .map_err(|_| refused("mesh_ip", format!("not an IPv4 address: {:?}", entry.mesh_ip)))?;
        if !is_mesh_ip(ip) {
            return Err(refused("mesh_ip", format!("{ip} is not in the mesh pool (10.99.0.0/16)")));
        }
        entries.push((entry.service.clone(), ip));
    }
    let ctx = state.resolve_server(Some(&server_row.server_id)).await?;
    let applied = mesh_ops::apply_service_dns(&ctx, &entries).await;
    ctx.close().await;
    applied.map_err(|e| ApiError::Upstream(format!("service DNS could not be written: {e}")))?;
    Ok(Json(serde_json::json!({
        "server_id": id,
        "entries": entries.iter().map(|(service, ip)| serde_json::json!({
            "service": service,
            "logical_name": service_logical_name(service),
            "mesh_ip": ip.to_string(),
        })).collect::<Vec<_>>(),
    })))
}
