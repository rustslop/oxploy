//! Scale to zero (P21.S06, MSH-012).
//!
//! An idle app stops; the next request through the activator proxy wakes
//! it and succeeds after the wake instead of hanging.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, WHOAMI};
use crate::Failure;
use crate::api::{CreateApplication, Source};
use crate::env::Env;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = steps::project(env, &api, "scale-to-zero").await?;
        let app_id = env.need_id(
            "application id",
            api.create_application(&CreateApplication {
                name: "sleepy".to_owned(),
                project_id: project.clone(),
                source_type: Some(Source::Docker),
                docker_image: Some(WHOAMI.to_owned()),
                ..CreateApplication::default()
            })
            .await
            .map(|application| application.id),
        )?;
        let app = steps::App { id: app_id.clone(), name: "sleepy".to_owned() };
        let status = steps::deploy(env, &api, &app).await?;
        env.is("the app deploys first", status == "done", || format!("ended {status}"));

        let configured = api
            .put(
                &format!("applications/{app_id}/scale-to-zero"),
                json!({
                    "enabled": true, "idle_timeout_secs": 2, "max_waiting": 4,
                    "wake_timeout_secs": 20, "origin_port": 80
                }),
            )
            .await?;
        env.eq("scale-to-zero is configured", &configured.code(), &200);

        env.section("An idle app stops");
        let first = api.get(&format!("activator/{app_id}/")).await?;
        env.is("the first request through the activator is answered", first.code() == 200, || {
            first.problem()
        });
        let stopped = env
            .wait_for(30, Duration::from_secs(1), || async {
                match api
                    .post(&format!("applications/{app_id}/scale-to-zero/tick"), json!({}))
                    .await
                {
                    Ok(answer) => body_of(&answer.body)["stopped"] == Value::Bool(true),
                    Err(_) => false,
                }
            })
            .await;
        env.is("the idle tick stops the app", stopped, || "it never went idle".to_owned());

        env.section("The next request wakes it");
        let woken = api.get(&format!("activator/{app_id}/")).await?;
        env.is("the request after sleep succeeds after the wake", woken.code() == 200, || {
            woken.problem()
        });
        Ok(())
    })
}
