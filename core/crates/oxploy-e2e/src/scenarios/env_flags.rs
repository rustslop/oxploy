//! Build-time and runtime flags per variable (P15.S02, ENV-005).
//!
//! A git application whose Dockerfile echoes the build arguments it got
//! into the page it serves, with four variables: one for the build alone,
//! one for the container alone, one for both, and one for neither. The
//! build-only value must be in the page and absent from the running
//! service's environment; the runtime-only value the opposite way round.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{accepted, add_domain, deploy, git_app, project};
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;

async fn add_var(
    api: &ApiClient,
    app_id: &str,
    key: &str,
    value: &str,
    build_time: bool,
    runtime: bool,
) -> Result<(), Failure> {
    let response = api
        .post(
            &format!("applications/{app_id}/env-vars"),
            json!({"key": key, "value": value, "build_time": build_time, "runtime": runtime}),
        )
        .await?;
    accepted(&format!("variable {key}"), &response)
}

/// The scenario: flagged variables through a build and its container.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "envflags").await?;
        let url = env.git_url_of(crate::git::ENVFLAGS_REPO);
        let app = git_app(env, &api, &project, "envflagsapp", "dockerfile", &url).await?;

        env.section("Variables with flags");
        add_var(&api, &app.id, "BUILD_ONLY", "build-value-1", true, false).await?;
        add_var(&api, &app.id, "RUNTIME_ONLY", "runtime-value-1", false, true).await?;
        add_var(&api, &app.id, "BOTH", "both-value-1", true, true).await?;
        add_var(&api, &app.id, "NEITHER", "neither-value-1", false, false).await?;

        add_domain(&api, &app, &app.host()).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("the flagged application deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;

        env.section("What the build got");
        let status = env.wait_route(&app.host(), 200, 30).await;
        env.eq("the application answers through the proxy", &status, &200);
        let answer = env.fetch(&app.host()).await;
        env.is(
            "the build-only value reached the build",
            answer.body.contains("BUILD_ONLY=build-value-1"),
            || format!("the page is: {}", answer.body.trim()),
        );
        env.is(
            "the shared value reached the build",
            answer.body.contains("BOTH=both-value-1"),
            || format!("the page is: {}", answer.body.trim()),
        );
        env.is(
            "the runtime-only value did not reach the build",
            answer.body.contains("RUNTIME_ONLY= ") || answer.body.contains("RUNTIME_ONLY=\n"),
            || format!("the page is: {}", answer.body.trim()),
        );

        env.section("What the container got");
        let service = env.service(&app.service()).await?;
        let env_lines: Vec<String> = service.map_or_else(Vec::new, |details| details.env);
        let has = |needle: &str| env_lines.iter().any(|line| line == needle);
        env.is(
            "the runtime-only value is in the container environment",
            has("RUNTIME_ONLY=runtime-value-1"),
            || format!("the service environment is: {env_lines:?}"),
        );
        env.is(
            "the shared value is in the container environment",
            has("BOTH=both-value-1"),
            || format!("the service environment is: {env_lines:?}"),
        );
        env.is(
            "the build-only value is absent at runtime",
            !env_lines.iter().any(|line| line.starts_with("BUILD_ONLY=")),
            || format!("the service environment is: {env_lines:?}"),
        );
        env.is(
            "the neither-flagged value is nowhere at runtime",
            !env_lines.iter().any(|line| line.starts_with("NEITHER=")),
            || format!("the service environment is: {env_lines:?}"),
        );
        Ok(())
    })
}
