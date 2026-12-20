//! Instance variables interpolated at deploy (P15.S06, ENV-011, ENV-012's
//! sibling surface).
//!
//! [[NAME]] in an application's environment and in a compose's .env file
//! is replaced by the instance variable before anything is read; an
//! unknown name fails the deploy before anything is written, and a secret
//! instance variable never appears in the deploy log.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, accepted, add_domain, deploy, git_app, image_app, project};
use crate::Failure;
use crate::api::{ApiClient, CreateCompose, DeploymentKind, UpdateCompose};
use crate::env::Env;

async fn add_app_var(api: &ApiClient, app_id: &str, key: &str, value: &str) -> Result<(), Failure> {
    let response = api
        .post(&format!("applications/{app_id}/env-vars"), json!({"key": key, "value": value}))
        .await?;
    accepted(&format!("variable {key}"), &response)
}

/// The scenario: instance interpolation, an unknown name, prefill, and a compose stack.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "globalvars").await?;

        env.section("Instance variables");
        for (name, value, secret) in [
            ("GREETING", "hello-instance", false),
            ("INSTANCE_SECRET", "instance-secret-value-9", true),
        ] {
            let response = api
                .post(
                    "settings/instance-variables",
                    json!({"name": name, "value": value, "secret": secret}),
                )
                .await?;
            accepted(&format!("instance variable {name}"), &response)?;
            if secret {
                env.is(
                    "a secret instance variable is never answered",
                    !response.body.contains(value),
                    || format!("the answer leaked it: {}", response.body.trim()),
                );
            }
        }

        let app = image_app(env, &api, &project, "globalapp", WHOAMI).await?;
        add_app_var(&api, &app.id, "GREETING_FROM_INSTANCE", "[[GREETING]]").await?;
        add_app_var(&api, &app.id, "SECRET_FROM_INSTANCE", "[[INSTANCE_SECRET]]").await?;
        add_domain(&api, &app, &app.host()).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("the application with instance references deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        let service = env.service(&app.service()).await?;
        let env_lines: Vec<String> = service.map_or_else(Vec::new, |details| details.env);
        let has = |needle: &str| env_lines.iter().any(|line| line == needle);
        env.is(
            "the interpolated value reached the container",
            has("GREETING_FROM_INSTANCE=hello-instance"),
            || format!("the service environment is: {env_lines:?}"),
        );
        env.is(
            "the secret instance value reached the container",
            has("SECRET_FROM_INSTANCE=instance-secret-value-9"),
            || format!("the service environment is: {env_lines:?}"),
        );
        let log = env.deployment_log(&app.id);
        env.is(
            "the secret instance value is not in the deploy log",
            !log.contains("instance-secret-value-9"),
            || "the deployment log holds the secret instance value".to_owned(),
        );

        env.section("An unknown instance name");
        let broken = image_app(env, &api, &project, "globalbroken", WHOAMI).await?;
        add_app_var(&api, &broken.id, "BROKEN", "[[NO_SUCH_INSTANCE_VAR]]").await?;
        let status = deploy(env, &api, &broken).await?;
        env.eq("an unknown [[NAME]] fails the deploy", status.as_str(), "error");
        let created = env.service(&broken.service()).await?;
        env.is("nothing was deployed for the unknown name", created.is_none(), || {
            format!("a service exists: {:?}", created.map(|d| d.replicas()))
        });

        env.section("Prefill from .env.example");
        let prefill_url = env.git_url_of(crate::git::ENVFLAGS_REPO);
        let prefill_app =
            git_app(env, &api, &project, "prefillapp", "dockerfile", &prefill_url).await?;
        let prefill = api
            .post(&format!("applications/{}/env-vars/prefill", prefill_app.id), json!({}))
            .await?;
        accepted("the prefill", &prefill)?;
        env.is(
            "prefill names the example variable with its value",
            prefill.body.contains("PREFILL_ME") && prefill.body.contains("from-example"),
            || format!("the prefill answer is: {}", prefill.body.trim()),
        );

        env.section("A compose stack");
        let stack = env.need_id(
            "compose id",
            api.create_compose(&CreateCompose {
                name: "globstack".to_owned(),
                project_id: project.clone(),
                compose_source_type: Some("raw".to_owned()),
                ..CreateCompose::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        // The stack's .env file carries the interpolated value into the
        // compose file's interpolation, and from there into the container.
        let compose = "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"3600\"]\n    environment:\n      FROM_INSTANCE: \"${FROM_INSTANCE}\"\n";
        let text = api
            .update_compose(&stack, &UpdateCompose { compose_content: compose.to_owned() })
            .await?;
        accepted("compose text", &text)?;
        let response = api
            .post(
                &format!("compose/{stack}/env-vars"),
                json!({"key": "FROM_INSTANCE", "value": "[[GREETING]]"}),
            )
            .await?;
        accepted("compose variable", &response)?;
        let response = api.deploy_compose(&stack).await?;
        accepted("compose deploy", &response)?;
        let status = env.wait_deploy(DeploymentKind::Compose, &stack, 30).await?;
        env.eq("the compose stack deploys", status.as_str(), "done");
        let printed = env.exec_in("globstack", &[], &["/bin/busybox", "env"]).await?;
        env.is(
            "the interpolated value reached the compose container",
            printed.output_contains("FROM_INSTANCE=hello-instance"),
            || format!("the container environment is: {}", printed.output().trim()),
        );
        Ok(())
    })
}
