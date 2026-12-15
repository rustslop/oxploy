//! Telemetry providers (P12.S05).
//!
//! A provider of kind `otlp` is created, tested, deployed to node B, and
//! the collector the panel starts there forwards host and container
//! metrics to a fake OTLP sink on node B (a small Python server the
//! runner puts there), seen as a POST on `/v1/metrics`; no key is in the
//! panel's log, and removing the collector takes its container away.
//!
//! The sink runs on node B's bridge, where the collector (a bridge
//! container there) reaches it at its container address; the runner
//! reads what it took from its Docker log.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::WHOAMI;
use crate::Failure;
use crate::docker;
use crate::env::Env;
use crate::nodes::Node;

/// The fake API key the provider is saved with.
const API_KEY: &str = "test-otlp-key-1234";

/// The sink script, as in `log_drains`: one line per POST, never a header
/// value.
const SINK_SCRIPT: &str = r#"from http.server import BaseHTTPRequestHandler, HTTPServer
class H(BaseHTTPRequestHandler):
    def _take(self):
        n = int(self.headers.get('Content-Length', 0) or 0)
        if n:
            self.rfile.read(n)
        print('SINKPOST ' + self.path + ' len=' + str(n), flush=True)
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.end_headers()
        self.wfile.write(b'{}')
    def do_POST(self):
        self._take()
    def do_GET(self):
        self._take()
    def log_message(self, *args):
        pass
HTTPServer(('0.0.0.0', 8080), H).serve_forever()
"#;

/// What the sink on node B has logged so far.
async fn sink_log(env: &Env) -> String {
    let Ok(node_b) = env.node(Node::B) else { return String::new() };
    let name = format!("oxploy-e2e-{}-sink", env.run_id());
    docker::logs(node_b, &name, 2000).await.unwrap_or_default()
}

/// The scenario: provider CRUD and test answer, deploy, metrics arrive,
/// remove takes the collector away.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();

        env.section("The fake OTLP sink on node B");
        let sink = docker::start(
            &node_b,
            &docker::Spec {
                run_id: env.run_id().to_owned(),
                role: "sink",
                image: "python:3-alpine",
                env: Vec::new(),
                cmd: vec![
                    "python3".to_owned(),
                    "-u".to_owned(),
                    "-c".to_owned(),
                    SINK_SCRIPT.to_owned(),
                ],
                privileged: false,
                binds: Vec::new(),
                ports: vec![8080],
                network: None,
                static_ip: None,
                fixed_ports: false,
            },
        )
        .await?;
        let listed = node_b
            .inspect_container(
                &sink.name,
                None::<bollard::query_parameters::InspectContainerOptions>,
            )
            .await
            .map_err(|error| Failure::new(format!("the sink could not be read: {error}")))?;
        let sink_ip = listed
            .network_settings
            .as_ref()
            .and_then(|settings| settings.networks.as_ref())
            .and_then(|networks| networks.get("bridge"))
            .and_then(|endpoint| endpoint.ip_address.clone())
            .filter(|ip| !ip.is_empty())
            .ok_or_else(|| Failure::new("the sink has no address on node B's bridge"))?;
        env.is("the sink has an address on the bridge", true, || String::new());
        let endpoint = format!("http://{sink_ip}:8080");

        env.section("A container on node B to measure");
        docker::init_swarm(&node_b, server.address).await?;
        docker::create_service(&node_b, "oxploy-seed", WHOAMI).await?;
        let running = env
            .wait_for(20, Duration::from_secs(2), || async {
                docker::service(&node_b, "oxploy-seed")
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|service| service.replicas() == "1/1")
            })
            .await;
        env.is("a task of the seed service runs on node B", running, || {
            "the seed service never reached 1/1".to_owned()
        });

        // The collector's config directory on node B, made before the
        // panel writes into it over SFTP.
        let remote_name = env.need("node B container name", env.remote_container())?;
        let telemetry_dir = env.data_dir().join("telemetry").to_string_lossy().into_owned();
        let made = env.host_exec(&remote_name, &[], &["mkdir", "-p", &telemetry_dir]).await?;
        env.is("node B holds the collector config dir", made.succeeded(), || made.output());

        env.section("The provider");
        let types = api.get("telemetry/providers/types").await?;
        let types: Value = types.decode()?;
        let has_otlp =
            types.as_array().cloned().unwrap_or_default().iter().any(|one| one["kind"] == "otlp");
        env.is("the types list the otlp kind", has_otlp, || format!("the types are {types}"));

        let settings = json!({ "endpoint": endpoint, "api_key": API_KEY });
        let tested = api
            .post(
                "telemetry/providers/test",
                json!({ "kind": "otlp", "signals": ["metrics"], "settings": settings }),
            )
            .await?;
        let tested: Value = tested.decode()?;
        // The panel itself cannot route to the sink's bridge address on
        // node B from the runner host, so the test may honestly answer
        // failure there; what proves the endpoint is the collector's
        // POST below. The test must answer either way.
        env.is(
            "a connection test before saving answers",
            tested["success"].is_boolean()
                || tested["detail"]
                    .as_str()
                    .is_some_and(|detail| detail.contains("connection test failed")),
            || format!("the test answered {tested}"),
        );

        let created = api
            .post(
                "telemetry/providers",
                json!({
                    "name": "fake-otlp",
                    "kind": "otlp",
                    "signals": ["metrics"],
                    "settings": settings,
                }),
            )
            .await?;
        let created: Value = created.decode()?;
        let provider = env.need(
            "the provider id",
            created["id"].as_str().filter(|id| !id.is_empty()).map(str::to_owned),
        )?;
        env.is("the provider answer masks its key", created["settings"]["api_key"] == true, || {
            format!("the answer is {created}")
        });

        let deployed = api
            .put(&format!("servers/{}/telemetry", server.id), json!({ "provider_ids": [provider] }))
            .await?;
        let deployed: Value = deployed.decode()?;
        let running_collector = deployed["status"] == "running";
        env.is("the collector is deployed and running on node B", running_collector, || {
            format!("the deploy answered {deployed}")
        });
        if !running_collector {
            return Err(env.abort("no collector to watch for metrics"));
        }

        env.section("Metrics reach the sink");
        let arrived = env
            .wait_for(45, Duration::from_secs(2), || async {
                sink_log(env).await.contains("/v1/metrics")
            })
            .await;
        let sink_holds = sink_log(env).await;
        let collector_log = if arrived {
            String::new()
        } else {
            crate::docker::logs(&node_b, "oxploy-telemetry", 100).await.unwrap_or_default()
        };
        env.is("the collector forwards metrics to the fake OTLP endpoint", arrived, || {
            format!(
                "the sink log holds: {}; the collector logged: {}",
                sink_holds.chars().take(300).collect::<String>(),
                collector_log.chars().take(1200).collect::<String>()
            )
        });

        env.section("No key in the panel's log");
        let panel_log =
            std::fs::read_to_string(env.work_dir().join("server.log")).unwrap_or_default();
        env.is("the provider key is not in the panel log", !panel_log.contains(API_KEY), || {
            "the panel log holds the provider key".to_owned()
        });

        env.section("Removing the collector");
        let removed = api
            .send(
                reqwest::Method::DELETE,
                &format!("servers/{}/telemetry", server.id),
                None,
                Duration::from_secs(30),
            )
            .await?;
        env.is("the collector is removed", (200..300).contains(&removed.code()), || {
            removed.problem()
        });
        let status = api.get("telemetry/providers/servers").await?;
        let status: Value = status.decode()?;
        let stopped = status
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .find(|one| one["server_id"] == server.id)
            .is_some_and(|one| one["status"] == "stopped");
        env.is("the server's collector reads stopped after the removal", stopped, || {
            format!("the server statuses are {status}")
        });
        Ok(())
    })
}
