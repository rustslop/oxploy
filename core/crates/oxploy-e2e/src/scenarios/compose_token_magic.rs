//! A deploy by token gives a compose its magic variables (P06.S20): a
//! compose first deployed through `POST /compose-deploy/{token}` gets its
//!
//! `SERVICE_*` value, and later deploys keep it.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{
    accepted, compose_environment, compose_json, deploy_compose, env_value, project,
};
use crate::Failure;
use crate::env::Env;

/// The scenario: token deploy, then token and manual again.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "token-magic").await?;
        let stack = compose_json(env, &api, json!({
            "name": "tokenmagic", "project_id": project, "compose_source_type": "raw",
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n    environment:\n      - PW=$SERVICE_PASSWORD_DB\n",
        })).await?;
        let patched =
            api.patch(&format!("compose/{stack}"), json!({ "create_env_file": true })).await?;
        env.is("the env file is on", matches!(patched.code(), 200 | 202), || patched.problem());
        let token_response = api.post(&format!("compose/{stack}/refresh-token"), json!({})).await?;
        accepted("refresh token", &token_response)?;
        let token_json: Value = token_response.decode()?;
        let token = env.need(
            "refresh token",
            token_json.get("refreshToken").and_then(Value::as_str).map(str::to_owned),
        )?;
        let anonymous = env.anonymous()?;

        env.section("First deploy, by token");
        let deployed = anonymous.post(&format!("compose-deploy/{token}"), json!({})).await?;
        env.is("the token deploy is accepted", matches!(deployed.code(), 200 | 202), || {
            deployed.problem()
        });
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &stack, 90).await?;
        env.eq("the token deploy ends", status.as_str(), "done");
        let environment = compose_environment(&api, &stack).await?;
        let password = env_value(&environment, "SERVICE_PASSWORD_DB").unwrap_or_default();
        env.is("the token deploy generated the password", password.len() == 16, || {
            format!("environment was {environment:?}")
        });
        let in_container = env.exec_in("tokenmagic-web", &[], &["printenv", "PW"]).await;
        env.is(
            "the value reaches the container",
            in_container.is_ok_and(|r| r.succeeded() && r.stdout.trim() == password),
            || "printenv PW did not answer the stored password".to_owned(),
        );

        env.section("Again, by token and by hand");
        let deployed = anonymous.post(&format!("compose-deploy/{token}"), json!({})).await?;
        env.is("the second token deploy is accepted", matches!(deployed.code(), 200 | 202), || {
            deployed.problem()
        });
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &stack, 60).await?;
        env.eq("the second token deploy ends", status.as_str(), "done");
        let status = deploy_compose(env, &api, &stack, 60).await?;
        env.eq("the manual deploy ends", status.as_str(), "done");
        let after = compose_environment(&api, &stack).await?;
        env.is(
            "both keep the same password",
            env_value(&after, "SERVICE_PASSWORD_DB").as_deref() == Some(password.as_str()),
            || "the password changed across later deploys".to_owned(),
        );
        Ok(())
    })
}
