//! Cloudflare Tunnel lifecycle (P09.S09): on a remote server, enable
//! starts `oxploy-cloudflared` with the token in `TUNNEL_TOKEN` and
//! stores it sealed, update replaces the connector, and disable
//! removes the container and empties the row. The connector image is
//! a fake that answers `cloudflared tunnel ready` on its metrics
//! port; no real tunnel is contacted.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::ensure_cloudflared_fake;
use crate::Failure;
use crate::env::Env;
use crate::nodes::Node;

/// The scenario (two nodes: the tunnel belongs to the remote server).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let remote =
            env.remote_server().ok_or_else(|| Failure::new("node B was not registered"))?;
        let server_id = remote.id;

        env.section("Fake connector image on node B");
        let node_b = env.node(Node::B)?.clone();
        ensure_cloudflared_fake(&node_b).await?;

        env.section("Enable with a token");
        let enabled = api
            .post(
                &format!("servers/{server_id}/cloudflare-tunnel/enable"),
                json!({ "token": "e2e-tunnel-token-1" }),
            )
            .await?;
        env.is("enable is accepted", (200..300).contains(&enabled.code()), || enabled.problem());
        let mut running = false;
        for _ in 0..30 {
            let status = api.get(&format!("servers/{server_id}/cloudflare-tunnel")).await?;
            if status.body.contains("\"running\":true")
                || status.body.contains("running") && status.body.contains("oxploy-cloudflared")
            {
                running = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("the connector is running on node B", running, || {
            "connector never reported running".to_owned()
        });
        // The container carries the token in its environment.
        let inspected = node_b
            .inspect_container(
                "oxploy-cloudflared",
                None::<bollard::query_parameters::InspectContainerOptions>,
            )
            .await;
        let env_ok = inspected.map_or(false, |c| {
            c.config
                .and_then(|cfg| cfg.env)
                .is_some_and(|envs| envs.iter().any(|e| e == "TUNNEL_TOKEN=e2e-tunnel-token-1"))
        });
        env.is("the container was started with TUNNEL_TOKEN", env_ok, || {
            "env not found".to_owned()
        });

        env.section("Update replaces the connector");
        let updated =
            api.post(&format!("servers/{server_id}/cloudflare-tunnel/update"), json!({})).await;
        let update_ok = updated.map_or(false, |r| (200..300).contains(&r.code()));
        env.is("update is accepted", update_ok, || "update refused".to_owned());
        let mut still = false;
        for _ in 0..30 {
            if node_b
                .inspect_container(
                    "oxploy-cloudflared",
                    None::<bollard::query_parameters::InspectContainerOptions>,
                )
                .await
                .is_ok()
            {
                still = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        env.is("the connector is there after the update", still, || {
            "connector gone after update".to_owned()
        });

        env.section("Disable");
        let disabled = api
            .post(
                &format!("servers/{server_id}/cloudflare-tunnel/disable"),
                json!({ "confirm": true }),
            )
            .await;
        let disable_ok = disabled.as_ref().map_or(false, |r| (200..300).contains(&r.code()));
        env.is("disable is accepted", disable_ok, || {
            disabled.map_or_else(|e| e.to_string(), |r| r.problem())
        });
        let gone = node_b
            .inspect_container(
                "oxploy-cloudflared",
                None::<bollard::query_parameters::InspectContainerOptions>,
            )
            .await
            .is_err();
        env.is("the connector container is removed", gone, || "still there".to_owned());
        let status = api.get(&format!("servers/{server_id}/cloudflare-tunnel")).await?;
        env.is(
            "the row no longer carries the token",
            !status.body.contains("e2e-tunnel-token-1"),
            || status.body.clone(),
        );
        Ok(())
    })
}
