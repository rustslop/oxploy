//! `converted-compose` of a deployed compose does not suffix twice
//! (P06.S26): before a deploy it answers the file a deploy would deploy
//!
//! with the stored suffix applied once; after a deploy it answers the
//! deployed file byte for byte, each name suffixed once.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    accepted, compose_converted, compose_json, deploy_compose, deployed_compose_file, project,
};
use crate::Failure;
use crate::env::Env;

/// The scenario: before and after a randomized deploy with a stored suffix.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "converted-stored-suffix").await?;
        let stack = compose_json(env, &api, json!({
            "name": "convsuffix", "project_id": project, "compose_source_type": "raw",
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n",
        })).await?;
        let patched = api
            .patch(&format!("compose/{stack}"), json!({ "randomize": true, "suffix": "fixed42" }))
            .await?;
        accepted("randomize with a stored suffix", &patched)?;
        let before = compose_converted(&api, &stack).await?;
        env.is(
            "before a deploy the suffix is applied once",
            before.contains("web-fixed42"),
            || format!("before starts: {before:.200}"),
        );
        env.is(
            "and not twice",
            !before.contains("fixed42-fixed42") && !before.contains("web-fixed42-fixed42"),
            || "the suffix is doubled before the deploy".to_owned(),
        );
        let status = deploy_compose(env, &api, &stack, 90).await?;
        env.eq("the randomized stack deploys", status.as_str(), "done");
        let on_disk = deployed_compose_file(env, "convsuffix");
        let after = compose_converted(&api, &stack).await?;
        env.is(
            "after the deploy it answers the deployed file byte for byte",
            after == on_disk,
            || format!("after starts: {after:.200}"),
        );
        env.is(
            "each name carries the suffix once",
            after.contains("web-fixed42:") && !after.contains("fixed42-fixed42"),
            || format!("after starts: {after:.300}"),
        );
        Ok(())
    })
}
