//! Confirm before a compose delete removes volumes (P06.S09):
//! `delete_volumes=true` without `confirm_delete_volumes=true` answers 422
//!
//! and removes nothing; with it, the volumes are gone.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{compose_json, deploy_compose, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: refuse, then confirm.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "compose-delete-confirm").await?;
        let stack = compose_json(env, &api, json!({
            "name": "delvol", "project_id": project, "compose_source_type": "raw",
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n    volumes:\n      - data:/data\nvolumes:\n  data:\n",
        })).await?;
        let status = deploy_compose(env, &api, &stack, 60).await?;
        env.eq("the stack deploys", status.as_str(), "done");
        env.exec_in("delvol-web", &[], &["sh", "-c", "echo kept > /data/marker"]).await?;

        env.section("Without the confirm");
        let refused = api
            .send(
                reqwest::Method::DELETE,
                &format!("compose/{stack}?delete_volumes=true"),
                None,
                std::time::Duration::from_secs(30),
            )
            .await?;
        env.eq("delete_volumes without the confirm is refused", &refused.code(), &422);
        env.is(
            "the refusal names the confirm field",
            refused.body.contains("confirm_delete_volumes"),
            || refused.body.clone(),
        );
        let marker = env.exec_in("delvol-web", &[], &["cat", "/data/marker"]).await;
        env.is(
            "the stack still runs with its volumes",
            marker.is_ok_and(|r| r.succeeded() && r.stdout.trim() == "kept"),
            || "the marker is gone".to_owned(),
        );
        let still = api.get(&format!("compose/{stack}")).await?;
        env.eq("the row is still there", &still.code(), &200);

        env.section("With the confirm");
        let deleted = api
            .send(
                reqwest::Method::DELETE,
                &format!("compose/{stack}?delete_volumes=true&confirm_delete_volumes=true"),
                None,
                std::time::Duration::from_secs(60),
            )
            .await?;
        env.is(
            "the confirmed delete is accepted",
            matches!(deleted.code(), 200 | 202 | 204),
            || deleted.problem(),
        );
        let gone = api.get(&format!("compose/{stack}")).await?;
        env.eq("the row is gone", &gone.code(), &404);
        let objects = env.objects_named("delvol").await?;
        env.is("no container, volume or network of the stack is left", objects.is_empty(), || {
            format!("left: {objects:?}")
        });
        Ok(())
    })
}
