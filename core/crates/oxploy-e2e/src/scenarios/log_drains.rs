//! Log drains (P12.S04).
//!
//! A Fluent Bit drain the panel starts on node B forwards what an
//! opted-in compose service writes to a fake HTTP sink (a small Python
//! server the runner puts on node B), for each generated kind; a
//! service that did not opt in stays out; `kind: none` removes the
//! container; and no key is in the panel's log.
//!
//! The sink runs on node B because the drain runs there: it is published
//! on the loopback of node B's network namespace, where the drain's
//! host-network container reaches it, and the runner reads what it took
//! from its Docker log. New Relic and CloudWatch get a second, TLS
//! sink: nrlogs dials TLS whatever its config says, and
//! cloudwatch_logs hands its TLS context to the AWS client either
//! way, so no plain-HTTP sink can ever take their POSTs
//! (OBS-015/016); the drain is told not to verify the sink's
//! self-signed certificate, by its loopback address.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::time::sleep;

use super::steps::{accepted, project};
use crate::Failure;
use crate::api::{CreateCompose, DeploymentKind};
use crate::env::Env;
use crate::nodes::Node;

/// The line the opted-in service writes, over and over.
const MARKER: &str = "drain-marker-1234";

/// The line the service that did not opt in writes.
const QUIET: &str = "quiet-marker-5678";

/// The fake keys the drains are saved with: secrets of the test, absent
/// from every log is the check.
const AXIOM_KEY: &str = "test-axiom-key-1234";
const LICENSE_KEY: &str = "test-license-key-1234";
const AWS_SECRET: &str = "test-aws-secret-1234";

/// The sink: answers 200 to everything, writes one line per POST to its
/// log (path, the AWS target where there is one, and the body with any
/// gzip taken off), and never the Authorization value.
const SINK_SCRIPT: &str = r#"from http.server import BaseHTTPRequestHandler, HTTPServer
import gzip
class H(BaseHTTPRequestHandler):
    def _take(self):
        n = int(self.headers.get('Content-Length', 0) or 0)
        body = self.rfile.read(n) if n else b''
        if body[:2] == b'\x1f\x8b':
            try:
                body = gzip.decompress(body)
            except Exception:
                pass
        text = body.decode('utf-8', 'replace')
        target = self.headers.get('X-Amz-Target', '')
        print('SINKPOST ' + self.path + ' target=' + target + ' body=' + text[:2000], flush=True)
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.end_headers()
        self.wfile.write(b'{}')
    def do_POST(self):
        self._take()
    def do_GET(self):
        self._take()
    def do_PUT(self):
        self._take()
    def log_message(self, *args):
        pass
HTTPServer(('0.0.0.0', 8080), H).serve_forever()
"#;

/// The TLS sink: the plain one, wrapped in TLS with a self-signed
/// certificate for 127.0.0.1 (a stand-in's, made for this scenario and
/// good for ten years from 2026). New Relic's nrlogs plugin dials TLS
/// whatever its config says, so this is the only sink it can reach.
const TLS_SINK_SCRIPT: &str = r#"from http.server import BaseHTTPRequestHandler, HTTPServer
import gzip, ssl
CERT = '''-----BEGIN CERTIFICATE-----
MIIDJTCCAg2gAwIBAgIUCgsUqsABzWhiUsemgtjbmsyffgowDQYJKoZIhvcNAQEL
BQAwFDESMBAGA1UEAwwJMTI3LjAuMC4xMB4XDTI2MTIxNTE1NDgwM1oXDTM2MTIx
MjE1NDgwM1owFDESMBAGA1UEAwwJMTI3LjAuMC4xMIIBIjANBgkqhkiG9w0BAQEF
AAOCAQ8AMIIBCgKCAQEAvIkX4HBC1CdcO8atnpO6DS+khHKlXiBhWUAOcVEbOs7o
8CyZHbOYd7PSORfjuzzbTHSE/LZP/p8M8p2EX1NH/54/eSFMw4Aa+t7PTdgkhDCn
Dc+l5M35/7JR+/gFGHD0Lu4U5m6I316Icru7+G+PwerodT4CrsdlOfUzb68+SOIx
Vx2PW99RkQHnhivoXSUoagnjEQfkutlUigNCH5iiyH83WuOmeapje1VAvcL/r5g/
iFva78R3d8s8HHpcHOQhlzzyRXqf+xBwr6ALWPO5GfUAFAO7ik0Nlepwpr7E1Kld
BQWEkA9e6ZET1kM/6FewGYv6P2INNFoq9tvhNYUOQQIDAQABo28wbTAdBgNVHQ4E
FgQU/QDOthMiaKGZBZ410f9G5rhnBO0wHwYDVR0jBBgwFoAU/QDOthMiaKGZBZ41
0f9G5rhnBO0wDwYDVR0TAQH/BAUwAwEB/zAaBgNVHREEEzARhwR/AAABgglsb2Nh
bGhvc3QwDQYJKoZIhvcNAQELBQADggEBAA2CNmX4755vLqy7KmB0S9X+xBjcThsI
uhh/pEiFEI5ksVx/w8lRvCzzVZ7qyFA/0LFSR1SIzzBD+Gsq9RRfESWGgC2ELGv+
txnfjdvBJuTPgwF9h2oj/GBs+fL7+cA5j78pLA5QsCyusKf5FeDxurQHL5ghbDzy
16vd03zrqtDG9igZ7nFI1gr7poOwrm21Rhvx0YDeRvPANdU0vXDJvPuHeNVKo0BH
s4BxMzfkUqkYbic114+NrQmFQlg7p4AQW0yABk1cmIjsuxsXESbbA2K4umD0Mf6R
jRVGB82+PwssLKVLxU6EdIvcCW6JMRIiNh0esWEBI/scn96nAYtIaz0=
-----END CERTIFICATE-----'''
KEY = '''-----BEGIN PRIVATE KEY-----
MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQC8iRfgcELUJ1w7
xq2ek7oNL6SEcqVeIGFZQA5xURs6zujwLJkds5h3s9I5F+O7PNtMdIT8tk/+nwzy
nYRfU0f/nj95IUzDgBr63s9N2CSEMKcNz6Xkzfn/slH7+AUYcPQu7hTmbojfXohy
u7v4b4/B6uh1PgKux2U59TNvrz5I4jFXHY9b31GRAeeGK+hdJShqCeMRB+S62VSK
A0IfmKLIfzda46Z5qmN7VUC9wv+vmD+IW9rvxHd3yzwcelwc5CGXPPJFep/7EHCv
oAtY87kZ9QAUA7uKTQ2V6nCmvsTUqV0FBYSQD17pkRPWQz/oV7AZi/o/Yg00Wir2
2+E1hQ5BAgMBAAECggEAL9hcqlTi6MMKWZMcaWNU8la2WfRcOgxemA80+xXZoq1y
mMzAmLSEi1Ajl+CTpucVQgxJ2XYMy/GiEAngV26jlV+b/Qnx2KUwc5zKoBcrgS51
noAlOfD5siWXP6nb5S15ElXSEP5ZFtJ/LxqsY6owIcaS8nnnpWItsq0ivgOLe2QX
5HF0q3AQYUbIO7n0BPA1wVCFGtMKzoyXP7Mq6c4CJ2SvDFp/XuKqCH+57q09ScQp
+L2kBvcXQzxhP+67OYoMlB0+WuWT0SbgjOvPR10tR1/1QQ6ZoS8EQxlDGH/8WNpm
qlf+uf93La3X6mYUvlLqphknaGLaMIbBR8wsSfHLnwKBgQDqNJRpqZcB7PpBF4D9
LkXtXWBL31Jw9UK8M7XoKjs1oKRwEGB9YWVjbcP4jWXz2tbJjCGDmwMCP2VC+gYo
OrcxcKZRqdBcc7uw/kNUGqOvbgp9Alil6o51z2kIBOIkhns0YWryHfPtRWE5Ux5x
idBEfJOAurMjNMRKL0/vW7bgnwKBgQDOFIfqA4M+dxbL0gvbUqP9XxW/QWgoKZ4r
2LFwcoHKsIjcUQ2ugsrqgEK0VoTONwOq/5jcunWtXfYjrLGthLVMWWLky2nhpuvO
thb+E7EJ+oWU3sSCjV0XDdV4xGqrmx+c0VcPP4Bgm3tt3lI4LbmD/p+fGynv8RYr
bKuRNwtFHwKBgQDUVbFMjrXayBgnVYDbic1aI3M/tovO332Ola9ReqBNwYP0GdTx
N5EtcQHgYYnSaVCcUBC+eZZjvkg3TeixJnKaP1B672N5vm+nSw6NvM00KqcVqT/n
xN090DqgS5UfmlEvLzc/pYpWTrWTvFj4hQKuZOdyKVJqE9f2jiiBkPwfbwKBgBr2
xr3QzdhbfqkWh6Sf0IMzcMYAid9Parmz9auP3/mkVZP2KwMda+148MFl3KSawCkc
nmSrJQCVHcKXMvxQM+SUgYMMNoNm8s2uN53w96YlmFrdNvsaAgclMTxG/uoLNvyu
y2RcW7DIR0Md5sYg/XgO1dXcmQUjF1KBOoWanSfjAoGBAJQPcbaAt298IiOEh2IH
8tlAZ9qo20dWboxwjYKxKZJxvgfSMfVnuIj4I/WqJuooTM3fVk+N/PA/TCkYBNcz
xjSETqU0DyOJlNvL6YY6jiuNgCpBgzM0eU+A63oH19VKwZGs6PBBoK3p3FDQO/B7
ftPB1enKM+o8knZaBOMZqDff
-----END PRIVATE KEY-----'''
open('/tmp/sink-cert.pem', 'w').write(CERT)
open('/tmp/sink-key.pem', 'w').write(KEY)
class H(BaseHTTPRequestHandler):
    def _take(self):
        n = int(self.headers.get('Content-Length', 0) or 0)
        body = self.rfile.read(n) if n else b''
        if body[:2] == b'\x1f\x8b':
            try:
                body = gzip.decompress(body)
            except Exception:
                pass
        text = body.decode('utf-8', 'replace')
        target = self.headers.get('X-Amz-Target', '')
        print('SINKPOST ' + self.path + ' target=' + target + ' body=' + text[:2000], flush=True)
        body = b'{"nextSequenceToken": "sink-token"}' if target.endswith('PutLogEvents') else b'{}'
        self.send_response(200)
        self.send_header('Content-Type', 'application/json')
        self.send_header('x-amzn-RequestId', 'sink-request-id')
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_POST(self):
        self._take()
    def log_message(self, *args):
        pass
server = HTTPServer(('0.0.0.0', 8080), H)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain('/tmp/sink-cert.pem', '/tmp/sink-key.pem')
server.socket = ctx.wrap_socket(server.socket, server_side=True)
server.serve_forever()
"#;

/// What the sink on node B has logged so far.
async fn sink_log(env: &Env) -> String {
    let Ok(node_b) = env.node(Node::B) else { return String::new() };
    let name = format!("oxploy-e2e-{}-sink", env.run_id());
    crate::docker::logs(node_b, &name, 2000).await.unwrap_or_default()
}

/// What the TLS sink on node B has logged so far.
async fn tls_sink_log(env: &Env) -> String {
    let Ok(node_b) = env.node(Node::B) else { return String::new() };
    let name = format!("oxploy-e2e-{}-sinks", env.run_id());
    crate::docker::logs(node_b, &name, 2000).await.unwrap_or_default()
}

/// Wait until the TLS sink's log holds every needle.
async fn wait_tls_sink(env: &Env, needles: &[&str]) -> bool {
    env.wait_for(45, Duration::from_secs(2), || async {
        let text = tls_sink_log(env).await;
        needles.iter().all(|needle| text.contains(needle))
    })
    .await
}

/// Wait until the sink's log holds every needle.
async fn wait_sink(env: &Env, needles: &[&str]) -> bool {
    env.wait_for(45, Duration::from_secs(2), || async {
        let text = sink_log(env).await;
        needles.iter().all(|needle| text.contains(needle))
    })
    .await
}

/// Save a drain of `body` on the remote server and require it started.
async fn save_drain(
    env: &mut Env,
    server_id: &str,
    label: &str,
    body: Value,
) -> Result<(), Failure> {
    let api = env.api()?;
    let saved = api.put(&format!("servers/{server_id}/log-drain"), body).await?;
    let saved: Value = saved.decode()?;
    let running = saved["container"]["running"] == true;
    env.is(&format!("the {label} drain is saved and running"), running, || {
        format!("the answer is {saved}")
    });
    if running { Ok(()) } else { Err(env.abort(format!("the {label} drain did not start"))) }
}

/// The compose text: one service opted in with the label, one not.
fn compose_text() -> String {
    format!(
        "services:\n  talker:\n    image: busybox:latest\n    command: [\"sh\", \"-c\", \"while true; do echo {MARKER}; sleep 2; done\"]\n    labels: [\"com.oxploy.log-drain=true\"]\n  quiet:\n    image: busybox:latest\n    command: [\"sh\", \"-c\", \"while true; do echo {QUIET}; sleep 2; done\"]\n"
    )
}

/// The scenario: sink, four drains in turn, the compose, then none.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();

        env.section("The fake sink on node B");
        let sink = crate::docker::start(
            &node_b,
            &crate::docker::Spec {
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
        let sink_port = sink.ports.get(&8080).map_or(0, |addr| addr.port());
        env.is("the sink published its port", sink_port > 0, || "it published none".to_owned());
        let base = format!("http://127.0.0.1:{sink_port}");
        // The TLS twin, for New Relic: nrlogs dials TLS whatever its
        // config says, so a plain sink can never take its POSTs.
        let tls_sink = crate::docker::start(
            &node_b,
            &crate::docker::Spec {
                run_id: env.run_id().to_owned(),
                role: "sinks",
                image: "python:3-alpine",
                env: Vec::new(),
                cmd: vec![
                    "python3".to_owned(),
                    "-u".to_owned(),
                    "-c".to_owned(),
                    TLS_SINK_SCRIPT.to_owned(),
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
        let tls_sink_port = tls_sink.ports.get(&8080).map_or(0, |addr| addr.port());
        env.is("the TLS sink published its port", tls_sink_port > 0, || {
            "it published none".to_owned()
        });
        let base_tls = format!("https://127.0.0.1:{tls_sink_port}");

        // The drain's config directory on node B, made before the panel
        // writes into it over SFTP.
        let remote_name = env.need("node B container name", env.remote_container())?;
        let drain_dir = env.data_dir().join("log-drain").to_string_lossy().into_owned();
        let made = env.host_exec(&remote_name, &[], &["mkdir", "-p", &drain_dir]).await?;
        env.is("node B holds the drain config dir", made.succeeded(), || made.output());

        env.section("Axiom, with the compose deployed to node B");
        save_drain(
            env,
            &server.id,
            "axiom",
            json!({
                "kind": "axiom",
                "axiom": { "api_key": AXIOM_KEY, "dataset": "drainsink", "domain": base },
            }),
        )
        .await?;
        // Node B runs the compose standalone: it is not joined to the
        // panel host's swarm, and a raw compose needs no proxy on it.
        let patched = api
            .patch(&format!("servers/{}", server.id), json!({ "runtime_target": "standalone" }))
            .await?;
        env.eq("node B runs on the standalone runtime", &patched.code(), &200);
        let project = project(env, &api, "drains").await?;
        let stack = env.need_id(
            "compose id",
            api.create_compose(&CreateCompose {
                name: "drainstack".to_owned(),
                project_id: project,
                compose_source_type: Some("raw".to_owned()),
                server_id: None,
            })
            .await
            .map(|answer| answer.id),
        )?;
        let text = api
            .patch(
                &format!("compose/{stack}"),
                json!({ "compose_content": compose_text(), "server_id": server.id }),
            )
            .await?;
        accepted("compose text", &text)?;
        let response = api.deploy_compose(&stack).await?;
        accepted("compose deploy", &response)?;
        let status = env.wait_deploy(DeploymentKind::Compose, &stack, 40).await?;
        if status != "done" {
            let logs = api.get(&format!("compose/{stack}/logs")).await?;
            let mut detail = logs.body;
            let root = env.data_dir().join("deployments");
            if let Ok(entries) = std::fs::read_dir(&root) {
                for entry in entries.flatten() {
                    let text =
                        std::fs::read_to_string(entry.path().join("log")).unwrap_or_default();
                    if !text.is_empty() {
                        detail.push_str(&text);
                    }
                }
            }
            let tail: String = detail.chars().skip(detail.len().saturating_sub(3000)).collect();
            return Err(
                env.abort(format!("the compose deploy ended as {status}; its log tail: {tail}"))
            );
        }
        env.pass("the compose deploys to node B");
        let reached = wait_sink(env, &[MARKER, "/v1/ingest/drainsink"]).await;
        let sink_seen = sink_log(env).await;
        env.is("the opted-in service's logs reach the Axiom sink", reached, || {
            format!("the sink log holds: {}", sink_seen.chars().take(600).collect::<String>())
        });
        sleep(Duration::from_secs(6)).await;
        let quiet_out = sink_log(env).await.contains(QUIET);
        env.is("the service that did not opt in stays out", !quiet_out, || {
            "the quiet marker reached the sink".to_owned()
        });

        env.section("New Relic");
        save_drain(
            env,
            &server.id,
            "new relic",
            json!({
                "kind": "new_relic",
                "newrelic": { "license_key": LICENSE_KEY, "base_uri": format!("{base_tls}/log/v1") },
            }),
        )
        .await?;
        let reached = wait_tls_sink(env, &[MARKER, "/log/v1"]).await;
        let drain_log =
            crate::docker::logs(&node_b, "oxploy-log-drain", 100).await.unwrap_or_default();
        let tls_seen = tls_sink_log(env).await;
        env.is("the logs reach the New Relic sink", reached, || {
            format!(
                "no POST to the New Relic path held the marker; the TLS sink logged: {}; the drain logged: {}",
                tls_seen.chars().take(600).collect::<String>(),
                drain_log.chars().take(1500).collect::<String>()
            )
        });

        env.section("CloudWatch");
        save_drain(
            env,
            &server.id,
            "cloudwatch",
            json!({
                "kind": "cloudwatch",
                "cloudwatch": {
                    "access_key_id": "test-access-key",
                    "secret_access_key": AWS_SECRET,
                    "region": "us-east-1",
                    "group": "oxploy-e2e",
                    "endpoint": base_tls,
                },
            }),
        )
        .await?;
        let reached = wait_tls_sink(env, &[MARKER, "PutLogEvents"]).await;
        let sink_seen = tls_sink_log(env).await;
        let drain_log_cw =
            crate::docker::logs(&node_b, "oxploy-log-drain", 100).await.unwrap_or_default();
        env.is("the logs reach the CloudWatch sink as PutLogEvents", reached, || {
            format!(
                "the sink log holds: {}; the drain logged: {}",
                sink_seen.chars().take(600).collect::<String>(),
                drain_log_cw.chars().take(1500).collect::<String>()
            )
        });

        env.section("A custom config");
        let custom_config = format!(
            "[SERVICE]\n    Flush     2\n    Parsers_File  /parsers.conf\n[INPUT]\n    Name              forward\n    Listen            127.0.0.1\n    Port              24224\n[OUTPUT]\n    Name            http\n    Match           *\n    Host            127.0.0.1\n    Port            {sink_port}\n    URI             /custom\n    format          json\n"
        );
        save_drain(
            env,
            &server.id,
            "custom",
            json!({
                "kind": "custom",
                "custom": { "config": custom_config },
            }),
        )
        .await?;
        let reached = wait_sink(env, &[MARKER, "/custom"]).await;
        env.is("the logs reach the custom sink", reached, || {
            "no POST to /custom held the marker".to_owned()
        });

        env.section("None removes the drain");
        let saved =
            api.put(&format!("servers/{}/log-drain", server.id), json!({ "kind": "none" })).await?;
        let saved: Value = saved.decode()?;
        env.is(
            "kind none removes the drain container",
            saved["container"].is_null() && saved["kind"] == "none",
            || format!("the answer is {saved}"),
        );

        env.section("No key in the panel's log");
        let panel_log =
            std::fs::read_to_string(env.work_dir().join("server.log")).unwrap_or_default();
        for key in [AXIOM_KEY, LICENSE_KEY, AWS_SECRET] {
            env.is(
                &format!("the key {key} is not in the panel log"),
                !panel_log.contains(key),
                || "the panel log holds a drain key".to_owned(),
            );
        }
        Ok(())
    })
}
