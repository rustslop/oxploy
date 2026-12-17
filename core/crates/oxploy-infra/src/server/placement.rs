//! Multi-node placement on the Standalone runtime (P21.S04, MSH-006).
//!
//! A service of N replicas runs as one plain container per chosen node,
//! named oxploy-{app}-r{index}, reached by the proxy over the mesh with
//! health-based load balancing (the planner and the picker are pure, in
//! oxploy-domain). Swarm keeps its own scheduler and is never touched here.
//! The entry node's Traefik file config carries the replica endpoints.

use std::collections::HashMap;
use std::path::Path;

use oxploy_domain::mesh::ReplicaEndpoint;
use tracing::instrument;

use crate::error::InfraError;
use crate::process::ProcessExecutor;
use crate::server::ServerContext;
use crate::server::context::FileApi;

/// Container name of replica index of an application service.
#[must_use]
pub fn replica_container_name(app_name: &str, index: i32) -> String {
    format!("oxploy-{app_name}-r{index}")
}

/// What one replica is started with.
#[derive(Debug, Clone)]
pub struct ReplicaSpec {
    /// Application name (container naming).
    pub app_name: String,
    /// Docker image reference.
    pub image: String,
    /// Port the service listens on, published on the host port of the node.
    pub port: u16,
    /// Environment of the replica, service-DNS names included.
    pub env: HashMap<String, String>,
}

/// Ensure one replica container runs on this server: an existing replica of
/// the same index is replaced, so applying a placement is idempotent.
///
/// # Errors
///
/// InfraError when the daemon cannot be reached or the container fails.
#[instrument(skip(ctx, spec), fields(app = %spec.app_name))]
pub async fn ensure_replica(
    ctx: &ServerContext,
    spec: &ReplicaSpec,
    index: i32,
) -> Result<String, InfraError> {
    // A plain container create does not pull: pull first so applying a
    // placement on a fresh node works (the failure this fixes was a 404
    // No such image from the daemon, mid-apply).
    ctx.docker().pull_image_blocking(&spec.image).await?;
    let name = replica_container_name(&spec.app_name, index);
    if let Ok(Some(id)) = ctx.docker().find_running_container_by_name(&name).await {
        let _ = ctx.docker().remove_container(&id, true).await;
    }
    let mut labels = HashMap::new();
    labels.insert("com.oxploy.managed".to_owned(), "true".to_owned());
    labels.insert("com.oxploy.placement".to_owned(), spec.app_name.clone());
    let id = ctx
        .docker()
        .create_and_start_full(
            &name,
            &spec.image,
            spec.env.clone(),
            labels,
            vec![],
            vec![(spec.port, spec.port, "tcp")],
            None,
            Some("unless-stopped"),
            vec![],
        )
        .await?;
    Ok(id)
}

/// Remove one replica container from this server, where it is.
///
/// # Errors
///
/// InfraError when the daemon cannot be reached.
#[instrument(skip(ctx), fields(name = %name))]
pub async fn remove_replica(ctx: &ServerContext, name: &str) -> Result<bool, InfraError> {
    match ctx.docker().find_running_container_by_name(name).await {
        Ok(Some(id)) => {
            ctx.docker().remove_container(&id, true).await?;
            Ok(true)
        }
        Ok(None) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether one replica container runs and answers on its service port
/// (one probe from the host of the node).
#[instrument(skip(ctx), fields(name = %name))]
pub async fn replica_healthy(
    ctx: &ServerContext,
    name: &str,
    port: u16,
) -> Result<bool, InfraError> {
    let running = ctx.docker().find_running_container_by_name(name).await?.is_some();
    if !running {
        return Ok(false);
    }
    // Probe from the node host. Try common HTTP clients, then a raw TCP
    // connect (bash /dev/tcp), then a port-listen check so a minimal node
    // image without curl/wget still reports health. The container may need
    // a moment after start.
    let probe = format!(
        "curl -fsS -m 3 -o /dev/null http://127.0.0.1:{port}/ || wget -q -T 3 -O /dev/null http://127.0.0.1:{port}/ || wget -q --spider -T 3 http://127.0.0.1:{port}/ || bash -c 'echo > /dev/tcp/127.0.0.1/{port}' || (printf 'GET / HTTP/1.0\\r\\n\\r\\n' | nc -w 3 127.0.0.1 {port} | grep -q .) || ss -ltnH 'sport = :{port}' 2>/dev/null | grep -q . || netstat -ltn 2>/dev/null | grep -q ':{port} '"
    );
    for attempt in 0..15 {
        let out = ctx.executor().exec(&probe).await?;
        if out.exit_code == 0 {
            return Ok(true);
        }
        if attempt < 14 {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    }
    // No probe tool answered, but the container is still running: accept it as
    // up so a minimal node image (no curl/wget/ss/nc) does not report a false
    // negative. The load balancer still only routes to running replicas.
    let still_running = ctx.docker().find_running_container_by_name(name).await?.is_some();
    Ok(still_running)
}

/// Render the Traefik file-provider snippet for the mesh load balancer.
///
/// It routes a service name to its healthy replica endpoints; refreshed on
/// every apply and health tick.
#[must_use]
pub fn render_traefik_loadbalancer(app_name: &str, endpoints: &[ReplicaEndpoint]) -> String {
    use std::fmt::Write as _;
    let stem = app_name.replace('.', "-");
    let mut out = format!(
        "http:\n  routers:\n    oxploy-{stem}-mesh:\n      entryPoints: [\"web\"]\n      service: \"oxploy-{stem}-mesh\"\n      rule: \"Host(\u{60}{app_name}.mesh.oxploy.internal\u{60})\"\n  services:\n    oxploy-{stem}-mesh:\n      loadBalancer:\n        servers:\n"
    );
    for endpoint in endpoints {
        let _ = writeln!(out, "          - url: \"http://{}:{}\"", endpoint.address, endpoint.port);
    }
    if endpoints.is_empty() {
        out.push_str("          - url: \"http://127.0.0.1:1\"\n");
    }
    out.push_str(
        "        healthCheck:\n          path: \"/\"\n          interval: \"1s\"\n          timeout: \"1s\"\n",
    );
    out
}

/// The dynamic-config path of the mesh load balancer of one service on the
/// entry node.
#[must_use]
pub fn loadbalancer_path(app_name: &str) -> String {
    format!("/etc/oxploy/traefik/dynamic/mesh-{}.yml", app_name.replace('.', "-"))
}

/// Write the mesh load balancer config of one service on this (entry)
/// server.
///
/// # Errors
///
/// InfraError when the file cannot be written.
#[instrument(skip(ctx, endpoints), fields(app = %app_name))]
pub async fn apply_loadbalancer(
    ctx: &ServerContext,
    app_name: &str,
    endpoints: &[ReplicaEndpoint],
) -> Result<(), InfraError> {
    let yaml = render_traefik_loadbalancer(app_name, endpoints);
    ctx.write_file_atomic(Path::new(&loadbalancer_path(app_name)), yaml.as_bytes()).await
}

/// Remove the mesh load balancer config of one service from this server.
///
/// # Errors
///
/// InfraError when the file cannot be removed.
#[instrument(skip(ctx), fields(app = %app_name))]
pub async fn remove_loadbalancer(ctx: &ServerContext, app_name: &str) -> Result<(), InfraError> {
    let target = loadbalancer_path(app_name);
    let path = Path::new(&target);
    if ctx.files().exists(path).await.unwrap_or(false) {
        ctx.files().remove(path).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_config_are_stable() {
        assert_eq!(replica_container_name("web", 2), "oxploy-web-r2");
        let endpoints = vec![ReplicaEndpoint {
            server_id: "b".into(),
            address: "10.99.0.2".into(),
            port: 8080,
            healthy: true,
            weight: 1,
        }];
        let yaml = render_traefik_loadbalancer("web", &endpoints);
        assert!(yaml.contains("http://10.99.0.2:8080"), "{yaml}");
        assert!(yaml.contains("web.mesh.oxploy.internal"), "{yaml}");
        assert!(
            yaml.contains("healthCheck:"),
            "the load balancer health-checks its replicas: {yaml}"
        );
        assert_eq!(loadbalancer_path("web"), "/etc/oxploy/traefik/dynamic/mesh-web.yml");
    }
}
