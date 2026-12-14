//! Compose workflow options (P06.S06): several files merged as
//! `docker compose -f a -f b` reads them, a deploy that changes nothing
//!
//! starts nothing and one that changes one service restarts only it, and a
//! one-off run from a stack service. The commit-back edit is proven against
//! a local bare repository by `compose_commit_tests` in `oxploy-api`.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    accepted, compose_json, compose_log_text, deploy_compose, deployed_compose_file, project,
};
use crate::Failure;
use crate::env::Env;

/// The base file: two sleepers, web's command replaced by the override.
const BASE: &str = "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n  api:\n    image: busybox:1.37\n    command: [\"sh\", \"-c\", \"echo api-v1; sleep 100000\"]\n";

/// The second file, merged after the base as `docker compose -f a -f b`.
const OVERRIDE: &str =
    "services:\n  web:\n    command: [\"sh\", \"-c\", \"echo merged-web; sleep 100000\"]\n";

/// The scenario: merge, change detection, one-off run.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "compose-workflow").await?;
        let stack = compose_json(
            env,
            &api,
            json!({
                "name": "wflow", "project_id": project, "compose_source_type": "raw",
                "compose_content": BASE, "compose_files": ["override.yml"], "only_if_changed": true,
            }),
        )
        .await?;
        let mount = api
            .post(
                "mounts",
                json!({
                    "mount_type": "file", "service_type": "compose", "compose_id": stack,
                    "mount_path": "override.yml", "file_path": "override.yml", "content": OVERRIDE,
                }),
            )
            .await?;
        accepted("the override file mount", &mount)?;

        env.section("Several files, merged");
        let status = deploy_compose(env, &api, &stack, 60).await?;
        env.eq("the merged stack deploys", status.as_str(), "done");
        let deployed = deployed_compose_file(env, "wflow");
        env.is("the deployed file is the merge", deployed.contains("merged-web"), || {
            format!("deployed file starts: {deployed:.200}")
        });
        let web = env.container("wflow-web").await?;
        let api_v1 = env.container("wflow-api").await?;
        env.is("both services run", web.is_some() && api_v1.is_some(), || {
            format!("web={web:?} api={api_v1:?}")
        });

        env.section("Deploy only if changed");
        let status = deploy_compose(env, &api, &stack, 60).await?;
        env.eq("the no-change deploy ends", status.as_str(), "done");
        let log = compose_log_text(&api, &stack).await?;
        env.is(
            "a no-change deploy starts nothing",
            log.contains("Nothing changed since the last deploy"),
            || format!("log starts: {log:.200}"),
        );
        let web_after = env.container("wflow-web").await?;
        env.is("nothing was restarted", web_after == web, || "web container changed".to_owned());
        let changed = BASE.replace("api-v1", "api-v2");
        let patched =
            api.patch(&format!("compose/{stack}"), json!({ "compose_content": changed })).await?;
        accepted("change one service", &patched)?;
        let status = deploy_compose(env, &api, &stack, 60).await?;
        env.eq("the changed deploy ends", status.as_str(), "done");
        let web_now = env.container("wflow-web").await?;
        let api_now = env.container("wflow-api").await?;
        env.is(
            "only the changed service was restarted",
            web_now == web && api_now.is_some() && api_now != api_v1,
            || format!("web {web:?}->{web_now:?}, api {api_v1:?}->{api_now:?}"),
        );

        env.section("A one-off run");
        let ran = api
            .post(
                &format!("compose/{stack}/services/web/run"),
                json!({ "command": ["sh", "-c", "echo oneoff-ran"] }),
            )
            .await?;
        env.is("the one-off run is accepted", matches!(ran.code(), 200 | 202), || ran.problem());
        env.is("the one-off run printed its output", ran.body.contains("oneoff-ran"), || {
            ran.body.clone()
        });
        let failed = api
            .post(
                &format!("compose/{stack}/services/web/run"),
                json!({ "command": ["sh", "-c", "echo going-down; exit 7"] }),
            )
            .await?;
        env.is("a failing one-off run is a failure", !matches!(failed.code(), 200..300), || {
            failed.problem()
        });
        env.is("the failure repeats what it printed", failed.body.contains("going-down"), || {
            failed.body.clone()
        });
        Ok(())
    })
}
