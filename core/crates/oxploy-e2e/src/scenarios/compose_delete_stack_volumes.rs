//! Deleting a Swarm stack that asks for its volumes (P06.S18): the
//! confirmed volume delete is refused and removes nothing; the same
//!
//! delete without the flag removes the stack and leaves the volumes.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{compose_json, deploy_compose, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: refuse the volume delete, then delete without it.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "delete-stack-volumes").await?;
        let stack = compose_json(env, &api, json!({
            "name": "stackvol", "project_id": project, "compose_source_type": "raw", "compose_type": "stack",
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n    volumes:\n      - data:/data\nvolumes:\n  data:\n",
        })).await?;
        let status = deploy_compose(env, &api, &stack, 90).await?;
        env.eq("the Swarm stack deploys", status.as_str(), "done");
        let shown = env.wait_service("stackvol_web", "1/1", 30).await?;
        env.eq("the stack service runs", shown.as_str(), "1/1");

        env.section("Delete asking for its volumes");
        let refused = api
            .send(
                reqwest::Method::DELETE,
                &format!("compose/{stack}?delete_volumes=true&confirm_delete_volumes=true"),
                None,
                std::time::Duration::from_secs(60),
            )
            .await?;
        env.eq("a Swarm stack delete with its volumes is refused", &refused.code(), &422);
        let shown = env.wait_service("stackvol_web", "1/1", 15).await?;
        env.eq("the stack still runs", shown.as_str(), "1/1");
        let still = api.get(&format!("compose/{stack}")).await?;
        env.eq("the row is still there", &still.code(), &200);

        env.section("Delete without the flag");
        let deleted = api
            .send(
                reqwest::Method::DELETE,
                &format!("compose/{stack}"),
                None,
                std::time::Duration::from_secs(60),
            )
            .await?;
        env.is("the plain delete is accepted", matches!(deleted.code(), 200 | 202 | 204), || {
            deleted.problem()
        });
        let left = env.wait_until_gone("stackvol_web", 30).await?;
        env.is("the stack service is gone", left.is_empty(), || format!("left: {left:?}"));
        let volumes = env.objects_named("stackvol_data").await?;
        env.is(
            "its volume is left behind",
            volumes.iter().any(|o| o.starts_with("volume ")),
            || format!("objects: {volumes:?}"),
        );
        Ok(())
    })
}
