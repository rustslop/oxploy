//! Docker network management endpoints for Swarm overlay networks.
//!
//! Provides CRUD for Docker networks plus connect/disconnect operations
//! for attaching containers to networks. The primary use case is managing
//! overlay networks used by Docker Swarm services.
//!
//! Maps to:
//! - `dokploy/packages/server/src/setup/setup.ts` -> `initializeNetwork`
//! - `dokploy/apps/dokploy/components/dashboard/application/advanced/cluster/swarm-forms/network-form.tsx`

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]

use std::collections::HashMap;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

// ---------------------------------------------------------------------------
// Request / response types
// ---------------------------------------------------------------------------

/// Request body for creating a new network.
#[derive(Debug, Deserialize, Validate)]
pub struct CreateNetworkRequest {
    /// Network name. Must be unique on the host / Swarm.
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    /// Network driver. Common values: `"bridge"`, `"overlay"`, `"macvlan"`.
    /// Defaults to `"overlay"` when omitted.
    #[garde(skip)]
    #[serde(default = "default_overlay")]
    pub driver: String,
    /// Whether the network should be attachable by standalone containers.
    /// Defaults to `true` for overlay networks.
    #[garde(skip)]
    #[serde(default = "default_true")]
    pub attachable: bool,
    /// Optional driver-specific options (e.g. `{"com.docker.network.driver.mtu": "1500"}`).
    #[garde(skip)]
    #[serde(default)]
    pub driver_opts: Option<HashMap<String, String>>,
    /// Optional labels to attach to the network.
    #[garde(skip)]
    #[serde(default)]
    pub labels: Option<HashMap<String, String>>,
}

const fn default_true() -> bool {
    true
}

fn default_overlay() -> String {
    "overlay".to_string()
}

/// Response returned after creating a network.
#[derive(Debug, Serialize)]
pub struct CreateNetworkResponse {
    /// Network ID assigned by Docker.
    pub id: String,
    /// Whether a new network was created (false = already existed).
    pub created: bool,
}

/// Summary of a Docker network.
#[derive(Debug, Serialize)]
pub struct NetworkSummary {
    /// Network ID.
    pub id: Option<String>,
    /// Network name.
    pub name: Option<String>,
    /// Network driver (bridge, overlay, host, null, etc.).
    pub driver: Option<String>,
    /// Network scope (local, swarm).
    pub scope: Option<String>,
    /// Whether the network is attachable.
    pub attachable: Option<bool>,
    /// Whether the network is internal (no external access).
    pub internal: Option<bool>,
    /// Number of containers attached to this network.
    pub containers_count: usize,
    /// Labels attached to the network.
    pub labels: HashMap<String, String>,
    /// Driver-specific options.
    pub options: HashMap<String, String>,
    /// Creation timestamp.
    pub created: Option<String>,
}

/// Detailed network inspection result.
#[derive(Debug, Serialize)]
pub struct NetworkDetail {
    /// Network ID.
    pub id: Option<String>,
    /// Network name.
    pub name: Option<String>,
    /// Network driver.
    pub driver: Option<String>,
    /// Network scope.
    pub scope: Option<String>,
    /// Whether attachable.
    pub attachable: Option<bool>,
    /// Whether internal.
    pub internal: Option<bool>,
    /// Whether ingress (Swarm routing mesh).
    pub ingress: Option<bool>,
    /// Whether the network is the Docker host network (read-only).
    pub config_only: Option<bool>,
    /// IPAM (IP Address Management) configuration.
    pub ipam: Option<IpamSummary>,
    /// Connected containers: container_id -> endpoint info.
    pub containers: Vec<ContainerEndpoint>,
    /// Labels.
    pub labels: HashMap<String, String>,
    /// Driver options.
    pub options: HashMap<String, String>,
    /// Creation timestamp.
    pub created: Option<String>,
}

/// IPAM configuration summary.
#[derive(Debug, Serialize)]
pub struct IpamSummary {
    /// IPAM driver name.
    pub driver: Option<String>,
    /// Subnet configurations.
    pub configs: Vec<IpamConfigEntry>,
}

/// A single IPAM config entry.
#[derive(Debug, Serialize)]
pub struct IpamConfigEntry {
    pub subnet: Option<String>,
    pub gateway: Option<String>,
    pub ip_range: Option<String>,
}

/// Container endpoint information.
#[derive(Debug, Serialize)]
pub struct ContainerEndpoint {
    /// Container ID.
    pub container_id: String,
    /// Container name (if discoverable from the endpoint).
    pub name: Option<String>,
    /// Endpoint ID.
    pub endpoint_id: Option<String>,
    /// MAC address.
    pub mac_address: Option<String>,
    /// IPv4 address.
    pub ipv4_address: Option<String>,
    /// IPv6 address.
    pub ipv6_address: Option<String>,
}

/// Request body for connecting a container to a network.
#[derive(Debug, Deserialize, Validate)]
pub struct ConnectNetworkRequest {
    /// Container ID or name to connect.
    #[garde(length(min = 1, max = 255))]
    pub container_id: String,
    /// Optional network-scoped aliases.
    #[garde(skip)]
    #[serde(default)]
    pub aliases: Option<Vec<String>>,
    /// Optional static IPv4 address.
    #[garde(skip)]
    #[serde(default)]
    pub ipv4_address: Option<String>,
    /// Optional static IPv6 address.
    #[garde(skip)]
    #[serde(default)]
    pub ipv6_address: Option<String>,
}

/// Request body for disconnecting a container from a network.
#[derive(Debug, Deserialize, Validate)]
pub struct DisconnectNetworkRequest {
    /// Container ID or name to disconnect.
    #[garde(length(min = 1, max = 255))]
    pub container_id: String,
    /// Force disconnect even if the container is running.
    #[garde(skip)]
    #[serde(default)]
    pub force: bool,
}

/// Query parameters for listing networks.
#[derive(Debug, Deserialize)]
pub struct ListNetworksQuery {
    /// Filter by driver (e.g. "overlay").
    pub driver: Option<String>,
    /// Filter by scope (e.g. "swarm", "local").
    pub scope: Option<String>,
    /// Filter by name (partial match).
    pub name: Option<String>,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// Create a new Docker network.
///
/// If `attachable` is true (default for overlay), standalone containers
/// can also connect. For overlay networks in Swarm, this creates an
/// attachable overlay that services can use for cross-service
/// communication.
///
/// If the network already exists, returns the existing network ID
/// with `created: false`.
#[instrument(skip_all)]
pub async fn create_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateNetworkRequest>,
) -> Result<Json<CreateNetworkResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Docker)?;
    body.validate()?;

    // Check if network already exists
    if state.docker.network_exists(&body.name).await? {
        let existing = state.docker.inspect_network(&body.name).await?;
        return Ok(Json(CreateNetworkResponse {
            id: existing.id.unwrap_or_default(),
            created: false,
        }));
    }

    let result = if body.driver == "overlay" {
        state
            .docker
            .create_overlay_network(&body.name, body.driver_opts, body.labels)
            .await?
    } else {
        state.docker.create_network(&body.name, &body.driver).await?
    };

    tracing::info!(
        network_name = %body.name,
        driver = %body.driver,
        network_id = ?result.id,
        "created Docker network"
    );

    Ok(Json(CreateNetworkResponse { id: result.id, created: true }))
}

/// List Docker networks, optionally filtered.
#[instrument(skip_all)]
pub async fn list_networks(
    auth: AuthUser,
    State(state): State<AppState>,
    query: axum::extract::Query<ListNetworksQuery>,
) -> Result<Json<Vec<NetworkSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let networks = if query.driver.is_some() || query.scope.is_some() || query.name.is_some() {
        let mut filters = HashMap::new();
        if let Some(ref driver) = query.driver {
            filters.insert("driver".to_string(), vec![driver.clone()]);
        }
        if let Some(ref scope) = query.scope {
            filters.insert("scope".to_string(), vec![scope.clone()]);
        }
        if let Some(ref name) = query.name {
            filters.insert("name".to_string(), vec![name.clone()]);
        }
        state.docker.list_networks_filtered(filters).await?
    } else {
        state.docker.list_networks().await?
    };

    let summaries: Vec<NetworkSummary> = networks
        .into_iter()
        .map(|n| {
            // Network (list) does not have containers, only NetworkInspect does
            let labels = n.labels.unwrap_or_default();
            let options = n.options.unwrap_or_default();

            NetworkSummary {
                id: n.id,
                name: n.name,
                driver: n.driver,
                scope: n.scope,
                attachable: n.attachable,
                internal: n.internal,
                containers_count: 0,
                labels,
                options,
                created: n.created.map(|d| d.to_string()),
            }
        })
        .collect();

    Ok(Json(summaries))
}

/// Inspect a Docker network by name or ID.
#[instrument(skip_all)]
pub async fn inspect_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<NetworkDetail>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    validate_network_name(&name)?;

    let net = state.docker.inspect_network(&name).await?;

    let ipam = net.ipam.as_ref().map(|ipam| {
        let configs = ipam
            .config
            .as_ref()
            .map(|c| {
                c.iter()
                    .map(|entry| IpamConfigEntry {
                        subnet: entry.subnet.clone(),
                        gateway: entry.gateway.clone(),
                        ip_range: entry.ip_range.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();

        IpamSummary { driver: ipam.driver.clone(), configs }
    });

    let containers = net
        .containers
        .as_ref()
        .map(|c| {
            c.iter()
                .map(|(id, ep)| ContainerEndpoint {
                    container_id: id.clone(),
                    name: ep.name.clone(),
                    endpoint_id: ep.endpoint_id.clone(),
                    mac_address: ep.mac_address.clone(),
                    ipv4_address: ep.ipv4_address.clone(),
                    ipv6_address: ep.ipv6_address.clone(),
                })
                .collect()
        })
        .unwrap_or_default();

    let labels = net.labels.unwrap_or_default();
    let options = net.options.unwrap_or_default();

    Ok(Json(NetworkDetail {
        id: net.id,
        name: net.name,
        driver: net.driver,
        scope: net.scope,
        attachable: net.attachable,
        internal: net.internal,
        ingress: net.ingress,
        config_only: net.config_only,
        ipam,
        containers,
        labels,
        options,
        created: net.created.map(|d| d.to_string()),
    }))
}

/// Remove a Docker network.
///
/// The network must not be in use by any containers or services.
#[instrument(skip_all)]
pub async fn remove_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    validate_network_name(&name)?;

    state.docker.remove_network(&name).await?;

    tracing::info!(network_name = %name, "removed Docker network via API");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Network '{name}' removed"),
    })))
}

/// Connect a container to a network.
#[instrument(skip_all)]
pub async fn connect_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<ConnectNetworkRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    validate_network_name(&name)?;
    body.validate()?;

    state
        .docker
        .connect_container_to_network(
            &name,
            &body.container_id,
            body.aliases,
            body.ipv4_address,
            body.ipv6_address,
        )
        .await?;

    tracing::info!(
        network = %name,
        container = %body.container_id,
        "connected container to network via API"
    );

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Container '{}' connected to network '{}'", body.container_id, name),
    })))
}

/// Disconnect a container from a network.
#[instrument(skip_all)]
pub async fn disconnect_network(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(body): Json<DisconnectNetworkRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Docker)?;
    validate_network_name(&name)?;
    body.validate()?;

    state
        .docker
        .disconnect_container_from_network(&name, &body.container_id, body.force)
        .await?;

    tracing::info!(
        network = %name,
        container = %body.container_id,
        force = body.force,
        "disconnected container from network via API"
    );

    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": format!("Container '{}' disconnected from network '{}'", body.container_id, name),
    })))
}

/// Prune unused Docker networks.
#[instrument(skip_all)]
pub async fn prune_networks(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;

    let result = state.docker.prune_networks().await?;

    let deleted: Vec<String> = result
        .networks_deleted
        .unwrap_or_default();

    tracing::info!(count = deleted.len(), "pruned unused Docker networks");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "deleted": deleted,
        "message": format!("Pruned {} unused networks", deleted.len()),
    })))
}

/// Validate a network name to prevent injection attacks.
fn validate_network_name(name: &str) -> Result<(), ApiError> {
    if name.is_empty() {
        return Err(ApiError::BadRequest("network name cannot be empty".to_string()));
    }
    if name.len() > 255 {
        return Err(ApiError::BadRequest("network name too long".to_string()));
    }
    // Docker network names: lowercase letters, digits, underscores, dots, hyphens
    if name.contains(|c: char| {
        !c.is_ascii_lowercase()
            && !c.is_ascii_digit()
            && c != '_'
            && c != '-'
            && c != '.'
            && c != ':'
    }) {
        return Err(ApiError::BadRequest(
            "network name contains invalid characters (only lowercase alphanumeric, underscore, hyphen, dot, colon allowed)"
                .to_string(),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- CreateNetworkRequest ----

    #[test]
    fn test_create_network_request_defaults() {
        let raw = r#"{"name":"my-overlay"}"#;
        let req: CreateNetworkRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "my-overlay");
        assert_eq!(req.driver, "overlay");
        assert!(req.attachable);
        assert!(req.driver_opts.is_none());
        assert!(req.labels.is_none());
    }

    #[test]
    fn test_create_network_request_bridge() {
        let raw = r#"{"name":"my-bridge","driver":"bridge","attachable":false}"#;
        let req: CreateNetworkRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.driver, "bridge");
        assert!(!req.attachable);
    }

    #[test]
    fn test_create_network_request_with_opts() {
        let raw = r#"{
            "name": "custom-net",
            "driver": "overlay",
            "driver_opts": {"com.docker.network.driver.mtu": "1500"},
            "labels": {"app": "oxploy"}
        }"#;
        let req: CreateNetworkRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.driver_opts.as_ref().unwrap().get("com.docker.network.driver.mtu"), Some(&"1500".to_string()));
        assert_eq!(req.labels.as_ref().unwrap().get("app"), Some(&"oxploy".to_string()));
    }

    #[test]
    fn test_create_network_request_validate_valid() {
        let req = CreateNetworkRequest {
            name: "my-overlay".into(),
            driver: "overlay".into(),
            attachable: true,
            driver_opts: None,
            labels: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn test_create_network_request_validate_empty_name() {
        let req = CreateNetworkRequest {
            name: "".into(),
            driver: "overlay".into(),
            attachable: true,
            driver_opts: None,
            labels: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn test_create_network_request_validate_long_name() {
        let req = CreateNetworkRequest {
            name: "a".repeat(256),
            driver: "overlay".into(),
            attachable: true,
            driver_opts: None,
            labels: None,
        };
        assert!(req.validate().is_err());
    }

    // ---- CreateNetworkResponse ----

    #[test]
    fn test_create_network_response_created() {
        let resp = CreateNetworkResponse {
            id: "net-abc123".into(),
            created: true,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["id"], "net-abc123");
        assert_eq!(json["created"], true);
    }

    #[test]
    fn test_create_network_response_existing() {
        let resp = CreateNetworkResponse {
            id: "net-existing".into(),
            created: false,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["created"], false);
    }

    // ---- NetworkSummary ----

    #[test]
    fn test_network_summary_full() {
        let mut labels = HashMap::new();
        labels.insert("app".to_string(), "oxploy".to_string());
        let mut options = HashMap::new();
        options.insert("com.docker.network.driver.mtu".to_string(), "1500".to_string());

        let s = NetworkSummary {
            id: Some("net-123".into()),
            name: Some("my-overlay".into()),
            driver: Some("overlay".into()),
            scope: Some("swarm".into()),
            attachable: Some(true),
            internal: Some(false),
            containers_count: 3,
            labels,
            options,
            created: Some("2025-01-01T00:00:00Z".into()),
        };
        let json = serde_json::to_value(&s).expect("serialize");
        assert_eq!(json["id"], "net-123");
        assert_eq!(json["name"], "my-overlay");
        assert_eq!(json["driver"], "overlay");
        assert_eq!(json["scope"], "swarm");
        assert_eq!(json["attachable"], true);
        assert_eq!(json["containers_count"], 3);
        assert_eq!(json["labels"]["app"], "oxploy");
    }

    #[test]
    fn test_network_summary_minimal() {
        let s = NetworkSummary {
            id: None,
            name: None,
            driver: None,
            scope: None,
            attachable: None,
            internal: None,
            containers_count: 0,
            labels: HashMap::new(),
            options: HashMap::new(),
            created: None,
        };
        let json = serde_json::to_value(&s).expect("serialize");
        assert_eq!(json["id"], serde_json::Value::Null);
        assert_eq!(json["containers_count"], 0);
    }

    // ---- ConnectNetworkRequest ----

    #[test]
    fn test_connect_network_request_deserialize() {
        let raw = r#"{"container_id":"abc123","aliases":["web","api"]}"#;
        let req: ConnectNetworkRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.container_id, "abc123");
        assert_eq!(req.aliases.as_ref().unwrap().len(), 2);
        assert!(req.ipv4_address.is_none());
    }

    #[test]
    fn test_connect_network_request_with_ip() {
        let raw = r#"{"container_id":"abc123","ipv4_address":"172.20.0.10"}"#;
        let req: ConnectNetworkRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.ipv4_address.as_deref(), Some("172.20.0.10"));
    }

    #[test]
    fn test_connect_network_request_validate_empty_container() {
        let req = ConnectNetworkRequest {
            container_id: "".into(),
            aliases: None,
            ipv4_address: None,
            ipv6_address: None,
        };
        assert!(req.validate().is_err());
    }

    // ---- DisconnectNetworkRequest ----

    #[test]
    fn test_disconnect_network_request_defaults() {
        let raw = r#"{"container_id":"abc123"}"#;
        let req: DisconnectNetworkRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.container_id, "abc123");
        assert!(!req.force);
    }

    #[test]
    fn test_disconnect_network_request_force() {
        let raw = r#"{"container_id":"abc123","force":true}"#;
        let req: DisconnectNetworkRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.force);
    }

    // ---- validate_network_name ----

    #[test]
    fn test_validate_network_name_valid() {
        assert!(validate_network_name("my-overlay").is_ok());
        assert!(validate_network_name("dokploy-network").is_ok());
        assert!(validate_network_name("my_bridge").is_ok());
        assert!(validate_network_name("net.local").is_ok());
        assert!(validate_network_name("abc123").is_ok());
    }

    #[test]
    fn test_validate_network_name_rejects_empty() {
        match validate_network_name("") {
            Err(ApiError::BadRequest(msg)) => {
                assert!(msg.contains("empty"), "expected 'empty' in error: {msg}");
            }
            other => panic!("expected BadRequest, got: {other:?}"),
        }
    }

    #[test]
    fn test_validate_network_name_rejects_too_long() {
        let long_name = "a".repeat(256);
        match validate_network_name(&long_name) {
            Err(ApiError::BadRequest(msg)) => {
                assert!(msg.contains("too long"), "expected 'too long' in error: {msg}");
            }
            other => panic!("expected BadRequest, got: {other:?}"),
        }
    }

    #[test]
    fn test_validate_network_name_rejects_uppercase() {
        assert!(validate_network_name("MyNetwork").is_err());
    }

    #[test]
    fn test_validate_network_name_rejects_spaces() {
        assert!(validate_network_name("my network").is_err());
    }

    #[test]
    fn test_validate_network_name_rejects_special_chars() {
        assert!(validate_network_name("net@work").is_err());
        assert!(validate_network_name("net$work").is_err());
        assert!(validate_network_name("net;rm -rf /").is_err());
    }

    #[test]
    fn test_validate_network_name_accepts_with_colon() {
        // Docker sometimes uses colons in network IDs
        assert!(validate_network_name("abc:def123").is_ok());
    }

    // ---- NetworkDetail ----

    #[test]
    fn test_network_detail_full() {
        let d = NetworkDetail {
            id: Some("net-123".into()),
            name: Some("dokploy-network".into()),
            driver: Some("overlay".into()),
            scope: Some("swarm".into()),
            attachable: Some(true),
            internal: Some(false),
            ingress: Some(false),
            config_only: Some(false),
            ipam: Some(IpamSummary {
                driver: Some("default".into()),
                configs: vec![IpamConfigEntry {
                    subnet: Some("10.0.0.0/24".into()),
                    gateway: Some("10.0.0.1".into()),
                    ip_range: None,
                }],
            }),
            containers: vec![ContainerEndpoint {
                container_id: "ctr-abc".into(),
                name: Some("web.1.abc".into()),
                endpoint_id: Some("ep-1".into()),
                mac_address: Some("02:42:0a:00:00:02".into()),
                ipv4_address: Some("10.0.0.2".into()),
                ipv6_address: None,
            }],
            labels: HashMap::new(),
            options: HashMap::new(),
            created: Some("2025-01-01T00:00:00Z".into()),
        };
        let json = serde_json::to_value(&d).expect("serialize");
        assert_eq!(json["id"], "net-123");
        assert_eq!(json["name"], "dokploy-network");
        assert_eq!(json["driver"], "overlay");
        assert_eq!(json["containers"][0]["container_id"], "ctr-abc");
        assert_eq!(json["ipam"]["configs"][0]["subnet"], "10.0.0.0/24");
    }

    // ---- ListNetworksQuery ----

    #[test]
    fn test_list_networks_query_deserialize() {
        let raw = r#"{"driver":"overlay","scope":"swarm"}"#;
        let q: ListNetworksQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(q.driver.as_deref(), Some("overlay"));
        assert_eq!(q.scope.as_deref(), Some("swarm"));
        assert!(q.name.is_none());
    }

    #[test]
    fn test_list_networks_query_empty() {
        let raw = r#"{}"#;
        let q: ListNetworksQuery = serde_json::from_str(raw).expect("deserialize");
        assert!(q.driver.is_none());
        assert!(q.scope.is_none());
        assert!(q.name.is_none());
    }

    // ---- default functions ----

    #[test]
    fn test_default_overlay_returns_overlay() {
        assert_eq!(default_overlay(), "overlay");
    }

    #[test]
    fn test_default_true_is_true() {
        assert!(default_true());
    }
}
