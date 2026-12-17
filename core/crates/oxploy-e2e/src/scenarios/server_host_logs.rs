//! Host system logs on a real systemd host (P11.S11 / SRV-027).
//!
//! The allow-list answers with what systemd says of each unit, reading
//! docker's journal gives real lines, and a unit off the list is refused.

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::real_host::register;
use crate::Failure;
use crate::env::Env;

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        env.section("Host logs on the real systemd host");
        let (server_id, _host_key_guard) = register(env, &api, "hostlogs").await?;
        let units = api.get(&format!("servers/{server_id}/logs/units")).await?;
        env.eq("the units answer is 200", &units.code(), &200);
        let units: Value = units.decode().map_err(|e| env.abort(format!("units: {e}")))?;
        env.eq("journald is available on the host", &units["available"], &Value::Bool(true));
        let docker_unit = units["units"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["unit"] == "docker").cloned());
        env.is(
            "docker is listed from systemd with its active state",
            docker_unit
                .as_ref()
                .is_some_and(|row| row["loaded"] == true && row["active"] == "active"),
            || format!("units answer: {units}"),
        );
        let logs = api.get(&format!("servers/{server_id}/logs?unit=docker&lines=20")).await?;
        env.eq("docker journal lines answer 200", &logs.code(), &200);
        let logs: Value = logs.decode().map_err(|e| env.abort(format!("logs: {e}")))?;
        env.is(
            "docker's journal yields real lines with timestamps",
            logs["unit"] == "docker"
                && logs["entries"].as_array().is_some_and(|entries| {
                    !entries.is_empty()
                        && entries
                            .iter()
                            .all(|entry| entry["timestamp"].as_str().is_some_and(|t| !t.is_empty()))
                }),
            || format!("logs answer: {logs}"),
        );
        let refused = api.get(&format!("servers/{server_id}/logs?unit=auth")).await?;
        env.eq("a unit off the allow-list is refused 422", &refused.code(), &422);
        Ok(())
    })
}
