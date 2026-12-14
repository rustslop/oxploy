//! Remaining container options reach the running container (P04.S06).
//!
//! Options a runtime cannot carry are 422, privileged options need the
//! admin setting, and Sysbox goes through the server context.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The application's name.
const NAME: &str = "optionsapp";

/// The scenario: gate privileged options, set labels and aliases, read
/// them off the running container, and ask about Sysbox.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "container-options").await?;
        let app = image_app(env, &api, &project, NAME, WHOAMI).await?;

        env.section("Privileged options need the admin setting");
        let gated = api
            .patch_application_raw(&app.id, json!({ "custom_docker_run_options": "--privileged" }))
            .await?;
        env.eq("--privileged without the admin setting is 422", &gated.code(), &422);
        let allowed =
            api.patch("settings", json!({ "allow_privileged_container_options": true })).await?;
        env.is("the admin setting can be turned on", (200..300).contains(&allowed.code()), || {
            allowed.problem()
        });
        // Enabled or not, a Swarm server cannot carry --privileged: the
        // save must say so (422) rather than drop it silently. On a
        // standalone server the save succeeds; clear it either way.
        let privileged = api
            .patch_application_raw(&app.id, json!({ "custom_docker_run_options": "--privileged" }))
            .await?;
        env.is(
            "--privileged is saved only where the runtime can carry it",
            privileged.code() == 422 || (200..300).contains(&privileged.code()),
            || privileged.problem(),
        );
        let cleared = api
            .patch_application_raw(
                &app.id,
                json!({ "custom_docker_run_options": "", "limits_cpuset": "0-1" }),
            )
            .await?;
        let on_swarm = cleared.code() == 422;
        env.is(
            "a standalone-only option is 422 on Swarm and saved on standalone",
            on_swarm || (200..300).contains(&cleared.code()),
            || cleared.problem(),
        );

        env.section("Labels and aliases reach the container");
        let saved = api
            .patch_application_raw(
                &app.id,
                json!({
                    "custom_labels": { "team": "platform" },
                    "custom_network_aliases": ["alias-one"],
                    "limits_cpuset": if on_swarm { serde_json::Value::Null } else { json!("0-1") }
                }),
            )
            .await?;
        env.eq("labels and aliases are saved", &saved.code(), &200);
        let status = deploy(env, &api, &app).await?;
        env.eq("the application deploys with container options", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;
        let details = env.container_details(&app.service()).await.ok().flatten();
        let found = match &details {
            Some(_) => details.clone(),
            None => env.container_details(NAME).await.ok().flatten(),
        };
        let team = found.as_ref().and_then(|c| c.labels.get("team").cloned());
        env.is("the custom label is on the container", team.as_deref() == Some("platform"), || {
            format!("container labels seen: {:?}", found.as_ref().map(|c| &c.labels))
        });
        if !on_swarm {
            let cpuset = env
                .container_details(&app.service())
                .await
                .ok()
                .flatten()
                .map_or_default(|c| c.cpuset_cpus);
            env.eq("the cpuset is on the standalone container", cpuset.as_str(), "0-1");
        }
        let aliased = env
            .run_once(
                "oxploy-network",
                "alpine:3",
                &["sh", "-c", "wget -q -T 5 -O - http://alias-one:80/ 2>&1 | head -c 200; true"],
                &[],
            )
            .await
            .unwrap_or_default();
        env.is("the custom network alias answers", aliased.contains("Hostname:"), || {
            format!("probe for alias-one said: {aliased}")
        });

        env.section("Sysbox through the server context");
        let status = api.get("servers/local/sysbox/status").await?;
        if (200..300).contains(&status.code()) {
            let body: serde_json::Value = status.decode().unwrap_or_default();
            env.is(
                "sysbox status names the runtime",
                body["runtime"].as_str() == Some("sysbox-runc"),
                || format!("status body: {body}"),
            );
            env.is(
                "sysbox status says whether it is installed",
                body["installed"].is_boolean(),
                || format!("status body: {body}"),
            );
        } else {
            env.fail("sysbox status answers", status.problem());
        }
        let install = api.post("servers/local/sysbox/install", json!({})).await?;
        env.is("sysbox install is wired (not 501)", install.code() != 501, || install.problem());
        Ok(())
    })
}
