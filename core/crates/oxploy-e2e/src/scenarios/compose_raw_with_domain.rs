//! Raw compose text kept by Oxploy: it deploys, and a domain routes to one
//! of its services.
//!
//! A stack's domain goes into its compose file as labels when it deploys, so
//! the domain is created first.

use futures_util::future::BoxFuture;

use super::steps::{WHOAMI, WHOAMI_ANSWERS, accepted, project, stack_domain};
use crate::Failure;
use crate::api::{CreateCompose, DeploymentKind, UpdateCompose};
use crate::env::Env;

/// The service of the stack the domain routes to.
const SERVICE: &str = "web";

/// The scenario: deploy the stack, route to it, get its answer.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "compose").await?;
        let stack = env.need_id(
            "compose id",
            api.create_compose(&CreateCompose {
                name: "stack".to_owned(),
                project_id: project,
                compose_source_type: Some("raw".to_owned()),
                ..CreateCompose::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        // The stack: one service, the same small image the application scenarios use.
        let compose = format!("services:\n  {SERVICE}:\n    image: {WHOAMI}\n");
        let text = api.update_compose(&stack, &UpdateCompose { compose_content: compose }).await?;
        accepted("compose text", &text)?;
        let host = "stack.e2e.test";
        stack_domain(&api, &stack, SERVICE, host).await?;

        env.section("Compose");
        let response = api.deploy_compose(&stack).await?;
        accepted("compose deploy", &response)?;
        let status = env.wait_deploy(DeploymentKind::Compose, &stack, 30).await?;
        env.eq("raw compose deploys", status.as_str(), "done");

        env.section("Its domain");
        let status = env.wait_route(host, 200, 15).await;
        env.eq("compose domain routes through labels", &status, &200);
        let answer = env.fetch(host).await;
        env.is("the stack's own service answers", answer.body.contains(WHOAMI_ANSWERS), || {
            let first = answer.body.lines().next().unwrap_or_default();
            format!("the body does not contain '{WHOAMI_ANSWERS}'; its first line is '{first}'")
        });
        Ok(())
    })
}
