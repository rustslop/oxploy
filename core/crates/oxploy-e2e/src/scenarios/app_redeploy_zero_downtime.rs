//! Zero downtime: while an application is redeployed, every request to it
//! still gets its answer.

use futures_util::future::BoxFuture;

use super::steps::{
    WHOAMI, accepted, add_domain, deploy_and_serve, image_app, project, requests_during,
};
use crate::Failure;
use crate::api::{ApplicationAction, DeploymentKind};
use crate::env::Env;

/// Fewer requests than this during a redeploy proves nothing: the loop
/// would have asked only a handful of times.
const MIN_REQUESTS: usize = 10;

/// The scenario: redeploy under a request loop, count what it got.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "rolling").await?;
        let app = image_app(env, &api, &project, "rolling", WHOAMI).await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("Zero downtime");
        let status = deploy_and_serve(env, &api, &app).await?;
        env.eq("the application answers before the redeploy", &status, &200);

        // From the redeploy's first moment until the new version is up, requests go through the proxy without a pause.
        let shared: &Env = env;
        let (id, service, host) = (app.id.clone(), app.service(), app.host());
        let (redeploy, tally) = requests_during(shared, &host, async {
            let response = api.application(&id, ApplicationAction::Redeploy).await?;
            accepted("redeploy", &response)?;
            let status = shared.wait_deploy(DeploymentKind::Application, &id, 30).await?;
            let _ = shared.wait_service(&service, "1/1", 15).await?;
            Ok::<_, Failure>(status)
        })
        .await;

        // The count goes into the line: "no failures" means little without it.
        let (total, failed) = (tally.requests, tally.failures.len());
        if total < MIN_REQUESTS {
            env.fail(
                "no request failed during a redeploy",
                format!("only {total} requests were made, too few to prove anything (at least {MIN_REQUESTS} needed)"),
            );
        } else if failed == 0 {
            env.pass(&format!(
                "no request failed during a redeploy: {total} of {total} requests answered 200"
            ));
        } else {
            env.fail(
                "no request failed during a redeploy",
                format!(
                    "{failed} of {total} requests did not answer 200, with statuses {:?}",
                    tally.failures
                ),
            );
        }
        env.eq("the redeploy ends in done", redeploy?.as_str(), "done");
        let status = env.fetch(&host).await.status;
        env.eq("the application answers after the redeploy", &status, &200);
        Ok(())
    })
}
