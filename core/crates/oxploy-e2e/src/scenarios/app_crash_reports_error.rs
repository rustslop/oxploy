//! A container that exits at once reports error, never done (P04.S03),
//! and the failure says its exit code and last log line.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{deploy, image_app, project};
use crate::Failure;
use crate::api::DeploymentKind;
use crate::api::newest;
use crate::env::Env;

/// The application's name.
const NAME: &str = "crashapp";

/// What the crashing command writes before it exits with code 7.
const MARKER: &str = "boom-from-container";

/// The scenario: deploy a command that echoes and exits 7.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "crash-reports").await?;
        let app = image_app(env, &api, &project, NAME, "alpine:3").await?;
        let saved = api
            .patch_application_raw(
                &app.id,
                json!({ "command": "sh", "args": "-c \"echo boom-from-container; exit 7\"" }),
            )
            .await?;
        env.eq("the crashing command is saved", &saved.code(), &200);

        env.section("The crash is reported");
        let status = deploy(env, &api, &app).await?;
        env.eq(
            "a container that exits at once reports error, never done",
            status.as_str(),
            "error",
        );
        let deployments =
            api.deployments(DeploymentKind::Application, &app.id).await.unwrap_or_default();
        let failure =
            newest(&deployments).and_then(|d| d.error_message.clone()).unwrap_or_default();
        let log = env.deployment_log(&app.id);
        let says_marker = failure.contains(MARKER) || log.contains(MARKER);
        env.is("the failure carries the container log tail", says_marker, || {
            format!("error_message={failure:?}; deploy log tail lacks {MARKER}")
        });
        let says_code =
            failure.contains('7') || log.contains("exit code 7") || log.contains("code 7");
        env.is("the failure carries the exit code", says_code, || {
            format!("error_message={failure:?}; deploy log lacks exit code 7")
        });
        Ok(())
    })
}
