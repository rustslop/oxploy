//! Rollback (P05.S07): deploy v1, deploy v2, roll back, and v1 serves
//! again with no build in the restore's log; a cleanup run keeps the
//! retained snapshot images.

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{accepted, add_domain, git_app, project};
use crate::Failure;
use crate::api::{ApiClient, ApplicationAction, DeploymentKind};
use crate::docker::image_tags;
use crate::env::Env;

/// What the second version of the sample page says.
const SECOND_PAGE: &str = "<h1>oxploy-e2e second</h1>\n";

/// Deploy and wait for the deployment to end, however it ends.
async fn deploy_wait(env: &Env, api: &ApiClient, app_id: &str) -> Result<String, Failure> {
    let response = api.application(app_id, ApplicationAction::Deploy).await?;
    accepted("deploy", &response)?;
    env.wait_deploy(DeploymentKind::Application, app_id, 200).await
}

/// The scenario: v1, v2, rollback to v1, cleanup keeps the images.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "rollback").await?;
        let url = env.git_url_of(crate::git::DOCKERFILE_REPO);
        let app = git_app(env, &api, &project, "rollbackapp", "dockerfile", &url).await?;
        add_domain(&api, &app, &app.host()).await?;
        let enable = api
            .patch(
                &format!("applications/{}", app.id),
                serde_json::json!({ "rollback_active": true }),
            )
            .await?;
        accepted("enable rollback snapshots", &enable)?;

        env.section("Deploy v1 and v2");
        let status = deploy_wait(env, &api, &app.id).await?;
        env.eq("v1 deploys", status.as_str(), "done");
        let _ = env.wait_route(&app.host(), 200, 30).await;
        let answer = env.fetch(&app.host()).await;
        env.eq("v1 serves the first page", answer.body.as_str(), crate::git::FIRST_PAGE);
        let repo = env
            .need("the dockerfile sample repository", env.git_repo(crate::git::DOCKERFILE_REPO))?;
        repo.commit(&[(crate::git::PAGE, SECOND_PAGE)], "Second page").map_err(Failure::from)?;
        let status = deploy_wait(env, &api, &app.id).await?;
        env.eq("v2 deploys", status.as_str(), "done");
        let _ = env.wait_route(&app.host(), 200, 30).await;
        let answer = env.fetch(&app.host()).await;
        env.eq("v2 serves the second page", answer.body.as_str(), SECOND_PAGE);

        env.section("Roll back to v1");
        let listed = api.get(&format!("rollbacks?application_id={}", app.id)).await?;
        accepted("list rollbacks", &listed)?;
        let listed: Value = listed.decode()?;
        let items = listed.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
        env.is("two rollback snapshots were recorded", items.len() >= 2, || {
            format!("{} snapshots listed", items.len())
        });
        let first =
            items.iter().find(|item| item.get("version").and_then(Value::as_i64) == Some(1));
        let Some(first) = first else {
            return Err(Failure::new(format!("no v1 rollback snapshot in {listed}")));
        };
        let rollback_id = first.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
        let image = first.get("image").and_then(Value::as_str).unwrap_or_default().to_owned();
        let log_before = env.deployment_log(&app.id).len();
        let restored =
            api.post(&format!("rollbacks/{rollback_id}/restore"), serde_json::json!({})).await?;
        env.eq("the restore is accepted", &restored.code(), &202);
        let status = env.wait_deploy(DeploymentKind::Application, &app.id, 200).await?;
        env.eq("the rollback deployment ends done", status.as_str(), "done");
        let log_after = env.deployment_log(&app.id);
        let restore_log = log_after.get(log_before..).unwrap_or("");
        env.is(
            "the restore built nothing",
            !restore_log.contains("COPY index.html") && !restore_log.contains("docker build"),
            || {
                format!(
                    "restore log tail: {}",
                    restore_log
                        .chars()
                        .skip(restore_log.chars().count().saturating_sub(600))
                        .collect::<String>()
                )
            },
        );
        let _ = env.wait_route(&app.host(), 200, 30).await;
        let answer = env.fetch(&app.host()).await;
        env.eq("v1 serves again after the rollback", answer.body.as_str(), crate::git::FIRST_PAGE);

        env.section("A cleanup run keeps the retained images");
        let cleaned = api.post("servers/local/cleanup", serde_json::json!({})).await?;
        env.is("the cleanup is accepted", (200..300).contains(&cleaned.code()), || {
            cleaned.problem()
        });
        let recorded = env
            .wait_for(60, std::time::Duration::from_secs(3), || async {
                let Ok(response) = api.get("servers/local/cleanup-executions").await else {
                    return false;
                };
                let Ok(body) = response.decode::<Value>() else { return false };
                body.get("executions")
                    .and_then(Value::as_array)
                    .is_some_and(|rows| !rows.is_empty())
            })
            .await;
        env.is("a cleanup execution is recorded", recorded, || {
            "no cleanup execution appeared".to_owned()
        });
        let tags = match env.inner() {
            Some(docker) => image_tags(docker).await.unwrap_or_default(),
            None => Vec::new(),
        };
        env.is(
            "the v1 snapshot image survived the cleanup",
            tags.iter().any(|tag| tag == &image),
            || format!("snapshot image {image} not in {}", tags.join(", ")),
        );
        Ok(())
    })
}
