//! The remaining compose options (P06.S01): raw mode deploys the file as
//! written, a fresh-volumes deploy wipes data only when confirmed, and a
//!
//! separate build command runs before the stack starts.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    WHOAMI, accepted, compose_converted, compose_json, compose_log_text, deploy_compose,
    deployed_compose_file, project,
};
use crate::Failure;
use crate::env::Env;

/// A service that stays running and can be asked questions with `exec`.
const SLEEPER: &str = "busybox:1.37";

/// The scenario: raw mode, fresh volumes, build command.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "compose-options").await?;

        env.section("Raw mode");
        let raw_content = format!("services:\n  web:\n    image: {WHOAMI}\n");
        let raw = compose_json(
            env,
            &api,
            json!({
                "name": "optsraw", "project_id": project, "compose_source_type": "raw",
                "compose_content": raw_content, "raw_mode": true,
            }),
        )
        .await?;
        let status = deploy_compose(env, &api, &raw, 60).await?;
        env.eq("a raw-mode compose deploys", status.as_str(), "done");
        let deployed = deployed_compose_file(env, "optsraw");
        env.is(
            "the deployed file is byte-identical to the stored compose",
            deployed == raw_content,
            || format!("deployed file is {deployed:?}"),
        );
        let converted = compose_converted(&api, &raw).await?;
        env.is(
            "converted-compose hands the raw file back unchanged",
            converted == raw_content,
            || format!("converted-compose is {converted:?}"),
        );

        env.section("Fresh volumes");
        let vol_content = format!(
            "services:\n  web:\n    image: {SLEEPER}\n    command: [\"sleep\", \"100000\"]\n    volumes:\n      - data:/data\nvolumes:\n  data:\n"
        );
        let vol = compose_json(
            env,
            &api,
            json!({
                "name": "optsvol", "project_id": project, "compose_source_type": "raw",
                "compose_content": vol_content,
            }),
        )
        .await?;
        let status = deploy_compose(env, &api, &vol, 60).await?;
        env.eq("the volume stack deploys", status.as_str(), "done");
        env.exec_in("optsvol-web", &[], &["sh", "-c", "echo marked > /data/marker"]).await?;
        let refused =
            api.post(&format!("compose/{vol}/deploy"), json!({ "fresh_volumes": true })).await?;
        env.eq("fresh_volumes without the confirm is refused", &refused.code(), &422);
        env.is(
            "the refusal names the confirm field",
            refused.body.contains("confirm_fresh_volumes"),
            || refused.body.clone(),
        );
        let marker = env.exec_in("optsvol-web", &[], &["cat", "/data/marker"]).await?;
        env.is(
            "the data survives the refused deploy",
            marker.succeeded() && marker.stdout.trim() == "marked",
            || marker.output(),
        );
        let confirmed = api
            .post(
                &format!("compose/{vol}/deploy"),
                json!({ "fresh_volumes": true, "confirm_fresh_volumes": true }),
            )
            .await?;
        accepted("confirmed fresh-volumes deploy", &confirmed)?;
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &vol, 60).await?;
        env.eq("the confirmed fresh-volumes deploy ends", status.as_str(), "done");
        let gone = env.exec_in("optsvol-web", &[], &["test", "-e", "/data/marker"]).await;
        let wiped = gone.is_ok_and(|result| !result.succeeded());
        env.is("the confirmed deploy wiped the volume", wiped, || {
            "the marker file is still there".to_owned()
        });

        env.section("Build command");
        let bad = api
            .post(
                "compose",
                json!({
                    "name": "optsbad", "project_id": project, "compose_source_type": "raw",
                    "compose_content": vol_content, "build_command": "touch a; touch b",
                }),
            )
            .await?;
        env.eq("an unsanitized build command is refused at save time", &bad.code(), &422);
        env.is("the refusal names build_command", bad.body.contains("build_command"), || {
            bad.body.clone()
        });
        // The build command is a `docker ...` fragment run in the compose
        // directory before the start: `compose pull` pulls the image, and
        // the deploy log names it. A fragment that fails fails the deploy
        // before anything starts.
        let build_content = format!(
            "services:\n  web:\n    image: {SLEEPER}\n    command: [\"sleep\", \"100000\"]\n"
        );
        let built = compose_json(
            env,
            &api,
            json!({
                "name": "optsbuild", "project_id": project, "compose_source_type": "raw",
                "compose_content": build_content, "build_command": "compose pull",
            }),
        )
        .await?;
        let status = deploy_compose(env, &api, &built, 60).await?;
        env.eq("a stack with a build command deploys", status.as_str(), "done");
        let log = compose_log_text(&api, &built).await?;
        env.is(
            "the build command ran before the start",
            log.contains("Running custom compose build command: docker compose pull"),
            || format!("log starts: {log:.300}"),
        );
        let failing = compose_json(
            env,
            &api,
            json!({
                "name": "optsfail", "project_id": project, "compose_source_type": "raw",
                "compose_content": build_content, "build_command": "compose pull nosuchservice",
            }),
        )
        .await?;
        let status = deploy_compose(env, &api, &failing, 60).await?;
        env.eq("a failing build command fails the deploy", status.as_str(), "error");
        Ok(())
    })
}
