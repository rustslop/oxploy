//! Automation schedules (P20.S03, AUT-004): a plain-English schedule
//! is accepted, a bad one is 422, and a due schedule fires on the real
//! running stack (the scheduler tick).
use crate::Failure;
use crate::env::Env;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::time::Duration;

fn cmd(text: &str) -> Value {
    json!({ "kind": "command", "command": text })
}

/// The scenario (see the module docs).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;

        env.section("A bad schedule is rejected with 422");
        let bad = api
            .send_with_headers(
                reqwest::Method::POST,
                "automation/schedules",
                Some(
                    json!({
                        "name": "bad-sched",
                        "target_type": "procedure",
                        "target_id": "nope",
                        "expression": "every day at 25:00"
                    })
                    .to_string(),
                ),
                Duration::from_secs(30),
                &[],
            )
            .await?;
        env.eq("a bad plain-English schedule is a 422", &bad.code(), &422);

        env.section("A plain-English schedule is accepted and shows next run");
        let procedure = api
            .post(
                "automation/procedures",
                json!({
                    "name": "sched-proc",
                    "stages": [[cmd("echo schedule-fired")]],
                }),
            )
            .await?;
        let procedure: Value = procedure.decode()?;
        let procedure_id = env.need("procedure id", procedure["id"].as_str().map(str::to_owned))?;

        let created = api
            .post(
                "automation/schedules",
                json!({
                    "name": "every-minute",
                    "target_type": "procedure",
                    "target_id": procedure_id,
                    "expression": "every minute",
                    "timezone": "UTC"
                }),
            )
            .await?;
        let created: Value = created.decode()?;
        let schedule_id = env.need("schedule id", created["id"].as_str().map(str::to_owned))?;
        env.eq(
            "plain English parsed to the cron form",
            &created["cron_expression"].as_str().unwrap_or(""),
            &"* * * * *",
        );
        env.is(
            "the schedule shows a next run",
            created["next_run_at"].as_str().is_some_and(|s| !s.is_empty()),
            || format!("{created}"),
        );

        env.section("A due schedule fires on the real running stack");
        let fired = env
            .wait_for(150, Duration::from_secs(3), || async {
                let Ok(answer) = api.get("automation/runs").await else { return false };
                let runs: Value = answer.decode().unwrap_or_default();
                runs["data"].as_array().into_iter().flatten().any(|r| {
                    r["procedure_id"].as_str() == Some(procedure_id.as_str())
                        && r["kind"].as_str() == Some("procedure")
                })
            })
            .await;
        env.is("the plain-English schedule fired a procedure run", fired, || {
            "no run appeared for the scheduled procedure".to_owned()
        });

        let schedules = api.get("automation/schedules?per_page=100").await?;
        let schedules: Value = schedules.decode()?;
        let schedule = schedules["data"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|s| s["id"].as_str() == Some(schedule_id.as_str()))
            .cloned()
            .unwrap_or(Value::Null);
        env.is(
            "the schedule records its last run",
            schedule["last_run_at"].as_str().is_some_and(|s| !s.is_empty()),
            || format!("{schedule}"),
        );
        Ok(())
    })
}
