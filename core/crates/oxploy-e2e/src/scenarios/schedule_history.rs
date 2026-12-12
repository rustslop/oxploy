//! Schedule run history (P12.S03).
//!
//! A local-server schedule fired by its cron leaves a row with what the
//! command wrote, listed at `GET /schedules/{id}/executions`.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::Failure;
use crate::env::Env;

/// What the scheduled command writes, so its row can be told from any other.
const OUTPUT: &str = "hello-from-schedule-history";

/// The scenario: save a schedule that fires every second, wait for a run
/// of it, read its history.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let created = api
            .post(
                "schedules",
                json!({
                    "name": "history-schedule",
                    "cron_expression": "* * * * * *",
                    "command": format!("echo {OUTPUT}"),
                    "shell_type": "sh",
                    "schedule_type": "local-server",
                    "service_id": "",
                }),
            )
            .await?;
        let created: Value = created.decode()?;
        let id = env.need(
            "the schedule id",
            created["id"].as_str().filter(|id| !id.is_empty()).map(str::to_owned),
        )?;
        env.section("A run of the schedule");
        let ran = env
            .wait_for(45, Duration::from_secs(2), || async {
                let Ok(answer) = api.get(&format!("schedules/{id}/executions")).await else {
                    return false;
                };
                let runs: Vec<Value> = answer.decode().unwrap_or_default();
                runs.iter().any(|run| {
                    run["output"].as_str().is_some_and(|out| out.contains(OUTPUT))
                        && run["exit_code"] == 0
                })
            })
            .await;
        let answer = api.get(&format!("schedules/{id}/executions")).await?;
        let runs: Vec<Value> = answer.decode()?;
        env.is("a cron run leaves a row with its output", ran, || {
            format!("the runs listed are {runs:?}")
        });
        let kept =
            runs.iter().all(|run| run["output"].as_str().map_or(true, |text| text.len() <= 65_600));
        env.is("the output a row keeps is cut at the limit", kept, || {
            "a row keeps more than the limit".to_owned()
        });
        Ok(())
    })
}
