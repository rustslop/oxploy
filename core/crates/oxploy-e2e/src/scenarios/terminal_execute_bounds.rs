//! A command run through the API on node B is bounded and ended where the
//! API stops waiting (SRV-030, P11.S15).

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::Failure;
use crate::env::Env;

/// The scenario: a multi-MiB command and a timed-out command on node B.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.need("node B container", env.remote_container())?;

        env.section("A command writing several MiB on node B is bounded");
        let answer = api
            .post(
                "terminals/execute",
                json!({
                    "server_id": server.id,
                    "command": "dd if=/dev/zero bs=1024 count=200 2>/dev/null | tr '\\000' 'x'; dd if=/dev/zero bs=1024 count=200 2>/dev/null | tr '\\000' 'y' >&2",
                    "timeout_secs": 30
                }),
            )
            .await?;
        env.eq("the multi-MiB command answers 200", &answer.code(), &200);
        let body: Value = answer.decode()?;
        env.eq("the command exits 0", &body["exit_code"], &json!(0));
        env.eq("the answer says it was truncated", &body["truncated"], &json!(true));
        let stdout = body["stdout"].as_str().unwrap_or_default();
        let stderr = body["stderr"].as_str().unwrap_or_default();
        env.eq("stdout is bounded to 64 KiB", &stdout.len(), &(64 * 1024));
        env.eq("stderr is bounded to 64 KiB", &stderr.len(), &(64 * 1024));
        env.is(
            "stdout holds the start of what was written",
            stdout.bytes().all(|byte| byte == b'x'),
            || format!("stdout starts {:?}", &stdout[..stdout.len().min(60)]),
        );
        env.is(
            "stderr holds the start of what was written",
            stderr.bytes().all(|byte| byte == b'y'),
            || format!("stderr starts {:?}", &stderr[..stderr.len().min(60)]),
        );

        env.section("A timed-out command ends on node B");
        let answer = api
            .post(
                "terminals/execute",
                json!({
                    "server_id": server.id,
                    "command": "trap '' TERM; exec sleep 60",
                    "timeout_secs": 1
                }),
            )
            .await?;
        env.eq("the timed-out command answers 200", &answer.code(), &200);
        let body: Value = answer.decode()?;
        env.eq("the answer says it timed out", &body["timed_out"], &json!(true));
        env.eq("it carries no exit code", &body["exit_code"], &json!(null));
        let mut gone = false;
        let mut ps = String::new();
        for _ in 0..20 {
            let listed = env
                .host_exec(
                    &node_b,
                    &[],
                    &[
                        "sh",
                        "-c",
                        "for p in /proc/[0-9]*; do tr '\\0' ' ' < \"$p/cmdline\" 2>/dev/null; echo; done",
                    ],
                )
                .await?;
            ps = listed.output();
            if !ps.contains("sleep 60") {
                gone = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        env.is("the timed-out command is gone from node B", gone, || {
            format!("sleep 60 still runs on node B: {ps}")
        });
        Ok(())
    })
}
