//! Managed Docker network endpoints (DB-backed).
//!
//! Maps to: dokploy/packages/server/src/api/routers/network.ts
//!           dokploy/packages/server/src/db/schema/network.ts
//!
//! Networks are stored in the `network` table (schema-parity batch A) and
//! materialized in Docker on creation. Listing reflects the LIVE Docker
//! networks (the table is reconciled against the daemon on every list, so
//! rows always have a resolvable `network_id`); sync imports daemon networks
//! missing from the table and prunes rows whose Docker network is gone;
//! resync recreates missing Docker networks from the stored rows; remove
//! deletes from both Docker and the database.
//!
//! Daemon-side operations route through [`oxploy_infra::server::ServerContext`]
//! for the network's owning `server_id` (or the optional `?server_id=` query
//! selector on list/import/sync endpoints).

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::docker::ServerQuery;
use crate::state::AppState;
use crate::tenancy;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::NetworkDriver;
use oxploy_infra::server::is_local_server_id;
use sea_orm::prelude::Uuid;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tracing::instrument;

fn canonical_server_id(server_id: Option<&str>) -> Option<String> {
    if is_local_server_id(server_id) { None } else { server_id.map(str::to_owned) }
}

/// Deserialize a nullable patch field where omitted (`None`), explicit `null`
/// (`Some(None)`), and a value (`Some(Some(v))`) are distinct.
#[allow(clippy::option_option)]
pub(crate) fn deserialize_nullable_string<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}

/// Validate a resource's `(server_id, network_id)` target pair (RUN-024).
///
/// Returns `(effective_server_id, effective_network_id)` where:
/// - `network_id` must refer to an existing non-system row in `network`.
/// - If `explicit_server_id` is supplied, it must match the network's owning
///   server (`None` / `"local"` for local, or matching remote `server_id`).
/// - If `explicit_server_id` is omitted and the resource is not yet bound to a
///   remote server, a remote network's `server_id` is inherited automatically.
/// - Otherwise a mismatch between the resource's server and the network's
///   server fails with HTTP 422.
pub(crate) async fn resolve_and_validate_target_network(
    db: &sea_orm::DatabaseConnection,
    explicit_server_id: Option<&str>,
    current_server_id: Option<&str>,
    network_id: Option<&str>,
) -> Result<(Option<String>, Option<String>), ApiError> {
    let trimmed_network_id = network_id.map(str::trim).filter(|s| !s.is_empty());

    let Some(net_id) = trimmed_network_id else {
        let effective_server = match explicit_server_id {
            Some(s) => canonical_server_id(Some(s)),
            None => canonical_server_id(current_server_id),
        };
        return Ok((effective_server, None));
    };

    let row = oxploy_infra::db::entities::network::Entity::find_by_id(net_id)
        .one(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load network {net_id}: {e}")))?
        .ok_or_else(|| {
            super::field_validation_error("network_id", format!("network {net_id} not found"))
        })?;

    if oxploy_domain::is_system_docker_network(&row.name) {
        return Err(super::field_validation_error(
            "network_id",
            format!("system network '{}' cannot be used as a deploy target", row.name),
        ));
    }

    let net_server = canonical_server_id(row.server_id.as_deref());
    let effective_server = if let Some(raw_srv) = explicit_server_id {
        let req_server = canonical_server_id(Some(raw_srv));
        if req_server != net_server {
            return Err(super::field_validation_error(
                "network_id",
                format!(
                    "network '{}' ({net_id}) belongs to {}, not {}; select a network on the target server or clear network_id",
                    row.name,
                    net_server.as_deref().unwrap_or("the local server"),
                    req_server.as_deref().unwrap_or("the local server"),
                ),
            ));
        }
        req_server
    } else {
        let existing_server = canonical_server_id(current_server_id);
        if existing_server == net_server {
            existing_server
        } else if existing_server.is_none() && net_server.is_some() {
            net_server
        } else {
            return Err(super::field_validation_error(
                "network_id",
                format!(
                    "network '{}' ({net_id}) belongs to {}, not {}; update server_id or choose a network on the same server",
                    row.name,
                    net_server.as_deref().unwrap_or("the local server"),
                    existing_server.as_deref().unwrap_or("the local server"),
                ),
            ));
        }
    };

    Ok((effective_server, Some(row.network_id)))
}

/// Whether a daemon network name is one of Docker's built-in system networks.
fn is_system_network(name: &str) -> bool {
    oxploy_domain::is_system_docker_network(name)
}

/// Response shape for a managed network row.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct NetworkResponse {
    pub network_id: String,
    pub name: String,
    pub docker_id: Option<String>,
    pub driver: String,
    pub internal: bool,
    pub attachable: bool,
    pub server_id: Option<String>,
    pub organization_id: String,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::network::Model> for NetworkResponse {
    fn from(m: oxploy_infra::db::entities::network::Model) -> Self {
        Self {
            network_id: m.network_id,
            name: m.name,
            docker_id: m.docker_id,
            driver: match m.driver {
                NetworkDriver::Bridge => "bridge".to_string(),
                NetworkDriver::Overlay => "overlay".to_string(),
            },
            internal: m.internal,
            attachable: m.attachable,
            server_id: m.server_id,
            organization_id: m.organization_id,
            created_at: m.created_at,
        }
    }
}

/// List networks as they exist in Docker right now.
///
/// Reconciles the managed table against the daemon (new daemon networks are
/// imported; stale rows keep their `network_id` so inspect/remove stay
/// resolvable).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/networks",
    operation_id = "network_list_networks",
    tag = "network",
    params(ServerQuery),
    responses((status = OK, body = Vec<NetworkResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_networks(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<Vec<NetworkResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    let whole_host =
        match tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await {
            Ok(()) => true,
            Err(ApiError::Forbidden(_)) => false,
            Err(error) => return Err(error),
        };
    let target_server_id = canonical_server_id(server.server_id.as_deref());
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let list_res = ctx.docker().list_networks().await;
    ctx.close().await;
    let docker_networks =
        list_res.map_err(|e| ApiError::Upstream(format!("failed to list docker networks: {e}")))?;

    let mut responses = Vec::with_capacity(docker_networks.len());
    for net in docker_networks {
        let Some(name) = net.name.clone() else { continue };
        // Never expose/import the daemon's built-in system networks.
        if is_system_network(&name) {
            continue;
        }
        if !whole_host && !owns_network(&state, &auth, &name, target_server_id.as_deref()).await? {
            continue;
        }
        let row = upsert_network_row(
            &state,
            &name,
            net.id.clone(),
            net.driver.as_deref().unwrap_or("bridge"),
            net.internal.unwrap_or(false),
            net.attachable.unwrap_or(false),
            net.enable_ipv6.unwrap_or(false),
            target_server_id.as_deref(),
        )
        .await?;
        responses.push(NetworkResponse {
            network_id: row.network_id,
            name: row.name,
            docker_id: net.id.or(row.docker_id),
            driver: net.driver.unwrap_or_else(|| "bridge".to_string()),
            internal: net.internal.unwrap_or(row.internal),
            attachable: net.attachable.unwrap_or(row.attachable),
            server_id: row.server_id,
            organization_id: row.organization_id,
            created_at: row.created_at,
        });
    }
    Ok(Json(responses))
}

async fn owns_network(
    state: &AppState,
    auth: &AuthUser,
    name: &str,
    server_id: Option<&str>,
) -> Result<bool, ApiError> {
    use oxploy_infra::db::entities::network;
    let query = network::Entity::find().filter(network::Column::Name.eq(name));
    let query = match server_id {
        Some(id) => query.filter(network::Column::ServerId.eq(id)),
        None => query.filter(network::Column::ServerId.is_null()),
    };
    Ok(query
        .one(&state.db)
        .await?
        .is_some_and(|row| tenancy::sees_org(auth, Some(&row.organization_id))))
}

async fn default_organization_id(state: &AppState) -> Result<String, ApiError> {
    oxploy_infra::db::entities::organization::Entity::find()
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load organization: {e}")))?
        .map(|org| org.id)
        .ok_or_else(|| {
            ApiError::BadRequest("no organization exists to attach the network to".to_string())
        })
}

/// Find the managed row for `name`, importing or refreshing it so the
/// daemon-side state and the table agree.
#[allow(clippy::too_many_arguments)]
async fn upsert_network_row(
    state: &AppState,
    name: &str,
    docker_id: Option<String>,
    driver: &str,
    internal: bool,
    attachable: bool,
    enable_ipv6: bool,
    server_id: Option<&str>,
) -> Result<oxploy_infra::db::entities::network::Model, ApiError> {
    let query = oxploy_infra::db::entities::network::Entity::find()
        .filter(oxploy_infra::db::entities::network::Column::Name.eq(name));
    let query = match server_id {
        Some(sid) => query.filter(oxploy_infra::db::entities::network::Column::ServerId.eq(sid)),
        None => query.filter(oxploy_infra::db::entities::network::Column::ServerId.is_null()),
    };
    let existing = query
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load network row: {e}")))?;

    let now = chrono::Utc::now().to_rfc3339();
    if let Some(model) = existing {
        let needs_update = model
            .docker_id
            .as_deref()
            .is_some_and(|id| docker_id.as_deref().is_some_and(|new_id| new_id != id));
        if needs_update {
            let mut active: oxploy_infra::db::entities::network::ActiveModel = model.into();
            active.docker_id = Set(docker_id);
            active
                .update(&state.db)
                .await
                .map_err(|e| ApiError::Internal(format!("failed to sync network row: {e}")))
        } else {
            Ok(model)
        }
    } else {
        let driver_enum = match driver {
            "overlay" => NetworkDriver::Overlay,
            _ => NetworkDriver::Bridge,
        };
        let active = oxploy_infra::db::entities::network::ActiveModel {
            network_id: Set(format!("net_{}", Uuid::new_v4().simple())),
            name: Set(name.to_string()),
            docker_id: Set(docker_id),
            driver: Set(driver_enum),
            internal: Set(internal),
            attachable: Set(attachable),
            enable_ipv4: Set(true),
            enable_ipv6: Set(enable_ipv6),
            mtu: Set(None),
            ipam: Set(None),
            created_at: Set(now),
            organization_id: Set(default_organization_id(state).await?),
            server_id: Set(server_id.map(str::to_owned)),
        };
        active
            .insert(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to persist network: {e}")))
    }
}

/// Request body for creating a managed network.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateNetworkRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    /// `bridge` or `overlay`. When omitted, defaults to `overlay` on Swarm
    /// servers (if Swarm is active) and `bridge` on Standalone servers.
    #[serde(default)]
    #[garde(skip)]
    pub driver: Option<String>,
    #[serde(default)]
    #[garde(skip)]
    pub internal: bool,
    #[serde(default)]
    #[garde(skip)]
    pub attachable: bool,
    #[serde(default)]
    #[garde(skip)]
    pub organization_id: String,
    #[garde(skip)]
    pub server_id: Option<String>,
}

/// Create a managed network: DB row + Docker network, and connect the
/// server's reverse proxy container to it automatically (RUN-024).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/networks",
    operation_id = "network_create_network",
    tag = "network",
    request_body = CreateNetworkRequest,
    responses((status = OK, body = NetworkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateNetworkRequest>,
) -> Result<Json<NetworkResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Docker)?;
    tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;
    if let Some(server_id) = tenancy::named_server(body.server_id.as_deref()) {
        tenancy::require_server(&auth, &state.db, server_id).await?;
    }
    body.validate()?;

    if let Err(msg) = oxploy_domain::validate_docker_network_name(&body.name) {
        return Err(super::field_validation_error("name", msg));
    }

    // 1. Resolve the target server and default driver for its runtime target.
    let target_server_id = canonical_server_id(body.server_id.as_deref());
    let ctx = state.resolve_server(body.server_id.as_deref()).await?;

    let driver_str = match body.driver.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some("bridge") => "bridge",
        Some("overlay") => "overlay",
        Some(other) => {
            ctx.close().await;
            return Err(ApiError::BadRequest(format!(
                "unknown network driver '{other}' (bridge|overlay)"
            )));
        }
        None => match ctx.runtime_target() {
            oxploy_domain::RuntimeTarget::Standalone => "bridge",
            oxploy_domain::RuntimeTarget::Swarm => {
                if ctx.docker().is_swarm_active().await.unwrap_or(false) {
                    "overlay"
                } else {
                    "bridge"
                }
            }
        },
    };
    let driver = match driver_str {
        "overlay" => NetworkDriver::Overlay,
        _ => NetworkDriver::Bridge,
    };
    let effective_attachable = body.attachable || matches!(driver, NetworkDriver::Overlay);

    // 2. Ensure the network exists in Docker on the target server and join the proxy to it.
    let docker_id_res = ctx
        .docker()
        .ensure_network(&body.name, driver_str, body.internal, effective_attachable)
        .await
        .map_err(|e| ApiError::Upstream(format!("failed to create network: {e}")));
    if docker_id_res.is_ok() {
        ctx.docker().connect_proxy_containers_to_network(&body.name).await;
    }
    ctx.close().await;
    let docker_id = docker_id_res?;

    // 3. Persist the row idempotently per (name, server_id) (falling back to the
    // default org when the request does not carry a valid organization_id).
    let existing_query = oxploy_infra::db::entities::network::Entity::find()
        .filter(oxploy_infra::db::entities::network::Column::Name.eq(&body.name));
    let existing_query = match target_server_id.as_deref() {
        Some(sid) => {
            existing_query.filter(oxploy_infra::db::entities::network::Column::ServerId.eq(sid))
        }
        None => {
            existing_query.filter(oxploy_infra::db::entities::network::Column::ServerId.is_null())
        }
    };
    if let Some(existing) = existing_query
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to check existing network: {e}")))?
    {
        tenancy::require_org(&auth, Some(&existing.organization_id), "network")?;
        let mut active: oxploy_infra::db::entities::network::ActiveModel = existing.into();
        if docker_id.is_some() {
            active.docker_id = Set(docker_id);
        }
        let updated = active
            .update(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to update network: {e}")))?;
        return Ok(Json(NetworkResponse::from(updated)));
    }

    let organization_id =
        tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;
    let now = chrono::Utc::now().to_rfc3339();
    let active = oxploy_infra::db::entities::network::ActiveModel {
        network_id: Set(format!("net_{}", Uuid::new_v4().simple())),
        name: Set(body.name.clone()),
        docker_id: Set(docker_id),
        driver: Set(driver),
        internal: Set(body.internal),
        attachable: Set(effective_attachable),
        enable_ipv4: Set(true),
        enable_ipv6: Set(false),
        mtu: Set(None),
        ipam: Set(None),
        created_at: Set(now),
        organization_id: Set(organization_id),
        server_id: Set(target_server_id),
    };
    let model = active
        .insert(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to persist network: {e}")))?;

    Ok(Json(NetworkResponse::from(model)))
}

/// Import an existing Docker network into the managed table.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/networks/import/{name}",
    operation_id = "network_import_network",
    tag = "network",
    params(ServerQuery, ("name" = String, Path)),
    responses((status = OK, body = NetworkResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_network(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<NetworkResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;

    if let Err(msg) = oxploy_domain::validate_docker_network_name(&name) {
        return Err(super::field_validation_error("name", msg));
    }

    let target_server_id = canonical_server_id(server.server_id.as_deref());
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let inspect_res = ctx.docker().inspect_network(&name).await;
    if inspect_res.is_ok() {
        ctx.docker().connect_proxy_containers_to_network(&name).await;
    }
    ctx.close().await;
    let inspect = inspect_res
        .map_err(|e| ApiError::NotFound(format!("docker network {name} not found: {e}")))?;

    let driver = inspect.driver.as_deref().unwrap_or("bridge");
    let driver_enum = match driver {
        "overlay" => NetworkDriver::Overlay,
        _ => NetworkDriver::Bridge,
    };

    let now = chrono::Utc::now().to_rfc3339();
    let active = oxploy_infra::db::entities::network::ActiveModel {
        network_id: Set(format!("net_{}", Uuid::new_v4().simple())),
        name: Set(name.clone()),
        docker_id: Set(inspect.id.clone()),
        driver: Set(driver_enum),
        internal: Set(inspect.internal.unwrap_or(false)),
        attachable: Set(inspect.attachable.unwrap_or(false)),
        enable_ipv4: Set(true),
        enable_ipv6: Set(inspect.enable_ipv6.unwrap_or(false)),
        mtu: Set(None),
        ipam: Set(inspect.ipam.as_ref().and_then(|ipam| serde_json::to_value(ipam).ok())),
        created_at: Set(now),
        organization_id: Set(tenancy::target_org(&auth, &state.db, None).await?),
        server_id: Set(target_server_id),
    };
    let model = active
        .insert(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to persist network: {e}")))?;

    Ok(Json(NetworkResponse::from(model)))
}

/// Sync all managed networks: refresh `dockerId` from the daemon and drop
/// rows whose Docker network no longer exists (resync keeps them).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/networks/sync",
    operation_id = "network_sync_networks",
    tag = "network",
    params(ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn sync_networks(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    sync_networks_inner(&state, server.server_id.as_deref(), true).await
}

/// Resync all managed networks: refresh `dockerId`, recreate missing Docker
/// networks from the stored row.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/networks/resync",
    operation_id = "network_resync_networks",
    tag = "network",
    params(ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn resync_networks(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    sync_networks_inner(&state, server.server_id.as_deref(), false).await
}

/// Shared sync logic. First, daemon networks missing from the table are
/// imported (counted in `synced`). Then each stored row is reconciled: when
/// `prune_missing` is set, rows whose Docker network is gone are deleted
/// from the table; otherwise the Docker network is recreated from the row.
async fn sync_networks_inner(
    state: &AppState,
    server_id: Option<&str>,
    prune_missing: bool,
) -> Result<Json<serde_json::Value>, ApiError> {
    let target_server_id = canonical_server_id(server_id);
    let ctx = state.resolve_server(server_id).await?;
    let outcome =
        sync_networks_with_context(state, &ctx, target_server_id.as_deref(), prune_missing).await;
    ctx.close().await;
    outcome
}

async fn sync_networks_with_context(
    state: &AppState,
    ctx: &oxploy_infra::server::ServerContext,
    target_server_id: Option<&str>,
    prune_missing: bool,
) -> Result<Json<serde_json::Value>, ApiError> {
    let docker_networks = ctx
        .docker()
        .list_networks()
        .await
        .map_err(|e| ApiError::Upstream(format!("failed to list docker networks: {e}")))?;

    let mut synced = 0usize;
    let mut recreated = 0usize;
    let mut pruned = 0usize;

    // 1. Import daemon networks that are not managed yet (skipping the
    // daemon's built-in system networks — they are not manageable).
    let mut managed_names = Vec::with_capacity(docker_networks.len());
    for net in &docker_networks {
        let Some(name) = net.name.clone() else { continue };
        if is_system_network(&name) {
            continue;
        }
        managed_names.push(name.clone());
        let query = oxploy_infra::db::entities::network::Entity::find()
            .filter(oxploy_infra::db::entities::network::Column::Name.eq(&name));
        let query = match target_server_id {
            Some(sid) => {
                query.filter(oxploy_infra::db::entities::network::Column::ServerId.eq(sid))
            }
            None => query.filter(oxploy_infra::db::entities::network::Column::ServerId.is_null()),
        };
        let known = query
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to load network row: {e}")))?;
        if known.is_none() {
            upsert_network_row(
                state,
                &name,
                net.id.clone(),
                net.driver.as_deref().unwrap_or("bridge"),
                net.internal.unwrap_or(false),
                net.attachable.unwrap_or(false),
                net.enable_ipv6.unwrap_or(false),
                target_server_id,
            )
            .await?;
            synced += 1;
        }
    }

    // 2. Reconcile stored rows for this server against the daemon.
    let rows_query = oxploy_infra::db::entities::network::Entity::find();
    let rows_query = match target_server_id {
        Some(sid) => {
            rows_query.filter(oxploy_infra::db::entities::network::Column::ServerId.eq(sid))
        }
        None => rows_query.filter(oxploy_infra::db::entities::network::Column::ServerId.is_null()),
    };
    let rows = rows_query
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list networks: {e}")))?;

    for row in rows {
        let docker_network = ctx.docker().inspect_network(&row.name).await;
        match docker_network {
            Ok(inspect) => {
                if row.docker_id.as_deref() != inspect.id.as_deref() {
                    let mut active: oxploy_infra::db::entities::network::ActiveModel = row.into();
                    active.docker_id = Set(inspect.id);
                    active
                        .update(&state.db)
                        .await
                        .map_err(|e| ApiError::Internal(format!("failed to sync network: {e}")))?;
                }
                synced += 1;
            }
            Err(_) if prune_missing => {
                // Only prune rows whose network is really gone from the
                // daemon (not freshly imported ones, which inspect fine).
                if !managed_names.contains(&row.name) {
                    oxploy_infra::db::entities::network::Entity::delete_by_id(
                        row.network_id.clone(),
                    )
                    .exec(&state.db)
                    .await
                    .map_err(|e| ApiError::Internal(format!("failed to prune network: {e}")))?;
                    pruned += 1;
                }
            }
            Err(_) => {
                let driver = match row.driver {
                    NetworkDriver::Overlay => "overlay",
                    NetworkDriver::Bridge => "bridge",
                };
                ctx.docker()
                    .ensure_network(&row.name, driver, row.internal, row.attachable)
                    .await
                    .map_err(|e| ApiError::Upstream(format!("failed to recreate network: {e}")))?;
                ctx.docker().connect_proxy_containers_to_network(&row.name).await;
                recreated += 1;
            }
        }
    }

    Ok(Json(serde_json::json!({
        "synced": synced,
        "recreated": recreated,
        "pruned": pruned,
    })))
}

/// Remove a managed network from Docker and the database.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/networks/{id}",
    operation_id = "network_remove_network",
    tag = "network",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;

    let row = oxploy_infra::db::entities::network::Entity::find_by_id(&id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load network: {e}")))?
        .ok_or_else(|| ApiError::NotFound(format!("network {id} not found")))?;

    // Belt-and-braces: never remove a daemon built-in network, even if a
    // legacy row for one exists (pre-filter installs).
    if is_system_network(&row.name) {
        return Err(ApiError::BadRequest(format!(
            "refusing to remove Docker system network {}",
            row.name
        )));
    }

    // Docker first on the owning server; disconnect proxy containers first so
    // an unused network does not fail removal due to proxy endpoints.
    let ctx = state.resolve_server(row.server_id.as_deref()).await?;
    let remove_res = if ctx.docker().inspect_network(&row.name).await.is_ok() {
        ctx.docker().disconnect_proxy_containers_from_network(&row.name).await;
        ctx.docker()
            .remove_network(&row.name)
            .await
            .map_err(|e| ApiError::Upstream(format!("failed to remove docker network: {e}")))
    } else {
        Ok(())
    };
    ctx.close().await;
    remove_res?;

    oxploy_infra::db::entities::network::Entity::delete_by_id(row.network_id.clone())
        .exec(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to delete network row: {e}")))?;

    Ok(Json(serde_json::json!({"ok": true})))
}

/// A network as Docker describes it, in the names of Oxploy (DCK-011).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct NetworkDetail {
    /// Name of the network.
    pub name: String,
    /// ID Docker gave the network.
    pub id: Option<String>,
    /// `bridge` or `overlay`.
    pub driver: Option<String>,
    /// `local`, `swarm` or `global`.
    pub scope: Option<String>,
    /// Whether standalone containers may join it.
    pub attachable: Option<bool>,
    /// Whether it is cut off from the outside.
    pub internal: Option<bool>,
    /// Whether it is the routing mesh of Swarm.
    pub ingress: Option<bool>,
    /// Whether it is only a configuration for other networks.
    pub config_only: Option<bool>,
    /// How its addresses are handed out.
    pub ipam: IpamSummary,
    /// The containers attached to it.
    pub containers: Vec<ContainerEndpoint>,
    /// Labels of the network.
    pub labels: HashMap<String, String>,
    /// Options of its driver.
    pub options: HashMap<String, String>,
    /// When it was made, as Docker says.
    pub created: Option<String>,
}

/// How a network hands out its addresses.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct IpamSummary {
    /// Driver of the address management.
    pub driver: Option<String>,
    /// One entry per subnet.
    pub configs: Vec<IpamConfigEntry>,
}

/// One subnet of a network.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct IpamConfigEntry {
    /// The subnet.
    pub subnet: Option<String>,
    /// Its gateway.
    pub gateway: Option<String>,
    /// The part of the subnet Docker hands out from.
    pub ip_range: Option<String>,
}

/// A container attached to a network.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ContainerEndpoint {
    /// ID of the container.
    pub container_id: String,
    /// Name of the container, where Docker says it.
    pub name: Option<String>,
    /// ID of its endpoint on the network.
    pub endpoint_id: Option<String>,
    /// Its address on the link.
    pub mac_address: Option<String>,
    /// Its IPv4 address.
    pub ipv4_address: Option<String>,
    /// Its IPv6 address.
    pub ipv6_address: Option<String>,
}

impl NetworkDetail {
    /// Build the detail from what the daemon said.
    fn from_inspect(net: bollard::models::NetworkInspect) -> Self {
        let ipam = IpamSummary {
            driver: net.ipam.as_ref().and_then(|ipam| ipam.driver.clone()),
            configs: net.ipam.as_ref().and_then(|ipam| ipam.config.as_ref()).map_or_else(
                Vec::new,
                |configs| {
                    configs
                        .iter()
                        .map(|entry| IpamConfigEntry {
                            subnet: entry.subnet.clone(),
                            gateway: entry.gateway.clone(),
                            ip_range: entry.ip_range.clone(),
                        })
                        .collect()
                },
            ),
        };
        let mut containers: Vec<ContainerEndpoint> = net
            .containers
            .iter()
            .flatten()
            .map(|(id, ep)| ContainerEndpoint {
                container_id: id.clone(),
                name: ep.name.clone(),
                endpoint_id: ep.endpoint_id.clone(),
                mac_address: ep.mac_address.clone(),
                ipv4_address: ep.ipv4_address.clone(),
                ipv6_address: ep.ipv6_address.clone(),
            })
            .collect();
        containers.sort_by(|a, b| a.container_id.cmp(&b.container_id));
        Self {
            name: net.name.unwrap_or_default(),
            id: net.id,
            driver: net.driver,
            scope: net.scope,
            attachable: net.attachable,
            internal: net.internal,
            ingress: net.ingress,
            config_only: net.config_only,
            ipam,
            containers,
            labels: net.labels.unwrap_or_default(),
            options: net.options.unwrap_or_default(),
            created: net.created.map(|created| created.to_string()),
        }
    }
}

/// Load the row of a managed network, or answer `404`.
async fn load_network(
    state: &AppState,
    id: &str,
) -> Result<oxploy_infra::db::entities::network::Model, ApiError> {
    oxploy_infra::db::entities::network::Entity::find_by_id(id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load network: {e}")))?
        .ok_or_else(|| ApiError::NotFound(format!("network {id} not found")))
}

/// Answer `400` for a daemon built-in network, even where a legacy row of one exists.
fn refuse_system_network(name: &str) -> Result<(), ApiError> {
    if is_system_network(name) {
        return Err(ApiError::BadRequest(format!(
            "refusing to change Docker system network {name}"
        )));
    }
    Ok(())
}

/// Inspect a managed network's Docker-side state.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/networks/{id}",
    operation_id = "network_inspect_network",
    tag = "network",
    params(("id" = String, Path)),
    responses((status = OK, body = NetworkDetail)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn inspect_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<NetworkDetail>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let row = load_network(&state, &id).await?;
    let ctx = state.resolve_server(row.server_id.as_deref()).await?;
    let inspect_res = ctx.docker().inspect_network(&row.name).await;
    ctx.close().await;
    let inspect =
        inspect_res.map_err(|e| ApiError::Upstream(format!("failed to inspect network: {e}")))?;
    Ok(Json(NetworkDetail::from_inspect(inspect)))
}

/// Request body for connecting a container to a network.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ConnectNetworkRequest {
    /// ID or name of the container.
    #[garde(length(min = 1, max = 255))]
    pub container_id: String,
    /// Other names the container answers to on this network.
    #[serde(default)]
    #[garde(skip)]
    pub aliases: Option<Vec<String>>,
    /// A fixed IPv4 address on the network.
    #[serde(default)]
    #[garde(skip)]
    pub ipv4_address: Option<String>,
    /// A fixed IPv6 address on the network.
    #[serde(default)]
    #[garde(skip)]
    pub ipv6_address: Option<String>,
}

/// Request body for disconnecting a container from a network.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct DisconnectNetworkRequest {
    /// ID or name of the container.
    #[garde(length(min = 1, max = 255))]
    pub container_id: String,
    /// Disconnect it although the container is running, without stopping it first.
    #[serde(default)]
    #[garde(skip)]
    pub force: bool,
}

/// Request body for an operation that removes something: it has to say `confirm`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ConfirmNetworkRequest {
    /// Must be `true`.
    pub confirm: bool,
}

/// The answer of a mutation.
fn network_done() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "ok": true }))
}

/// `POST /networks/{id}/connect`: attach a container of the network's server to it.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/networks/{id}/connect",
    operation_id = "network_connect_network",
    tag = "network",
    params(("id" = String, Path)),
    request_body = ConnectNetworkRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn connect_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ConnectNetworkRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    body.validate()?;

    let row = load_network(&state, &id).await?;
    crate::container_access::require_container_scope(
        &state,
        &auth,
        &body.container_id,
        row.server_id.as_deref(),
        Action::Update,
    )
    .await?;
    refuse_system_network(&row.name)?;
    let ctx = state.resolve_server(row.server_id.as_deref()).await?;
    let result = ctx
        .docker()
        .connect_container_to_network_with_address(
            &row.name,
            &body.container_id,
            body.aliases.unwrap_or_default(),
            body.ipv4_address,
            body.ipv6_address,
        )
        .await;
    ctx.close().await;
    result.map_err(|e| {
        ApiError::Upstream(format!(
            "failed to connect container {} to network {}: {e}",
            body.container_id, row.name
        ))
    })?;

    tracing::info!(
        network = %row.name,
        container = %body.container_id,
        "connected container to network via API"
    );
    Ok(network_done())
}

/// `POST /networks/{id}/disconnect`: detach a container of the network's server from it.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/networks/{id}/disconnect",
    operation_id = "network_disconnect_network",
    tag = "network",
    params(("id" = String, Path)),
    request_body = DisconnectNetworkRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn disconnect_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DisconnectNetworkRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    body.validate()?;

    let row = load_network(&state, &id).await?;
    crate::container_access::require_container_scope(
        &state,
        &auth,
        &body.container_id,
        row.server_id.as_deref(),
        Action::Update,
    )
    .await?;
    refuse_system_network(&row.name)?;
    let ctx = state.resolve_server(row.server_id.as_deref()).await?;
    let result = ctx
        .docker()
        .disconnect_container_from_network(&row.name, &body.container_id, body.force)
        .await;
    ctx.close().await;
    result.map_err(|e| {
        ApiError::Upstream(format!(
            "failed to disconnect container {} from network {}: {e}",
            body.container_id, row.name
        ))
    })?;

    tracing::info!(
        network = %row.name,
        container = %body.container_id,
        force = body.force,
        "disconnected container from network via API"
    );
    Ok(network_done())
}

/// `POST /networks/prune`: remove every network of a server that nothing is attached to.
///
/// The request needs `confirm: true`: this also takes networks Docker made that
/// are not rows of Oxploy.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/networks/prune",
    operation_id = "network_prune_networks",
    tag = "network",
    params(ServerQuery),
    request_body = ConfirmNetworkRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn prune_networks(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Json(body): Json<ConfirmNetworkRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, server.server_id.as_deref()).await?;
    if !body.confirm {
        return Err(super::field_validation_error(
            "confirm",
            "must be true: every unused network of the server is removed".to_owned(),
        ));
    }

    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let result = ctx.docker().prune_networks().await;
    ctx.close().await;
    let deleted =
        result.map_err(|e| ApiError::Upstream(format!("failed to prune networks: {e}")))?;

    tracing::info!(count = deleted.len(), "pruned unused Docker networks");
    Ok(Json(serde_json::json!({ "ok": true, "deleted": deleted })))
}

/// The names of Oxploy's reverse-proxy containers, which sit on every network
/// applications are reached through.
const PROXY_CONTAINERS: &[&str] = &["oxploy-traefik", "oxploy-caddy"];

/// Whether a network's only containers may be the reverse proxies, which are
/// detached and attached again around a change: not the proxies' own network,
/// which they are never taken off.
fn proxies_detach_from(name: &str) -> bool {
    name != oxploy_domain::compose::OXPLOY_NETWORK
}

/// What is attached to a network, as its containers' names and its services'.
fn attached_to(inspect: &bollard::models::NetworkInspect) -> Vec<String> {
    let proxies_detached = proxies_detach_from(inspect.name.as_deref().unwrap_or_default());
    let mut attached: Vec<String> = inspect
        .containers
        .iter()
        .flatten()
        .filter(|(_, endpoint)| {
            let name = endpoint.name.as_deref().unwrap_or_default();
            !(proxies_detached && PROXY_CONTAINERS.contains(&name))
        })
        .map(|(id, endpoint)| endpoint.name.clone().unwrap_or_else(|| format!("container {id}")))
        .collect();
    attached.extend(
        inspect.services.iter().flatten().map(|(service, _)| format!("Swarm service {service}")),
    );
    attached.sort();
    attached.dedup();
    attached
}

/// Whether Docker said that there is no such network.
fn is_docker_not_found(error: &oxploy_infra::error::InfraError) -> bool {
    matches!(
        error,
        oxploy_infra::error::InfraError::Docker(
            bollard::errors::Error::DockerResponseServerError { status_code: 404, .. }
        )
    )
}

/// `POST /networks/{id}/recreate`: make a network in Docker again from its row.
///
/// A network that is in Docker is removed and created again from what is
/// stored of it, and the reverse proxies are attached to it again, as
/// `create_network` does; one that is gone from Docker is only created. A
/// network that a container or a Swarm service is attached to is left as it is
/// and the answer is `409` naming them. The request needs `confirm: true`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/networks/{id}/recreate",
    operation_id = "network_recreate_network",
    tag = "network",
    params(("id" = String, Path)),
    request_body = ConfirmNetworkRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn recreate_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ConfirmNetworkRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    if !body.confirm {
        return Err(super::field_validation_error(
            "confirm",
            "must be true: the network is removed and made again".to_owned(),
        ));
    }

    let row = load_network(&state, &id).await?;
    refuse_system_network(&row.name)?;

    let ctx = state.resolve_server(row.server_id.as_deref()).await?;
    let outcome = recreate_with_context(&state, &ctx, &row).await;
    ctx.close().await;
    outcome
}

/// What [`recreate_network`] does on the network's server.
async fn recreate_with_context(
    state: &AppState,
    ctx: &oxploy_infra::server::ServerContext,
    row: &oxploy_infra::db::entities::network::Model,
) -> Result<Json<serde_json::Value>, ApiError> {
    let existing = match ctx.docker().inspect_network(&row.name).await {
        Ok(inspect) => Some(inspect),
        Err(ref e) if is_docker_not_found(e) => None,
        Err(e) => {
            return Err(ApiError::Upstream(format!("failed to inspect network {}: {e}", row.name)));
        }
    };

    let removed_first = if let Some(inspect) = existing {
        let attached = attached_to(&inspect);
        if !attached.is_empty() {
            return Err(ApiError::Conflict(format!(
                "network {} is in use by {} and was left as it is: {}",
                row.name,
                match attached.len() {
                    1 => "one container or service".to_owned(),
                    n => format!("{n} containers or services"),
                },
                attached.join(", ")
            )));
        }
        ctx.docker().disconnect_proxy_containers_from_network(&row.name).await;
        ctx.docker().remove_network(&row.name).await.map_err(|e| {
            ApiError::Upstream(format!("failed to remove network {}: {e}", row.name))
        })?;
        true
    } else {
        false
    };

    let driver = match row.driver {
        NetworkDriver::Overlay => "overlay",
        NetworkDriver::Bridge => "bridge",
    };
    let docker_id = ctx
        .docker()
        .ensure_network(&row.name, driver, row.internal, row.attachable)
        .await
        .map_err(|e| ApiError::Upstream(format!("failed to recreate network {}: {e}", row.name)))?;
    ctx.docker().connect_proxy_containers_to_network(&row.name).await;

    if docker_id.is_some() {
        let mut active: oxploy_infra::db::entities::network::ActiveModel = row.clone().into();
        active.docker_id = Set(docker_id.clone());
        active
            .update(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to update network: {e}")))?;
    }

    tracing::info!(network = %row.name, removed_first, "recreated Docker network via API");
    Ok(Json(serde_json::json!({
        "ok": true,
        "network_id": row.network_id,
        "docker_id": docker_id,
        "removed_first": removed_first,
    })))
}

/// Find a managed network by its name column (helper used by tests).
#[cfg(test)]
async fn _find_by_name(
    state: &AppState,
    name: &str,
) -> Result<Option<oxploy_infra::db::entities::network::Model>, ApiError> {
    use sea_orm::{ColumnTrait, QueryFilter};
    oxploy_infra::db::entities::network::Entity::find()
        .filter(oxploy_infra::db::entities::network::Column::Name.eq(name))
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_response_from_model() {
        let model = oxploy_infra::db::entities::network::Model {
            network_id: "net_1".to_string(),
            name: oxploy_domain::compose::OXPLOY_NETWORK.to_string(),
            docker_id: Some("abc".to_string()),
            driver: NetworkDriver::Overlay,
            internal: false,
            attachable: true,
            enable_ipv4: true,
            enable_ipv6: false,
            mtu: None,
            ipam: None,
            created_at: "2025-01-01".to_string(),
            organization_id: "org_1".to_string(),
            server_id: None,
        };
        let resp = NetworkResponse::from(model);
        assert_eq!(resp.network_id, "net_1");
        assert_eq!(resp.name, oxploy_domain::compose::OXPLOY_NETWORK);
        assert_eq!(resp.driver, "overlay");
        assert!(resp.attachable);
        assert!(!resp.internal);
    }

    #[test]
    fn create_network_request_deserializes() {
        let json = r#"{"name":"my-net","driver":"bridge","organization_id":"org_1"}"#;
        let req: CreateNetworkRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.name, "my-net");
        assert_eq!(req.driver.as_deref(), Some("bridge"));
        assert!(!req.internal);
        assert!(!req.attachable);
        assert!(req.server_id.is_none());
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_network_request_rejects_empty_name() {
        let req = CreateNetworkRequest {
            name: String::new(),
            driver: Some("bridge".to_string()),
            internal: false,
            attachable: false,
            organization_id: "org_1".to_string(),
            server_id: None,
        };
        assert!(req.validate().is_err());
    }
}
