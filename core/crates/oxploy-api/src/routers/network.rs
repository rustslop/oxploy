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
use tracing::instrument;

fn canonical_server_id(server_id: Option<&str>) -> Option<String> {
    if is_local_server_id(server_id) { None } else { server_id.map(str::to_owned) }
}

/// Docker's built-in system networks. They are created by the daemon itself,
/// cannot be meaningfully managed (deleted/recreated) by oxploy, and must not
/// be auto-imported into the managed table — a delete on such a row would
/// attempt `docker network rm bridge` against the daemon's own network.
/// User-created networks (including unmanaged compose ones) are still listed.
const SYSTEM_NETWORK_NAMES: &[&str] = &["bridge", "host", "none", "docker_gwbridge"];

/// Whether a daemon network name is one of Docker's built-in system networks.
fn is_system_network(name: &str) -> bool {
    SYSTEM_NETWORK_NAMES.contains(&name)
}

/// Response shape for a managed network row.
#[derive(Debug, Serialize)]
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
pub async fn list_networks(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<Vec<NetworkResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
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

/// Resolve the organization a network row should belong to. Auto-imported
/// networks (and create/import requests that omit a valid org) fall back to
/// the first organization — `network.organizationId` has an FK constraint,
/// so an empty string would violate it.
async fn resolve_organization_id(
    state: &AppState,
    requested: Option<&str>,
) -> Result<String, ApiError> {
    if let Some(id) = requested
        && !id.is_empty()
        && oxploy_infra::db::entities::organization::Entity::find_by_id(id)
            .one(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to load organization: {e}")))?
            .is_some()
    {
        return Ok(id.to_string());
    }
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
            organization_id: Set(resolve_organization_id(state, None).await?),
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
pub struct CreateNetworkRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    /// `bridge` or `overlay`.
    #[garde(length(min = 1, max = 16))]
    pub driver: String,
    #[serde(default)]
    #[garde(skip)]
    pub internal: bool,
    #[serde(default)]
    #[garde(skip)]
    pub attachable: bool,
    #[garde(skip)]
    pub organization_id: String,
    #[garde(skip)]
    pub server_id: Option<String>,
}

/// Create a managed network: DB row + Docker network.
#[instrument(skip_all)]
pub async fn create_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateNetworkRequest>,
) -> Result<Json<NetworkResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Docker)?;
    body.validate()?;

    let driver = match body.driver.as_str() {
        "bridge" => NetworkDriver::Bridge,
        "overlay" => NetworkDriver::Overlay,
        other => {
            return Err(ApiError::BadRequest(format!(
                "unknown network driver '{other}' (bridge|overlay)"
            )));
        }
    };

    // 1. Create in Docker first on the target server (idempotence: reuse existing network).
    let target_server_id = canonical_server_id(body.server_id.as_deref());
    let ctx = state.resolve_server(body.server_id.as_deref()).await?;
    let docker_id_res = if let Ok(inspect) = ctx.docker().inspect_network(&body.name).await {
        Ok(inspect.id)
    } else {
        ctx.docker()
            .create_network(&body.name, &body.driver)
            .await
            .map(|response| Some(response.id))
            .map_err(|e| ApiError::Upstream(format!("failed to create network: {e}")))
    };
    ctx.close().await;
    let docker_id = docker_id_res?;

    // 2. Persist the row (falls back to the default org when the request
    // does not carry a valid organization_id).
    let organization_id = resolve_organization_id(&state, Some(&body.organization_id)).await?;
    let now = chrono::Utc::now().to_rfc3339();
    let active = oxploy_infra::db::entities::network::ActiveModel {
        network_id: Set(format!("net_{}", Uuid::new_v4().simple())),
        name: Set(body.name.clone()),
        docker_id: Set(docker_id),
        driver: Set(driver),
        internal: Set(body.internal),
        attachable: Set(body.attachable),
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
pub async fn import_network(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<NetworkResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Docker)?;

    let target_server_id = canonical_server_id(server.server_id.as_deref());
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let inspect_res = ctx.docker().inspect_network(&name).await;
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
        organization_id: Set(resolve_organization_id(&state, None).await?),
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
pub async fn sync_networks(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    sync_networks_inner(&state, server.server_id.as_deref(), true).await
}

/// Resync all managed networks: refresh `dockerId`, recreate missing Docker
/// networks from the stored row.
#[instrument(skip_all)]
pub async fn resync_networks(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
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
                    .create_network(&row.name, driver)
                    .await
                    .map_err(|e| ApiError::Upstream(format!("failed to recreate network: {e}")))?;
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

    // Docker first on the owning server; a missing daemon-side network is not an error.
    let ctx = state.resolve_server(row.server_id.as_deref()).await?;
    let remove_res = if ctx.docker().inspect_network(&row.name).await.is_ok() {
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

/// Inspect a managed network's Docker-side state.
#[instrument(skip_all)]
pub async fn inspect_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let row = oxploy_infra::db::entities::network::Entity::find_by_id(&id)
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load network: {e}")))?
        .ok_or_else(|| ApiError::NotFound(format!("network {id} not found")))?;

    let ctx = state.resolve_server(row.server_id.as_deref()).await?;
    let inspect_res = ctx.docker().inspect_network(&row.name).await;
    ctx.close().await;
    let inspect =
        inspect_res.map_err(|e| ApiError::Upstream(format!("failed to inspect network: {e}")))?;
    Ok(Json(serde_json::to_value(&inspect).unwrap_or_default()))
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
        assert_eq!(req.driver, "bridge");
        assert!(!req.internal);
        assert!(!req.attachable);
        assert!(req.server_id.is_none());
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_network_request_rejects_empty_name() {
        let req = CreateNetworkRequest {
            name: String::new(),
            driver: "bridge".to_string(),
            internal: false,
            attachable: false,
            organization_id: "org_1".to_string(),
            server_id: None,
        };
        assert!(req.validate().is_err());
    }
}
