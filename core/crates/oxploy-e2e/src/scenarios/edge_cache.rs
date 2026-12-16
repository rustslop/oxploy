//! The edge cache node (P21.S06, MSH-013).
//!
//! A cacheable static asset is served from the edge cache while the
//! origin is down: the proxy answers the cached copy and says so.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, WHOAMI};
use crate::Failure;
use crate::api::{ApplicationAction, CreateApplication, Source};
use crate::env::Env;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = steps::project(env, &api, "edge-cache").await?;
        let app_id = env.need_id(
            "application id",
            api.create_application(&CreateApplication {
                name: "cached".to_owned(),
                project_id: project.clone(),
                source_type: Some(Source::Docker),
                docker_image: Some(WHOAMI.to_owned()),
                ..CreateApplication::default()
            })
            .await
            .map(|application| application.id),
        )?;
        let app = steps::App { id: app_id.clone(), name: "cached".to_owned() };
        let status = steps::deploy(env, &api, &app).await?;
        env.is("the app deploys first", status == "done", || format!("ended {status}"));

        let configured = api
            .put(
                &format!("applications/{app_id}/scale-to-zero"),
                json!({
                    "enabled": true, "idle_timeout_secs": 600, "origin_port": 80,
                    "edge_cache_enabled": true, "cache_max_bytes": 1048576
                }),
            )
            .await?;
        env.eq("the edge cache is configured", &configured.code(), &200);

        env.section("A static asset is cached at the edge");
        let first = api.get(&format!("activator/{app_id}/note.txt")).await?;
        env.eq("the origin answers the first request", &first.code(), &200);

        env.section("While the origin is down the cache serves");
        let stopped = api.application(&app.id, ApplicationAction::Stop).await?;
        env.eq("the origin is stopped", &stopped.code(), &200);
        let cached = api.get(&format!("activator/{app_id}/note.txt")).await?;
        env.is(
            "the cached asset is served with the origin down",
            cached.code() == 200 && cached.body.contains("Hostname:"),
            || cached.problem(),
        );
        let _ = body_of(&cached.body);
        Ok(())
    })
}
