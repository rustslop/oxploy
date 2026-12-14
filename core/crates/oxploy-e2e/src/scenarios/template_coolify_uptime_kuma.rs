//! A Coolify catalog template (P06.S03): `uptime-kuma.yaml` deployed from
//! the bundled catalog gets its generated host, a domain that answers, and
//!
//! the same stored values after a redeploy.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{compose_environment, deployed_compose_file, env_value, project};
use crate::Failure;
use crate::env::Env;

/// The scenario: deploy the bundled template, fetch its domain, redeploy.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "kuma").await?;
        env.section("Deploy the bundled template");
        let deployed = api.post("compose/templates/deploy", json!({
            "name": "kuma", "project_id": project, "template_id": "uptime-kuma", "format": "magic-compose",
        })).await?;
        env.is("the template deploy is accepted", matches!(deployed.code(), 200 | 202), || {
            deployed.problem()
        });
        let deployed_json: Value = deployed.decode()?;
        let id = env.need(
            "template compose id",
            deployed_json.get("composeId").and_then(Value::as_str).map(str::to_owned),
        )?;
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &id, 120).await?;
        env.eq("uptime-kuma deploys", status.as_str(), "done");
        let compose: Value = api.get(&format!("compose/{id}")).await?.decode()?;
        env.eq(
            "the template compose holds its file in Oxploy",
            compose["compose_source_type"].as_str().unwrap_or_default(),
            "raw",
        );

        env.section("Its generated host");
        let environment = compose_environment(&api, &id).await?;
        let host = env_value(&environment, "SERVICE_FQDN_UPTIMEKUMA_3001")
            .or_else(|| {
                env_value(&environment, "SERVICE_URL_UPTIMEKUMA_3001")
                    .map(|url| url.trim_start_matches("http://").trim_end_matches('/').to_owned())
            })
            .unwrap_or_default();
        env.is("the FQDN magic variable got a value", !host.is_empty(), || {
            format!("environment was {environment:?}")
        });
        let answer = env.wait_route(&host, 200, 30).await;
        env.eq("its domain answers through the proxy", &answer, &200);
        let deployed_file = deployed_compose_file(env, "kuma");
        env.is(
            "the deployed file declares the volume the template mounts",
            deployed_file.contains("uptime-kuma-data") && deployed_file.contains("volumes:"),
            || format!("deployed file starts: {deployed_file:.200}"),
        );

        env.section("Redeploy keeps the values");
        let response = api.post(&format!("compose/{id}/redeploy"), json!({})).await?;
        env.is("the redeploy is accepted", matches!(response.code(), 200 | 202), || {
            response.problem()
        });
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &id, 120).await?;
        env.eq("the redeploy ends", status.as_str(), "done");
        let after = compose_environment(&api, &id).await?;
        env.is(
            "the generated host is the same after the redeploy",
            env_value(&after, "SERVICE_FQDN_UPTIMEKUMA_3001")
                == env_value(&environment, "SERVICE_FQDN_UPTIMEKUMA_3001"),
            || "the generated host changed across the redeploy".to_owned(),
        );

        env.section("A generated password");
        let pw_file = "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"100000\"]\n    environment:\n      - PW=$SERVICE_PASSWORD_WEB\n";
        let pw_deploy = api
            .post(
                "compose/templates/deploy",
                json!({
                    "name": "pwstack", "project_id": project, "compose_content": pw_file,
                }),
            )
            .await?;
        env.is(
            "the password template deploy is accepted",
            matches!(pw_deploy.code(), 200 | 202),
            || pw_deploy.problem(),
        );
        let pw_json: Value = pw_deploy.decode()?;
        let pw_id = env.need(
            "password compose id",
            pw_json.get("composeId").and_then(Value::as_str).map(str::to_owned),
        )?;
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &pw_id, 60).await?;
        env.eq("the password stack deploys", status.as_str(), "done");
        let pw_env = compose_environment(&api, &pw_id).await?;
        let password = env_value(&pw_env, "SERVICE_PASSWORD_WEB").unwrap_or_default();
        env.is(
            "a password was generated and stored",
            !password.is_empty() && password.len() == 16,
            || format!("environment was {pw_env:?}"),
        );
        let in_container = env.exec_in("pwstack-web", &[], &["printenv", "PW"]).await;
        env.is(
            "the container runs with the generated password",
            in_container.is_ok_and(|r| r.succeeded() && r.stdout.trim() == password),
            || "printenv PW did not answer the stored password".to_owned(),
        );
        let response = api.post(&format!("compose/{pw_id}/redeploy"), json!({})).await?;
        env.is(
            "the password stack redeploy is accepted",
            matches!(response.code(), 200 | 202),
            || response.problem(),
        );
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &pw_id, 60).await?;
        env.eq("the password stack redeploys", status.as_str(), "done");
        let pw_after = compose_environment(&api, &pw_id).await?;
        env.is(
            "the redeploy keeps the generated password",
            env_value(&pw_after, "SERVICE_PASSWORD_WEB").as_deref() == Some(password.as_str()),
            || "the generated password changed across the redeploy".to_owned(),
        );
        Ok(())
    })
}
