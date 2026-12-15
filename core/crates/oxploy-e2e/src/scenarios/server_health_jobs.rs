//! Server health jobs on a disposable node B (SRV-013, SRV-014, SRV-018,
//! P11.S05): reachability and disk checks with alerts on state change, and
//! the threshold-triggered cleanup with its history row.
//!
//! Disk usage is made real the honest way: a 16 MiB tmpfs is mounted inside
//! node B and filled past the alert and cleanup thresholds, so `df -P` on
//! node B crosses both. Reachability is made real by stopping node B's
//! sshd and starting it again, through node B's own container.

use std::time::Duration;

use futures_util::future::BoxFuture;
use reqwest::Method;
use serde_json::{Value, json};

use crate::Failure;
use crate::env::Env;

const MOUNT: &str = "/mnt/p11d";

/// `POST /servers/{id}/health/check` with room for a slow probe.
async fn check(
    env: &mut Env,
    api: &crate::api::ApiClient,
    server_id: &str,
) -> Result<Value, Failure> {
    let answer = api
        .send(
            Method::POST,
            &format!("servers/{server_id}/health/check"),
            None,
            Duration::from_secs(180),
        )
        .await?;
    env.eq("the health check answers 200", &answer.code(), &200);
    Ok(answer.decode()?)
}

/// The scenario: disk alert and cleanup on a filled mount, then a node
/// that goes away and comes back.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let container_b = env.need("node B's container", env.remote_container())?;
        let id = server.id.clone();

        env.section("Health settings on node B");
        let updated = api
            .put(
                &format!("servers/{id}/health"),
                json!({
                    "unreachable_threshold": 2,
                    "disk_alert_threshold": 80,
                    "docker_cleanup_threshold": 80,
                    "auto_cleanup_on_threshold": true,
                }),
            )
            .await?;
        env.eq("updating the health settings answers 200", &updated.code(), &200);
        let body = check(env, &api, &id).await?;
        env.is(
            "node B is reachable and usable",
            body["health"]["is_reachable"] == json!(true)
                && body["health"]["is_usable"] == json!(true),
            || format!("the check answered {body}"),
        );
        env.is(
            "a disk reading was stored",
            body["health"]["disk_usage_percent"].is_number(),
            || format!("the check answered {body}"),
        );

        env.section("Node B's disk fills past the thresholds");
        let filled = env
            .host_exec(
                &container_b,
                &[],
                &[
                    "sh",
                    "-c",
                    &format!(
                        "mkdir -p {MOUNT} && mount -t tmpfs -o size=16m tmpfs {MOUNT} && dd if=/dev/zero of={MOUNT}/fill bs=1M count=15 2>/dev/null && df -P {MOUNT}"
                    ),
                ],
            )
            .await?;
        env.is(
            "the tmpfs on node B is filled",
            filled.succeeded() && filled.output().contains('9'),
            || format!("the fill answered: {}", filled.output()),
        );
        let updated =
            api.put(&format!("servers/{id}/health"), json!({"disk_mount": MOUNT})).await?;
        env.eq("pointing the disk check at the mount answers 200", &updated.code(), &200);
        let body = check(env, &api, &id).await?;
        env.is("the high-disk alert fired", body["disk_alert_sent"] == json!(true), || {
            format!("the check answered {body}")
        });
        env.is(
            "the reading is past the threshold and the alert is active",
            body["health"]["disk_usage_percent"].as_i64().is_some_and(|used| used >= 80)
                && body["health"]["disk_alert_active"] == json!(true),
            || format!("the check answered {body}"),
        );
        let cleanup_job = body["cleanup_job_id"].as_str().map(str::to_owned);
        env.is("a cleanup job was queued by the threshold", cleanup_job.is_some(), || {
            format!("the check answered {body}")
        });
        let body = check(env, &api, &id).await?;
        env.is(
            "the same episode does not alert twice",
            body["disk_alert_sent"] == json!(false) && body["cleanup_job_id"].is_null(),
            || format!("the second check answered {body}"),
        );

        env.section("The threshold cleanup writes its history row");
        let mut history: Option<Value> = None;
        for _ in 0..40 {
            let answer = api.get(&format!("servers/{id}/cleanup-executions?limit=5")).await?;
            let body: Value = answer.decode()?;
            if let Some(rows) = body["executions"].as_array() {
                history = rows
                    .iter()
                    .find(|row| {
                        row["trigger"] == json!("threshold")
                            && cleanup_job.as_deref() == row["job_id"].as_str()
                    })
                    .cloned();
            }
            if history.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        let recorded = history.is_some();
        env.is("a threshold cleanup execution was recorded", recorded, || {
            String::from("no threshold execution within two minutes")
        });
        if let Some(row) = &history {
            env.is(
                "the recorded cleanup succeeded over a full disk",
                row["status"] == json!("success")
                    && row["disk_usage_before"].as_i64().is_some_and(|used| used >= 80),
                || format!("the execution answered {row}"),
            );
        }

        env.section("Emptying the mount re-arms the alert");
        let emptied =
            env.host_exec(&container_b, &[], &["sh", "-c", &format!("rm -f {MOUNT}/fill")]).await?;
        env.is("the fill was removed on node B", emptied.succeeded(), || {
            format!("the removal answered: {}", emptied.output())
        });
        let body = check(env, &api, &id).await?;
        env.is(
            "usage below the recovery margin clears the active alert",
            body["health"]["disk_alert_active"] == json!(false)
                && body["disk_alert_sent"] == json!(false),
            || format!("the check answered {body}"),
        );

        env.section("Node B stops answering, then answers again");
        let stopped = env
            .host_exec(
                &container_b,
                &[],
                &[
                    "sh",
                    "-c",
                    "for p in $(pgrep sshd); do kill -9 $p 2>/dev/null; done; sleep 1; pgrep sshd || echo sshd-stopped",
                ],
            )
            .await?;
        env.is("node B's sshd was stopped", stopped.output().contains("sshd-stopped"), || {
            format!("the stop answered: {}", stopped.output())
        });
        let body = check(env, &api, &id).await?;
        env.is(
            "the first lost check counts without alerting",
            body["health"]["unreachable_count"] == json!(1)
                && body["reachability_alert_sent"].is_null(),
            || format!("the check answered {body}"),
        );
        let body = check(env, &api, &id).await?;
        env.is(
            "the second lost check alerts once",
            body["reachability_alert_sent"] == json!("unreachable")
                && body["health"]["unreachable_alert_sent"] == json!(true)
                && body["health"]["is_reachable"] == json!(false),
            || format!("the check answered {body}"),
        );
        let body = check(env, &api, &id).await?;
        env.is(
            "a third lost check does not alert again",
            body["reachability_alert_sent"].is_null()
                && body["health"]["unreachable_alert_sent"] == json!(true),
            || format!("the check answered {body}"),
        );

        let started = env
            .host_exec(
                &container_b,
                &[],
                &[
                    "/usr/sbin/sshd",
                    "-E",
                    "/var/log/sshd.log",
                    "-o",
                    "PermitRootLogin=prohibit-password",
                    "-o",
                    "PasswordAuthentication=no",
                    "-o",
                    "KbdInteractiveAuthentication=no",
                    "-o",
                    "AllowStreamLocalForwarding=yes",
                    "-o",
                    "AllowTcpForwarding=yes",
                ],
            )
            .await?;
        env.is("node B's sshd was started again", started.succeeded(), || {
            format!("the start answered: {}", started.output())
        });
        let mut recovered: Option<Value> = None;
        for _ in 0..20 {
            match check(env, &api, &id).await {
                Ok(body) if body["reachability_alert_sent"] == json!("recovered") => {
                    recovered = Some(body);
                    break;
                }
                _ => tokio::time::sleep(Duration::from_secs(3)).await,
            }
        }
        let back = recovered.is_some();
        env.is("the returning node alerts its recovery once", back, || {
            String::from("no recovered alert within a minute of sshd returning")
        });
        if let Some(body) = &recovered {
            env.is(
                "the server is reachable with its outage cleared",
                body["health"]["is_reachable"] == json!(true)
                    && body["health"]["unreachable_count"] == json!(0)
                    && body["health"]["unreachable_alert_sent"] == json!(false),
                || format!("the recovering check answered {body}"),
            );
        }
        Ok(())
    })
}
