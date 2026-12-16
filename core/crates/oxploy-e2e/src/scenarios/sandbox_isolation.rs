//! Sandbox isolation (P26.S04): disabled by default, no socket/host exposure.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::project;
use crate::Failure;
use crate::env::Env;

/// Runs the Docker sandbox isolation scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project_id = project(env, &api, "sandbox").await?;
        env.section("Sandboxes disabled by default");
        let created = api
            .post(
                &format!("projects/{project_id}/sandboxes"),
                json!({"image":"alpine:3.20","provider":"docker"}),
            )
            .await?;
        env.is("create refused when disabled", matches!(created.code(), 403 | 503), || {
            format!("expected 403/503 got {} {}", created.code(), created.problem())
        });

        env.section("Preview access denied when disabled");
        let preview = api.get("sandbox-preview/fake/token").await?;
        env.is("preview denied", matches!(preview.code(), 403 | 404), || {
            format!("got {}", preview.code())
        });
        Ok(())
    })
}
