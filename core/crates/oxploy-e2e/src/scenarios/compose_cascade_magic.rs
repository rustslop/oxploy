//! A cascade and a manually run schedule give a compose its magic
//! variables (P06.S25): a compose first deployed because what it depends
//!
//! on was deployed, and one first deployed by running its schedule by
//! hand, each get their `SERVICE_*` value.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{
    accepted, compose_environment, compose_json, deploy_compose, env_value, project,
};
use crate::Failure;
use crate::env::Env;

/// A sleeper whose password is generated.
fn magic_stack(name: &str, variable: &str) -> Value {
    json!({
        "name": name, "compose_source_type": "raw",
        "compose_content": format!("services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n    environment:\n      - PW=${variable}\n"),
    })
}

/// The scenario: cascade first, then the schedule.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "cascade-magic").await?;
        let base = compose_json(env, &api, json!({
            "name": "base", "project_id": project, "compose_source_type": "raw",
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n",
        })).await?;
        let mut dependent_body = magic_stack("cascade", "SERVICE_PASSWORD_CASCADE");
        dependent_body["project_id"] = json!(project);
        let dependent = compose_json(env, &api, dependent_body).await?;
        let edge = api
            .post(
                &format!("compose/{dependent}/dependencies"),
                json!({
                    "depends_on_type": "compose", "depends_on_id": base,
                }),
            )
            .await?;
        env.is("the dependency edge is made", matches!(edge.code(), 200 | 201), || edge.problem());
        let patched =
            api.patch(&format!("compose/{dependent}"), json!({ "create_env_file": true })).await?;
        accepted("env file on for the dependent", &patched)?;

        env.section("Cascade");
        let status = deploy_compose(env, &api, &base, 60).await?;
        env.eq("the base deploys", status.as_str(), "done");
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &dependent, 90).await?;
        env.eq("the dependent is deployed by the cascade", status.as_str(), "done");
        let environment = compose_environment(&api, &dependent).await?;
        let password = env_value(&environment, "SERVICE_PASSWORD_CASCADE").unwrap_or_default();
        env.is("the cascade generated its password", password.len() == 16, || {
            format!("environment was {environment:?}")
        });
        let in_container = env.exec_in("cascade-web", &[], &["printenv", "PW"]).await;
        env.is(
            "the value reaches its container",
            in_container.is_ok_and(|r| r.succeeded() && r.stdout.trim() == password),
            || "printenv PW did not answer the stored password".to_owned(),
        );

        env.section("Schedule run by hand");
        let mut scheduled_body = magic_stack("scheduled", "SERVICE_PASSWORD_SCHED");
        scheduled_body["project_id"] = json!(project);
        let scheduled = compose_json(env, &api, scheduled_body).await?;
        let patched =
            api.patch(&format!("compose/{scheduled}"), json!({ "create_env_file": true })).await?;
        accepted("env file on for the scheduled", &patched)?;
        let schedule = api.post("schedules", json!({
            "name": "sched-run", "cron_expression": "0 0 * * *", "schedule_type": "compose", "service_id": scheduled,
        })).await?;
        env.is("the schedule is made", matches!(schedule.code(), 200 | 201), || schedule.problem());
        let schedule_json: Value = schedule.decode()?;
        let schedule_id = env.need(
            "schedule id",
            schedule_json.get("id").and_then(Value::as_str).map(str::to_owned),
        )?;
        let ran = api.post(&format!("schedules/{schedule_id}/run"), json!({})).await?;
        env.is("running the schedule is accepted", matches!(ran.code(), 200 | 202), || {
            ran.problem()
        });
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &scheduled, 90).await?;
        env.eq("the scheduled compose deploys", status.as_str(), "done");
        let environment = compose_environment(&api, &scheduled).await?;
        let password = env_value(&environment, "SERVICE_PASSWORD_SCHED").unwrap_or_default();
        env.is("the schedule run generated its password", password.len() == 16, || {
            format!("environment was {environment:?}")
        });
        let status = deploy_compose(env, &api, &scheduled, 60).await?;
        env.eq("a manual deploy after it ends", status.as_str(), "done");
        let after = compose_environment(&api, &scheduled).await?;
        env.is(
            "the manual deploy keeps that password",
            env_value(&after, "SERVICE_PASSWORD_SCHED").as_deref() == Some(password.as_str()),
            || "the password changed across the manual deploy".to_owned(),
        );
        Ok(())
    })
}
