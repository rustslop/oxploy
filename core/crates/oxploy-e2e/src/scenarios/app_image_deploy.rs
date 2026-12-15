//! An application from a published image: it deploys on a clean install,
//! gets a domain, and answers through the proxy.

use futures_util::future::BoxFuture;

use super::steps::{NOT_ROUTED, WHOAMI, WHOAMI_ANSWERS, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: deploy, get a domain, answer through the proxy.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "image").await?;
        let app = image_app(env, &api, &project, "imageapp", WHOAMI).await?;

        env.section("Application from a Docker image");
        let status = deploy(env, &api, &app).await?;
        env.eq("image app deploys on a clean install", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        if env.is_standalone() {
            let running = env
                .container_details(&app.service())
                .await
                .ok()
                .flatten()
                .is_some_and(|c| c.running);
            env.is("a container runs the application", running, || {
                String::from("no running container for the application")
            });
        } else {
            let replicas = env.service_replicas(&app.service()).await?;
            env.eq("service reaches 1 replica", replicas.as_str(), "1/1");
        }

        env.section("Its domain");
        // Until the domain exists the proxy has no route for this host.
        let status = env.route(&app.host()).await;
        env.eq("a host without a domain is not routed", &status, &NOT_ROUTED);
        add_domain(&api, &app, &app.host()).await?;
        let status = env.wait_route(&app.host(), 200, 15).await;
        env.eq("the domain makes the proxy route to the application", &status, &200);
        let answer = env.fetch(&app.host()).await;
        env.is(
            "the application's own answer comes through the proxy",
            answer.body.contains(WHOAMI_ANSWERS),
            || {
                let first = answer.body.lines().next().unwrap_or_default();
                format!("the body does not contain '{WHOAMI_ANSWERS}'; its first line is '{first}'")
            },
        );
        Ok(())
    })
}
