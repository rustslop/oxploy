//! Read what a deploy deploys (P06.S13): a Git-backed compose with a
//! `SERVICE_PASSWORD_*` variable gets its value on the first deploy, and
//!
//! `load-services` lists the repository's services, not the stored file's.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{compose_environment, compose_json, deploy_compose, env_value, project};
use crate::Failure;
use crate::env::Env;
use crate::git::DOCKERFILE_REPO;

/// The repository's compose: a sleeper whose password is generated.
const REPO_FILE: &str = "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n    environment:\n      - PW=$SERVICE_PASSWORD_DB\n";

/// The scenario: commit the file to the served repo, deploy from Git.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let repo = env.need("the git repository", env.git_repo(DOCKERFILE_REPO))?;
        repo.commit(&[("docker-compose.yml", REPO_FILE)], "a compose with a generated password")?;
        let project = project(env, &api, "compose-git-magic").await?;
        let stack = compose_json(
            env,
            &api,
            json!({
                "name": "gitmagic", "project_id": project, "compose_source_type": "git",
                "custom_git_url": env.git_url_of(DOCKERFILE_REPO), "custom_git_branch": "main",
                "compose_content": "services:\n  storedonly:\n    image: busybox:1.37\n",
            }),
        )
        .await?;
        let patched =
            api.patch(&format!("compose/{stack}"), json!({ "create_env_file": true })).await?;
        env.is("the env file is on", matches!(patched.code(), 200 | 202), || patched.problem());

        env.section("Load services reads the repository");
        let services: Value = api.get(&format!("compose/{stack}/load-services")).await?.decode()?;
        env.is(
            "load-services lists the repository's service",
            services.get("web").is_some() && services.get("storedonly").is_none(),
            || format!("services were {services}"),
        );

        env.section("First deploy");
        let status = deploy_compose(env, &api, &stack, 90).await?;
        env.eq("the Git-backed compose deploys", status.as_str(), "done");
        let environment = compose_environment(&api, &stack).await?;
        let password = env_value(&environment, "SERVICE_PASSWORD_DB").unwrap_or_default();
        env.is("the first deploy generated the password", password.len() == 16, || {
            format!("environment was {environment:?}")
        });
        let in_container = env.exec_in("gitmagic-web", &[], &["printenv", "PW"]).await;
        env.is(
            "the value reaches the container",
            in_container.is_ok_and(|r| r.succeeded() && r.stdout.trim() == password),
            || "printenv PW did not answer the stored password".to_owned(),
        );
        Ok(())
    })
}
