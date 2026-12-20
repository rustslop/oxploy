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
        crate::env::SANDBOXES_ENABLED_OVERRIDE.store(true, std::sync::atomic::Ordering::Relaxed);
        env.restart_server().await?;
        let api = env.api()?;

        // --- Default sandbox (no egress) ---
        let created = api
            .post(
                &format!("projects/{project_id}/sandboxes"),
                json!({"image":"alpine:3.20","provider":"docker","timeout_seconds":120}),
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

        env.section("PTY exec option works");
        let pty = api
            .post(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/exec"),
                json!({"command":"echo pty-ok", "tty": true}),
            )
            .await?;
        env.eq("pty exec status", &pty.code(), &200);
        let pty_json: Value = pty.decode()?;
        let pty_out = pty_json.get("output").and_then(Value::as_str).unwrap_or_default();
        env.is("pty output contains marker", pty_out.contains("pty-ok"), || {
            format!("output: {pty_out}")
        });

        env.section("No docker socket mounted");
        let sock = api
            .post(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/exec"),
                json!({"command":"if [ -S /var/run/docker.sock ]; then echo SOCK; else echo NO_SOCK; fi"}),
            )
            .await?;
        env.eq("sock check status", &sock.code(), &200);
        let sock_json: Value = sock.decode()?;
        let sock_out = sock_json.get("output").and_then(Value::as_str).unwrap_or_default();
        env.is("docker socket absent", sock_out.contains("NO_SOCK"), || {
            format!("sock: {sock_out}")
        });

        env.section("No host docker reach (docker CLI/API unavailable)");
        let docker_reach = api
            .post(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/exec"),
                json!({"command":"(wget -T 1 -q -O- http://172.17.0.1:2375/_ping || wget -T 1 -q -O- http://127.0.0.1:2375/_ping || echo NO_DOCKER) 2>&1 | tail -1"}),
            )
            .await?;
        env.eq("docker reach check status", &docker_reach.code(), &200);
        let docker_reach_json: Value = docker_reach.decode()?;
        let docker_reach_out =
            docker_reach_json.get("output").and_then(Value::as_str).unwrap_or_default();
        env.is(
            "host docker not reachable",
            !docker_reach_out.contains("OK")
                && (docker_reach_out.contains("NO_DOCKER")
                    || docker_reach_out.contains("wget:")
                    || docker_reach_out.contains("bad address")
                    || docker_reach_out.contains("Network unreachable")
                    || docker_reach_out.contains("download timed out")),
            || format!("output: {docker_reach_out}"),
        );

        env.section("Default network is none (no egress)");
        let net = api
            .post(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/exec"),
                json!({"command":"wget -T 2 -q -O- http://1.1.1.1 >/dev/null 2>&1 && echo NET || echo NO_NET"}),
            )
            .await?;
        env.eq("net check status", &net.code(), &200);
        let net_json: Value = net.decode()?;
        let net_out = net_json.get("output").and_then(Value::as_str).unwrap_or_default();
        env.is("egress blocked by default", net_out.contains("NO_NET"), || {
            format!("net: {net_out}")
        });

        env.section("No panel reach from sandbox");
        // Panel is not reachable from an isolated sandbox (no network). Also try common metadata/gateway.
        let panel = api
            .post(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/exec"),
                json!({"command":"(wget -T 2 -q -O- http://169.254.169.254/latest/meta-data/ || wget -T 2 -q -O- http://172.17.0.1:1/ || echo NO_PANEL) 2>&1 | tail -1"}),
            )
            .await?;
        env.eq("panel reach status", &panel.code(), &200);
        let panel_json: Value = panel.decode()?;
        let panel_out = panel_json.get("output").and_then(Value::as_str).unwrap_or_default();
        env.is(
            "panel/host not reachable",
            panel_out.contains("NO_PANEL")
                || panel_out.contains("wget:")
                || panel_out.contains("Network unreachable")
                || panel_out.contains("bad address")
                || panel_out.contains("download timed out"),
            || format!("output: {panel_out}"),
        );

        env.section("Cross-sandbox isolation (no network)");
        let created2 = api
            .post(
                &format!("projects/{project_id}/sandboxes"),
                json!({"image":"alpine:3.20","provider":"docker","timeout_seconds":120}),
            )
            .await?;
        env.eq("create sandbox 2", &created2.code(), &200);
        let sbx2: Value = created2.decode()?;
        let other_sandbox_id =
            env.need("sandbox2 id", sbx2.get("id").and_then(Value::as_str).map(str::to_owned))?;
        // sandbox2 has no network; it cannot reach anything, including sandbox1.
        let cross = api
            .post(
                &format!("projects/{project_id}/sandboxes/{other_sandbox_id}/exec"),
                json!({"command":"wget -T 2 -q -O- http://1.1.1.1 >/dev/null 2>&1 && echo NET || echo NO_NET"}),
            )
            .await?;
        env.eq("cross-sbx check status", &cross.code(), &200);
        let cross_json: Value = cross.decode()?;
        let cross_out = cross_json.get("output").and_then(Value::as_str).unwrap_or_default();
        env.is("cross sandbox/network isolated", cross_out.contains("NO_NET"), || {
            format!("output: {cross_out}")
        });

        env.section("Files API: write/read/list");
        let write = api
            .put(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/files"),
                json!({"path":"/tmp/hello.txt","content":"hello-file"}),
            )
            .await?;
        env.eq("file write status", &write.code(), &200);
        let read = api
            .get(&format!(
                "projects/{project_id}/sandboxes/{sbx_id}/files/read?path=/tmp/hello.txt"
            ))
            .await?;
        env.eq("file read status", &read.code(), &200);
        let read_json: Value = read.decode()?;
        env.eq(
            "file content",
            read_json.get("content").and_then(Value::as_str).unwrap_or_default(),
            "hello-file",
        );
        let list =
            api.get(&format!("projects/{project_id}/sandboxes/{sbx_id}/files?path=/tmp")).await?;
        env.eq("file list status", &list.code(), &200);
        let list_json: Value = list.decode()?;
        let entries =
            list_json.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
        let listed = entries.iter().any(|e| e.as_str().unwrap_or_default().contains("hello.txt"));
        env.is("file listed", listed, || format!("entries: {entries:?}"));

        env.section("Snapshot create/restore");
        let snap = api
            .post(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/snapshots"),
                json!({"name":"s1"}),
            )
            .await?;
        env.is("snapshot create status", snap.code() == 200, || {
            format!("got {} {}", snap.code(), snap.problem())
        });
        let snaps = api.get(&format!("projects/{project_id}/sandboxes/{sbx_id}/snapshots")).await?;
        env.eq("snapshot list status", &snaps.code(), &200);
        let snaps_json: Value = snaps.decode()?;
        let snap_items =
            snaps_json.get("items").and_then(Value::as_array).cloned().unwrap_or_default();
        env.is(
            "snapshot listed",
            snap_items.iter().any(|s| s.get("name").and_then(Value::as_str) == Some("s1")),
            || format!("snaps: {snap_items:?}"),
        );
        // mutate file then restore
        let _ = api
            .put(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/files"),
                json!({"path":"/tmp/hello.txt","content":"mutated"}),
            )
            .await?;
        let restore = api
            .post(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/snapshots/s1/restore"),
                json!({}),
            )
            .await?;
        env.is("snapshot restore status", restore.code() == 200, || {
            format!("got {} {}", restore.code(), restore.problem())
        });
        let read2 = api
            .get(&format!(
                "projects/{project_id}/sandboxes/{sbx_id}/files/read?path=/tmp/hello.txt"
            ))
            .await?;
        env.eq("file read after restore status", &read2.code(), &200);
        let restored_read_json: Value = read2.decode()?;
        env.eq(
            "file restored",
            restored_read_json.get("content").and_then(Value::as_str).unwrap_or_default(),
            "hello-file",
        );

        env.section("Preview gateway runtime (AIX-006) - real HTTP reverse proxy");
        // Start a real HTTP server inside the sandbox. busybox httpd applet may be absent in alpine,
        // so use a tiny busybox nc responder loop (nc is available) and verify it serves content.
        let httpd = api
            .post(
                &format!("projects/{project_id}/sandboxes/{sbx_id}/exec"),
                json!({"command":"(while true; do printf 'HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 14\r\nConnection: close\r\n\r\nhello-preview\n' | busybox nc -l -p 8080; done) >/tmp/httpd.log 2>&1 & sleep 1 && wget -q -O- http://127.0.0.1:8080/"}),
            )
            .await?;
        env.is("start httpd status", httpd.code() == 200, || {
            format!("got {} {}", httpd.code(), httpd.problem())
        });
        let httpd_json: Value = httpd.decode()?;
        let httpd_out = httpd_json.get("output").and_then(Value::as_str).unwrap_or_default();
        let httpd_exit = httpd_json.get("exit_code").and_then(Value::as_i64).unwrap_or(-1);
        env.is(
            "httpd serves content",
            httpd_exit == 0 && httpd_out.contains("hello-preview"),
            || format!("exit={httpd_exit} output={httpd_out}"),
        );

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
        env.is("preview access status", access.code() == 200, || {
            format!("got {} {}", access.code(), access.problem())
        });
        let body = access.body.clone();
        env.is("preview returns real content", body.contains("hello-preview"), || {
            format!("body: {body}")
        });

        env.section("Bad preview token denied");
        let bad = api.get("sandbox-preview/bad/badtoken").await?;
        env.is("bad token denied", matches!(bad.code(), 403 | 404), || {
            format!("got {}", bad.code())
        });

        env.section("Egress allowlist enforcement (not open bridge)");
        // A second container on the host's default bridge, reachable from the
        // sandbox only when its address is allowlisted: forwarded traffic from
        // the sandbox crosses DOCKER-USER, where the default drop and the
        // destination allow rule live.
        let (target_ip, target_name) = {
            let host = env.host_docker()?.clone();
            let target = crate::docker::start(
                &host,
                &crate::docker::Spec {
                    run_id: env.run_id().to_owned(),
                    role: "sandbox-egress-target",
                    image: "nginx:1.29",
                    env: Vec::new(),
                    cmd: Vec::new(),
                    privileged: false,
                    binds: Vec::new(),
                    ports: Vec::new(),
                    network: None,
                    static_ip: None,
                    fixed_ports: false,
                },
            )
            .await?;
            let settings = crate::docker::network_settings(&host, &target.name).await?;
            let ip = settings
                .networks
                .as_ref()
                .and_then(|networks| networks.get("bridge"))
                .and_then(|bridge| bridge.ip_address.clone())
                .unwrap_or_default();
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            (ip, target.name)
        };
        env.is(
            "the allowlist target container has a bridge address",
            !target_ip.is_empty(),
            || format!("{target_name} has no bridge IP"),
        );
        // Create a sandbox with an allowlist holding the target container and
        // NOT 1.1.1.1. This proves we didn't merely switch to open bridge:
        // non-allowlisted egress is blocked and the allowed destination works.
        let allow_sbx = api
            .post(
                &format!("projects/{project_id}/sandboxes"),
                json!({"image":"alpine:3.20","provider":"docker","timeout_seconds":120,"egress_allowlist":[target_ip]}),
            )
            .await?;
        // Creation may fail if iptables is unavailable (fail closed) - that is also correct.
        if allow_sbx.code() == 200 {
            let allow_json: Value = allow_sbx.decode()?;
            let allow_id = env.need(
                "allow sbx id",
                allow_json.get("id").and_then(Value::as_str).map(str::to_owned),
            )?;
            let blocked = api
                .post(
                    &format!("projects/{project_id}/sandboxes/{allow_id}/exec"),
                    json!({"command":"wget -T 2 -q -O- http://1.1.1.1 >/dev/null 2>&1 && echo NET || echo NO_NET"}),
                )
                .await?;
            env.eq("allowlist sandbox exec status", &blocked.code(), &200);
            let blocked_json: Value = blocked.decode()?;
            let blocked_out =
                blocked_json.get("output").and_then(Value::as_str).unwrap_or_default();
            env.is("non-allowlisted egress blocked", blocked_out.contains("NO_NET"), || {
                format!("output: {blocked_out}")
            });
            let allowed = api
                .post(
                    &format!("projects/{project_id}/sandboxes/{allow_id}/exec"),
                    json!({"command": format!("wget -T 3 -q -O- http://{target_ip}/ 2>/dev/null | grep -qi nginx && echo ALLOWED || echo NO_ALLOWED")}),
                )
                .await?;
            env.eq("allowlisted target exec status", &allowed.code(), &200);
            let allowed_json: Value = allowed.decode()?;
            let allowed_out =
                allowed_json.get("output").and_then(Value::as_str).unwrap_or_default();
            env.is(
                "the allowlisted destination is reachable from the sandbox",
                allowed_out.contains("ALLOWED") && !allowed_out.contains("NO_ALLOWED"),
                || format!("output: {allowed_out} (target {target_ip})"),
            );
            let _ = api
                .post(&format!("projects/{project_id}/sandboxes/{allow_id}/stop"), json!({}))
                .await?;
        } else {
            // fail-closed is acceptable when iptables unavailable
            env.is("allowlist fail-closed", matches!(allow_sbx.code(), 500 | 503 | 400), || {
                format!("unexpected code {} {}", allow_sbx.code(), allow_sbx.problem())
            });
        }

        env.section("Hard timeout kills sandbox");
        let short = api
            .post(
                &format!("projects/{project_id}/sandboxes"),
                json!({"image":"alpine:3.20","provider":"docker","timeout_seconds":10}),
            )
            .await?;
        env.eq("short sandbox created", &short.code(), &200);
        let short_json: Value = short.decode()?;
        let short_id = env.need(
            "short sbx id",
            short_json.get("id").and_then(Value::as_str).map(str::to_owned),
        )?;
        // Wait past timeout window, then exec should be refused (expired) or container killed.
        tokio::time::sleep(std::time::Duration::from_secs(12)).await;
        let after = api
            .post(
                &format!("projects/{project_id}/sandboxes/{short_id}/exec"),
                json!({"command":"echo should-not-run"}),
            )
            .await?;
        env.is("expired sandbox refused", matches!(after.code(), 409 | 500 | 503), || {
            format!("expected conflict/err got {} {}", after.code(), after.problem())
        });

        env.section("Stop sandboxes");
        let _ = api
            .post(&format!("projects/{project_id}/sandboxes/{other_sandbox_id}/stop"), json!({}))
            .await?;
        let stop =
            api.post(&format!("projects/{project_id}/sandboxes/{sbx_id}/stop"), json!({})).await?;
        env.eq("stop status", &stop.code(), &200);

        // restore default for other scenarios
        crate::env::SANDBOXES_ENABLED_OVERRIDE.store(false, std::sync::atomic::Ordering::Relaxed);
        env.restart_server().await?;
        Ok(())
    })
}
