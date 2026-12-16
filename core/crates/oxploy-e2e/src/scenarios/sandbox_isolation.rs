//! Sandbox isolation (P26.S04/AIX-006): disabled by default, enabled runtime proof.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::project;
use crate::Failure;
use crate::env::Env;

/// Runs the Docker sandbox isolation scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project_id = project(env, &api, "sandbox").await?;

        env.section("Sandboxes disabled by default");
        let created = api
            .post(
                &format!("projects/{project_id}/sandboxes"),
                json!({"image":"alpine:3.20","provider":"docker"}),
            )
            .await?;
        env.is("create refused when disabled", matches!(created.code(), 403 | 503), || {
            format!("expected 403/503 got {} {}", created.code(), created.problem())
        });

        env.section("Preview access denied when disabled");
        let preview = api.get("sandbox-preview/fake/token").await?;
        env.is("preview denied", matches!(preview.code(), 403 | 404), || {
            format!("got {}", preview.code())
        });

        // Enabled runtime proof (AIX-004/AIX-006): restart server with sandboxes enabled.
        env.section("Enable sandboxes and prove runtime isolation");
        // SAFETY: e2e scenarios run serially in one process.
        #[allow(unused_unsafe)]
        unsafe {
            std::env::set_var("OXPLOY_SANDBOXES_ENABLED", "true");
        }
        env.restart_server().await?;
        let api = env.api()?;

        // Pull image on DinD so sandbox creation succeeds.
        // The server uses DOCKER_HOST pointing to DinD; we pull through the server by
        // creating the sandbox (provisioner best-effort pulls). Use alpine:3.20.
        let created = api
            .post(
                &format!("projects/{project_id}/sandboxes"),
                json!({"image":"alpine:3.20","provider":"docker"}),
            )
            .await?;
        env.eq("create sandbox (enabled)", &created.code(), &200);
        let sbx: Value = created.decode()?;
        let sbx_id =
            env.need("sandbox id", sbx.get("id").and_then(Value::as_str).map(str::to_owned))?;
        env.eq(
            "sandbox running",
            sbx.get("status").and_then(Value::as_str).unwrap_or_default(),
            "running",
        );

        env.section("Exec works inside sandbox");
        let exec = api
            .post(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/exec"),
                json!({"command":"echo hello-sandbox"}),
            )
            .await?;
        env.eq("exec status", &exec.code(), &200);
        let exec_json: Value = exec.decode()?;
        let out = exec_json.get("output").and_then(Value::as_str).unwrap_or_default();
        env.is("exec output contains hello", out.contains("hello-sandbox"), || {
            format!("output: {out}")
        });

        env.section("No docker socket mounted");
        let sock = api.post(&format!("projects/{project_id}/sandboxes/{sbx_id}/exec"), json!({"command":"if [ -S /var/run/docker.sock ]; then echo SOCK; else echo NO_SOCK; fi"})).await?;
        env.eq("sock check status", &sock.code(), &200);
        let sock_json: Value = sock.decode()?;
        let sock_out = sock_json.get("output").and_then(Value::as_str).unwrap_or_default();
        env.is("docker socket absent", sock_out.contains("NO_SOCK"), || {
            format!("sock: {sock_out}")
        });

        env.section("Default network is none (no egress)");
        let net = api.post(&format!("projects/{project_id}/sandboxes/{sbx_id}/exec"), json!({"command":"wget -T 2 -q -O- http://1.1.1.1 >/dev/null 2>&1 && echo NET || echo NO_NET"})).await?;
        env.eq("net check status", &net.code(), &200);
        let net_json: Value = net.decode()?;
        let net_out = net_json.get("output").and_then(Value::as_str).unwrap_or_default();
        env.is("egress blocked by default", net_out.contains("NO_NET"), || {
            format!("net: {net_out}")
        });

        env.section("Preview gateway runtime (AIX-006)");
        let prev = api
            .post(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/preview"),
                json!({"port":8080}),
            )
            .await?;
        env.eq("preview create", &prev.code(), &200);
        let prev_json: Value = prev.decode()?;
        let path = env.need(
            "preview path",
            prev_json.get("path").and_then(Value::as_str).map(str::to_owned),
        )?;
        let access = api.get(path.trim_start_matches("/api/v1/")).await?;
        env.eq("preview access status", &access.code(), &200);
        let access_json: Value = access.decode()?;
        env.eq(
            "preview access ok",
            &access_json.get("ok").and_then(Value::as_bool).unwrap_or(false),
            &true,
        );
        env.eq(
            "preview bound sandbox",
            access_json.get("sandbox_id").and_then(Value::as_str).unwrap_or_default(),
            sbx_id.as_str(),
        );

        env.section("Bad preview token denied");
        let bad = api.get("sandbox-preview/bad/badtoken").await?;
        env.is("bad token denied", matches!(bad.code(), 403 | 404), || {
            format!("got {}", bad.code())
        });

        env.section("Stop sandbox");
        let stop =
            api.post(&format!("projects/{project_id}/sandboxes/{sbx_id}/stop"), json!({})).await?;
        env.eq("stop status", &stop.code(), &200);

        // restore default for other scenarios
        #[allow(unused_unsafe)]
        unsafe {
            std::env::set_var("OXPLOY_SANDBOXES_ENABLED", "false");
        }
        env.restart_server().await?;
        Ok(())
    })
}
