//! Server patching on a real systemd host (P11.S04).
//!
//! Covers SRV-010, SRV-011 and SRV-012: the pending updates of the host's
//! package manager, updating one package and all packages as background
//! jobs with logs, automatic security updates configured and restored,
//! and the reboot validation path.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::real_host::{host_command, register, sudo_command};
use crate::Failure;
use crate::env::Env;

async fn get_json(env: &Env, api: &crate::api::ApiClient, path: &str) -> Result<Value, Failure> {
    let answer = api.send(reqwest::Method::GET, path, None, Duration::from_secs(300)).await?;
    if answer.code() != 200 {
        return Err(env.abort(format!(
            "GET {path} answered {}: {}",
            answer.code(),
            answer.problem()
        )));
    }
    answer.decode().map_err(|error| env.abort(format!("GET {path}: {error}")))
}

async fn wait_job(
    api: &crate::api::ApiClient,
    job_id: &str,
    timeout: Duration,
) -> Result<Value, Failure> {
    let deadline = tokio::time::Instant::now() + timeout;
    let mut task = Value::Null;
    loop {
        let answer = api.get(&format!("tasks/{job_id}")).await?;
        if answer.code() == 200 {
            task = answer.decode().unwrap_or(Value::Null);
            let status = task["status"].as_str().unwrap_or("");
            if !matches!(status, "queued" | "running" | "cancel_requested") {
                return Ok(task);
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(task);
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn job_logs(
    env: &Env,
    api: &crate::api::ApiClient,
    server_id: &str,
    job_id: &str,
) -> Result<Value, Failure> {
    get_json(env, api, &format!("servers/{server_id}/security/jobs/{job_id}/logs")).await
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        env.section("The runner's real host as a remote server");
        let (server_id, _host_key_guard) = register(env, &api, "realpatch").await?;

        env.section("Pending package updates of the host");
        let pending = get_json(env, &api, &format!("servers/{server_id}/security/updates")).await?;
        env.eq(
            "the update check reports a supported host",
            &pending["supported"],
            &Value::Bool(true),
        );
        let manager = pending["package_manager"].as_str().unwrap_or_default().to_owned();
        env.is(
            "the host's package manager is apt or dnf",
            matches!(manager.as_str(), "apt" | "dnf"),
            || format!("package manager: {manager:?}"),
        );
        env.is(
            "the update check names the distribution and succeeded",
            pending["os_id"].as_str().is_some_and(|id| !id.is_empty() && id != "unknown")
                && pending["check_succeeded"] == true
                && pending["checked_at"].as_i64().is_some_and(|at| at > 0),
            || format!("updates: {pending}"),
        );
        let listed = pending["updates"].as_array().map_or(0, Vec::len);
        env.is(
            "the update list agrees with its total",
            pending["total_updates"].as_u64().map(|n| n as usize) == Some(listed),
            || format!("updates: {pending}"),
        );

        env.section("Automatic security updates on the real host");
        let automatic =
            get_json(env, &api, &format!("servers/{server_id}/security/updates/automatic")).await?;
        env.eq(
            "automatic updates report the host as supported",
            &automatic["supported"],
            &Value::Bool(true),
        );
        let original_enabled = automatic["enabled"].as_bool().unwrap_or(false);
        let original_time = automatic["time"].as_str().map(str::to_owned);
        let bad_time = api
            .send(
                reqwest::Method::PUT,
                &format!("servers/{server_id}/security/updates/automatic"),
                Some(json!({"enabled": true, "time": "25:99"}).to_string()),
                Duration::from_secs(60),
            )
            .await?;
        env.eq("an invalid time of day is refused 422", &bad_time.code(), &422);
        let enable_body = json!({"enabled": true, "time": "04:15"}).to_string();
        let enabled = api
            .send(
                reqwest::Method::PUT,
                &format!("servers/{server_id}/security/updates/automatic"),
                Some(enable_body),
                Duration::from_secs(600),
            )
            .await?;
        env.is("turning automatic updates on answers 200", enabled.code() == 200, || {
            enabled.problem()
        });
        let on =
            get_json(env, &api, &format!("servers/{server_id}/security/updates/automatic")).await?;
        env.is(
            "automatic updates read back on at 04:15",
            on["enabled"] == true && on["time"] == "04:15",
            || format!("automatic updates: {on}"),
        );
        if manager == "apt" {
            let config = sudo_command(&["cat", "/etc/apt/apt.conf.d/52oxploy-unattended-upgrades"])
                .unwrap_or_default();
            env.is(
                "the host holds Oxploy's security-only unattended-upgrades configuration",
                config.contains("Managed by Oxploy") && config.contains("-security"),
                || format!("apt config: {config}"),
            );
            let timer =
                sudo_command(&["cat", "/etc/systemd/system/apt-daily-upgrade.timer.d/oxploy.conf"])
                    .unwrap_or_default();
            env.is("the host timer drop-in runs at 04:15", timer.contains("04:15"), || {
                format!("timer drop-in: {timer}")
            });
            let timers = host_command("systemctl", &["is-enabled", "apt-daily-upgrade.timer"])
                .unwrap_or_default();
            env.is("the upgrade timer is enabled on the host", timers.trim() == "enabled", || {
                format!("systemctl is-enabled said: {timers}")
            });
        }
        let mut restore = json!({"enabled": original_enabled});
        if original_enabled {
            if let Some(time) = &original_time {
                restore["time"] = json!(time);
            }
        }
        let restored = api
            .send(
                reqwest::Method::PUT,
                &format!("servers/{server_id}/security/updates/automatic"),
                Some(restore.to_string()),
                Duration::from_secs(300),
            )
            .await?;
        env.is("the original automatic update setting is restored", restored.code() == 200, || {
            restored.problem()
        });
        let restored_read =
            get_json(env, &api, &format!("servers/{server_id}/security/updates/automatic")).await?;
        env.is(
            "the restored setting reads back as before",
            restored_read["enabled"].as_bool() == Some(original_enabled)
                && restored_read["time"].as_str().map(str::to_owned) == original_time,
            || format!("automatic updates after restore: {restored_read}"),
        );

        env.section("Update one package as a job");
        let bad_name = api
            .send(
                reqwest::Method::POST,
                &format!("servers/{server_id}/security/updates/package"),
                Some(json!({"package": "curl; rm -rf /"}).to_string()),
                Duration::from_secs(60),
            )
            .await?;
        env.eq("a package name with shell syntax is refused 422", &bad_name.code(), &422);
        let pending_names: Vec<String> = pending["updates"]
            .as_array()
            .map(|rows| {
                rows.iter().filter_map(|row| row["name"].as_str().map(str::to_owned)).collect()
            })
            .unwrap_or_default();
        let target = pending_names.first().cloned().unwrap_or_else(|| "curl".to_owned());
        let started = api
            .send(
                reqwest::Method::POST,
                &format!("servers/{server_id}/security/updates/package"),
                Some(json!({"package": target}).to_string()),
                Duration::from_secs(60),
            )
            .await?;
        env.eq("updating one package is accepted as a job", &started.code(), &202);
        let started_body: Value = started.decode().unwrap_or(Value::Null);
        let job_id = started_body["job_id"].as_str().unwrap_or_default().to_owned();
        env.is("the update job has an id", !job_id.is_empty(), || started_body.to_string());
        if !job_id.is_empty() {
            let task = wait_job(&api, &job_id, Duration::from_secs(600)).await?;
            env.is("the one-package update job ends done", task["status"] == "done", || {
                format!("task: {task}")
            });
            let logs = job_logs(env, &api, &server_id, &job_id).await?;
            env.is(
                "the one-package update job wrote its log and reads done",
                logs["status"] == "done"
                    && logs["logs"].as_str().is_some_and(|text| !text.trim().is_empty()),
                || format!("job logs: {logs}"),
            );
            let after =
                get_json(env, &api, &format!("servers/{server_id}/security/updates")).await?;
            let still_pending: Vec<String> = after["updates"]
                .as_array()
                .map(|rows| {
                    rows.iter().filter_map(|row| row["name"].as_str().map(str::to_owned)).collect()
                })
                .unwrap_or_default();
            env.is(
                "the updated package is no longer waiting",
                !still_pending.contains(&target) || pending_names.is_empty(),
                || format!("{target} was still in: {still_pending:?}"),
            );
        }

        env.section("Update all packages as a job");
        let all = api
            .send(
                reqwest::Method::POST,
                &format!("servers/{server_id}/security/updates/all"),
                None,
                Duration::from_secs(60),
            )
            .await?;
        env.eq("updating all packages is accepted as a job", &all.code(), &202);
        let all_body: Value = all.decode().unwrap_or(Value::Null);
        let all_id = all_body["job_id"].as_str().unwrap_or_default().to_owned();
        env.is("the update-all job has an id", !all_id.is_empty(), || all_body.to_string());
        if !all_id.is_empty() {
            let task = wait_job(&api, &all_id, Duration::from_secs(900)).await?;
            env.is("the update-all job ends done", task["status"] == "done", || {
                format!("task: {task}")
            });
            let logs = job_logs(env, &api, &server_id, &all_id).await?;
            env.is(
                "the update-all job wrote its log and reads done",
                logs["status"] == "done"
                    && logs["logs"].as_str().is_some_and(|text| !text.trim().is_empty()),
                || format!("job logs: {logs}"),
            );
        }

        env.section("Reboot validation");
        let no_confirm = api
            .send(
                reqwest::Method::POST,
                &format!("servers/{server_id}/security/reboot"),
                Some(json!({"confirm": false}).to_string()),
                Duration::from_secs(60),
            )
            .await?;
        env.eq("a reboot without confirm:true is refused 422", &no_confirm.code(), &422);
        Ok(())
    })
}
