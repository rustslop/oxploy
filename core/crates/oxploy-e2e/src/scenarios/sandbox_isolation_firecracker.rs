//! Firecracker sandbox (P26.S05): returns 422 when KVM unavailable.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::project;
use crate::Failure;
use crate::env::Env;

/// Runs the Firecracker sandbox isolation scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project_id = project(env, &api, "sandbox-fc").await?;
        env.section("Firecracker unavailable => 422");
        // Enable sandbox flag is not set in default e2e env; creation should fail with 403 disabled or 422 no kvm depending on env.
        let created = api
            .post(
                &format!("projects/{project_id}/sandboxes"),
                json!({"image":"unused","provider":"firecracker"}),
            )
            .await?;
        env.is("firecracker refused", matches!(created.code(), 403 | 422 | 503), || {
            format!("expected 403/422 got {} {}", created.code(), created.problem())
        });
        Ok(())
    })
}
