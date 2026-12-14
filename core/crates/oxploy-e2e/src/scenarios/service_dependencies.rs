//! Service dependencies (P05.S12): a cycle answers 422, redeploying the
//! service redeploys its dependent after it is healthy, and a failed
//! deploy of the service redeploys nothing.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, accepted, deploy, image_app, project};
use crate::Failure;
use crate::api::{ApiClient, ApplicationAction, DeploymentKind};
use crate::env::Env;

/// How many deployments an application has, newest last.
async fn deployment_count(api: &ApiClient, app_id: &str) -> usize {
    api.deployments(DeploymentKind::Application, app_id).await.map_or(0, |rows| rows.len())
}

/// The scenario: cycle refused, chain runs, failure stops the chain.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "dependencies").await?;
        let base = image_app(env, &api, &project, "baseapp", WHOAMI).await?;
        let dependent = image_app(env, &api, &project, "dependentapp", WHOAMI).await?;

        env.section("Add the edge, and refuse the cycle");
        let edge = api
            .post(
                &format!("projects/{project}/dependencies"),
                json!({
                    "service_type": "application",
                    "service_id": dependent.id,
                    "depends_on_type": "application",
                    "depends_on_id": base.id,
                }),
            )
            .await?;
        env.is("the edge is created", (200..300).contains(&edge.code()), || edge.problem());
        let cycle = api
            .post(
                &format!("projects/{project}/dependencies"),
                json!({
                    "service_type": "application",
                    "service_id": base.id,
                    "depends_on_type": "application",
                    "depends_on_id": dependent.id,
                }),
            )
            .await?;
        env.eq("the cycle answers 422", &cycle.code(), &422);
        let duplicate = api
            .post(
                &format!("projects/{project}/dependencies"),
                json!({
                    "service_type": "application",
                    "service_id": dependent.id,
                    "depends_on_type": "application",
                    "depends_on_id": base.id,
                }),
            )
            .await?;
        env.eq("the same edge again answers 409", &duplicate.code(), &409);

        env.section("Deploy both, then redeploy the base");
        let status = deploy(env, &api, &base).await?;
        env.eq("the base deploys", status.as_str(), "done");
        let status = deploy(env, &api, &dependent).await?;
        env.eq("the dependent deploys", status.as_str(), "done");
        let before = deployment_count(&api, &dependent.id).await;
        let status = deploy(env, &api, &base).await?;
        env.eq("the base redeploys", status.as_str(), "done");
        let chained = env
            .wait_for(60, std::time::Duration::from_secs(3), || async {
                deployment_count(&api, &dependent.id).await > before
            })
            .await;
        env.is("redeploying the base redeploys the dependent", chained, || {
            "no new dependent deployment appeared".to_owned()
        });
        let chained_done = env.wait_deploy(DeploymentKind::Application, &dependent.id, 200).await?;
        env.eq("the chained dependent deployment ends done", chained_done.as_str(), "done");

        env.section("A failed base deploy redeploys nothing");
        let broken = api
            .patch(
                &format!("applications/{}", base.id),
                json!({ "docker_image": "oxploy-e2e.invalid/no-such-image:missing" }),
            )
            .await?;
        accepted("point the base at a missing image", &broken)?;
        let before = deployment_count(&api, &dependent.id).await;
        let response = api.application(&base.id, ApplicationAction::Redeploy).await?;
        accepted("redeploy the broken base", &response)?;
        let _ = env.wait_deploy(DeploymentKind::Application, &base.id, 200).await;
        // Give a wrongly queued chain its chance to appear, then count again.
        let _ = env
            .wait_for(10, std::time::Duration::from_secs(3), || async {
                deployment_count(&api, &dependent.id).await > before
            })
            .await;
        let after = deployment_count(&api, &dependent.id).await;
        env.eq("no dependent deployment was queued", &after, &before);
        Ok(())
    })
}
