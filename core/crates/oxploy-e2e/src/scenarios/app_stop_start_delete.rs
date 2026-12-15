//! The lifecycle of an application: stop, start, delete. And once it is
//! deleted, nothing of it is left on the Docker daemon.

use futures_util::future::BoxFuture;

use super::steps::{WHOAMI, add_domain, deploy_and_serve, image_app, project};
use crate::Failure;
use crate::api::ApplicationAction;
use crate::env::Env;

/// The scenario: stop, start, delete, and look for what is left.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "lifecycle").await?;
        let app = image_app(env, &api, &project, "lifecycle", WHOAMI).await?;
        add_domain(&api, &app, &app.host()).await?;

        env.section("Stop and start");
        let status = deploy_and_serve(env, &api, &app).await?;
        env.eq("a deployed application answers", &status, &200);

        let response = api.application(&app.id, ApplicationAction::Stop).await?;
        env.eq("stop is accepted", &response.code(), &200);
        if env.is_standalone() {
            let stopped = env
                .wait_for(15, std::time::Duration::from_secs(2), || async {
                    env.container_details(&app.service()).await.ok().flatten().is_none()
                })
                .await;
            env.is("stop stops the container", stopped, || {
                String::from("a container for the application is still running")
            });
        } else {
            // A task takes a while to shut down, and shows as 1/0 until it has.
            let _ = env.wait_service(&app.service(), "0/0", 15).await?;
            let replicas = env.service_replicas(&app.service()).await?;
            env.eq("stop scales the service to zero", replicas.as_str(), "0/0");
        }
        let status = env.route(&app.host()).await;
        env.is("a stopped application no longer answers", status != 200, || {
            format!("the proxy still answered {status}")
        });

        let response = api.application(&app.id, ApplicationAction::Start).await?;
        env.eq("start is accepted", &response.code(), &200);
        let status = env.wait_route(&app.host(), 200, 20).await;
        env.eq("a started application answers again", &status, &200);

        env.section("Delete");
        let response = api.delete_application(&app.id).await?;
        env.eq("delete is accepted", &response.code(), &200);
        // Swarm removes a service's containers a moment after the service itself.
        let left = env.wait_until_gone(&app.name, 15).await?;
        env.is(
            "delete leaves no service, container, volume or network of the application",
            left.is_empty(),
            || left.join(", "),
        );
        let status = env.route(&app.host()).await;
        env.is("a deleted application is no longer routed", status != 200, || {
            format!("the proxy still answered {status}")
        });
        let response = api.get(&format!("applications/{}", app.id)).await?;
        env.eq("a deleted application is gone from the API", &response.code(), &404);
        Ok(())
    })
}
