//! Per-service operations (P06.S02): restart, stop and start one service of
//! a stack on compose and on Swarm stack modes, and the logs of one service.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{accepted, compose_json, deploy_compose, project};
use crate::Failure;
use crate::env::Env;

/// A service that writes one line to its log and stays running.
fn service(name: &str) -> String {
    format!(
        "  {name}:\n    image: busybox:1.37\n    command: [\"sh\", \"-c\", \"echo hello-from-{name}; sleep 100000\"]\n"
    )
}

/// The scenario: two services, work on one, the other does not move.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "compose-service-ops").await?;
        let content = format!("services:\n{}{}", service("web"), service("api"));
        let stack = compose_json(
            env,
            &api,
            json!({
                "name": "svcops", "project_id": project, "compose_source_type": "raw",
                "compose_content": content,
            }),
        )
        .await?;
        let status = deploy_compose(env, &api, &stack, 60).await?;
        env.eq("the two-service stack deploys", status.as_str(), "done");
        let web = env.container("svcops-web").await?;
        let api_container = env.container("svcops-api").await?;
        env.is("both services run", web.is_some() && api_container.is_some(), || {
            format!("web={web:?} api={api_container:?}")
        });

        env.section("Restart one service");
        let restarted =
            api.post(&format!("compose/{stack}/services/web/restart"), json!({})).await?;
        accepted("restart web", &restarted)?;
        let after = env.container("svcops-api").await?;
        env.is(
            "the other service keeps its container ID across a restart",
            after == api_container,
            || format!("api was {api_container:?}, now {after:?}"),
        );
        let web_after = env
            .wait_for(20, Duration::from_secs(2), || async {
                env.container("svcops-web").await.is_ok_and(|found| found.is_some())
            })
            .await;
        env.is("the restarted service runs again", web_after, || {
            "web has no running container".to_owned()
        });

        env.section("Stop and start one service");
        let stopped = api.post(&format!("compose/{stack}/services/api/stop"), json!({})).await?;
        accepted("stop api", &stopped)?;
        let gone = env
            .wait_for(20, Duration::from_secs(2), || async {
                env.container("svcops-api").await.is_ok_and(|found| found.is_none())
            })
            .await;
        env.is("the stopped service has no running container", gone, || {
            "api still runs".to_owned()
        });
        let started = api.post(&format!("compose/{stack}/services/api/start"), json!({})).await?;
        accepted("start api", &started)?;
        let back = env
            .wait_for(20, Duration::from_secs(2), || async {
                env.container("svcops-api").await.is_ok_and(|found| found == api_container)
            })
            .await;
        env.is("start brings back the same container", back, || {
            "api did not come back with its container ID".to_owned()
        });

        env.section("Logs of one service");
        let logs = api.get(&format!("compose/{stack}/logs?service=web")).await?;
        env.eq("per-service logs answer", &logs.code(), &200);
        let logs_value: Value = logs.decode()?;
        let text = logs_value.get("logs").and_then(Value::as_str).unwrap_or_default();
        env.is(
            "the web log is web's",
            text.contains("hello-from-web") && !text.contains("hello-from-api"),
            || format!("logs were {text:?}"),
        );
        let unknown = api.get(&format!("compose/{stack}/logs?service=nope")).await?;
        env.eq("logs of a service the stack has not are 404", &unknown.code(), &404);
        let unknown =
            api.post(&format!("compose/{stack}/services/nope/restart"), json!({})).await?;
        env.eq("restarting a service the stack has not is 404", &unknown.code(), &404);

        env.section("On a Swarm stack");
        let stack_content = format!("services:\n{}", service("web"));
        let swarm = compose_json(
            env,
            &api,
            json!({
                "name": "svcstack", "project_id": project, "compose_source_type": "raw",
                "compose_content": stack_content, "compose_type": "stack",
            }),
        )
        .await?;
        let status = deploy_compose(env, &api, &swarm, 90).await?;
        env.eq("the Swarm stack deploys", status.as_str(), "done");
        let svc = "svcstack_web";
        let shown = env.wait_service(svc, "1/1", 30).await?;
        env.eq("the stack service runs one replica", shown.as_str(), "1/1");
        let stopped = api.post(&format!("compose/{swarm}/services/web/stop"), json!({})).await?;
        accepted("stop the stack service", &stopped)?;
        let shown = env.wait_service(svc, "0/0", 30).await?;
        env.eq("stop scales the stack service to zero", shown.as_str(), "0/0");
        let started = api.post(&format!("compose/{swarm}/services/web/start"), json!({})).await?;
        accepted("start the stack service", &started)?;
        let shown = env.wait_service(svc, "1/1", 30).await?;
        env.eq("start scales the stack service back", shown.as_str(), "1/1");
        let restarted =
            api.post(&format!("compose/{swarm}/services/web/restart"), json!({})).await?;
        accepted("restart the stack service", &restarted)?;
        let shown = env.wait_service(svc, "1/1", 30).await?;
        env.eq("the restarted stack service still runs one replica", shown.as_str(), "1/1");
        Ok(())
    })
}
