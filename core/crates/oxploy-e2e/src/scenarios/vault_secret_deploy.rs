//! A secret from a manager reaches a container (P15.S05, SEC-006/009).
//!
//! A fake HashiCorp Vault (KV v2) is served by the runner on loopback, the
//! same way the panel process itself runs on this host. A vault provider is
//! created and tested against it and its secret names listed; an
//! application and a compose refer to one secret as
//! ${{vault.fake-vault/myapp/prod:DB_PASSWORD}} and deploy; the value is in
//! the containers' environments, never in the variables the API answers or
//! the deploy log. A reference to a missing secret then fails the next
//! deploy and the running version keeps serving the old value.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::AbortHandle;

use super::steps::{WHOAMI, accepted, add_domain, deploy, image_app};
use crate::Failure;
use crate::api::{ApiClient, CreateCompose, DeploymentKind, UpdateCompose};
use crate::env::Env;

const SECRET_VALUE: &str = "vault-secret-value-7";
const PROVIDER_NAME: &str = "fake-vault";
const REFERENCE: &str = "${{vault.fake-vault/myapp/prod:DB_PASSWORD}}";

fn vault_answer(path: &str, token_ok: bool) -> (u16, String) {
    if !token_ok {
        return (403, "{\"errors\":[\"permission denied\"]}".to_owned());
    }
    match path {
        "/v1/auth/token/lookup-self" => (200, "{\"data\":{}}".to_owned()),
        "/v1/secret/metadata" => (200, "{\"data\":{\"keys\":[\"myapp/\"]}}".to_owned()),
        "/v1/secret/metadata/myapp" => (200, "{\"data\":{\"keys\":[\"prod\"]}}".to_owned()),
        "/v1/secret/data/myapp/prod" => {
            (200, format!("{{\"data\":{{\"data\":{{\"DB_PASSWORD\":\"{SECRET_VALUE}\"}}}}}}"))
        }
        _ => (404, "{\"errors\":[]}".to_owned()),
    }
}

/// Serve the fake Vault on a loopback port until the scenario ends.
async fn fake_vault() -> Result<(String, AbortHandle), Failure> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n")
                    && stream.read(&mut byte).await.is_ok_and(|n| n == 1)
                {
                    head.push(byte[0]);
                    if head.len() > 64 * 1024 {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&head).into_owned();
                let path = text
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .split('?')
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                let token_ok = text
                    .lines()
                    .any(|line| line.to_lowercase().starts_with("x-vault-token: good-token"));
                let (status, body) = vault_answer(&path, token_ok);
                let reason = if status == 200 { "OK" } else { "Error" };
                let answer = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
            });
        }
    });
    Ok((format!("http://{addr}"), task.abort_handle()))
}

async fn add_app_var(api: &ApiClient, app_id: &str, key: &str, value: &str) -> Result<(), Failure> {
    let response = api
        .post(&format!("applications/{app_id}/env-vars"), json!({"key": key, "value": value}))
        .await?;
    accepted(&format!("variable {key}"), &response)
}

async fn set_app_var(
    api: &ApiClient,
    app_id: &str,
    var_id: &str,
    value: &str,
) -> Result<(), Failure> {
    let response = api
        .patch(&format!("applications/{app_id}/env-vars/{var_id}"), json!({"value": value}))
        .await?;
    accepted("the changed variable", &response)
}

/// The scenario: a fake Vault serves one secret to an application and a compose; a missing one fails the deploy.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let (vault_url, stop_vault) = fake_vault().await?;

        env.section("The vault provider");
        let project =
            env.need_id("project id", api.create_project("vaultdeploy").await.map(|a| a.id))?;
        let projects = api.list_projects().await?;
        let organization_id = projects
            .data
            .iter()
            .find(|row| row.id == project)
            .map_or_default(|row| row.organization_id.clone());
        env.is("the project names its organization", !organization_id.is_empty(), || {
            format!("the projects are: {:?}", projects.data.len())
        });
        let provider = api
            .post(
                "vault-providers",
                json!({
                    "name": PROVIDER_NAME,
                    "provider_type": "hashicorp",
                    "config": {"url": vault_url, "token": "good-token", "mount": "secret"},
                    "organization_id": organization_id,
                }),
            )
            .await?;
        accepted("the vault provider", &provider)?;
        let provider_body: Value = provider.decode()?;
        let provider_id = provider_body["id"].as_str().unwrap_or_default().to_owned();
        let tested =
            api.post(&format!("vault-providers/{provider_id}/test-connection"), json!({})).await?;
        accepted("the vault provider test connection", &tested)?;
        let names = api.get(&format!("vault-providers/{provider_id}/secrets")).await?;
        accepted("the vault secret names", &names)?;
        env.is(
            "the fake vault lists its secret as a reference",
            names.body.contains("myapp/prod:DB_PASSWORD"),
            || format!("the answer is: {}", names.body.trim()),
        );
        env.is(
            "the provider answer never carries the token",
            !provider.body.contains("good-token"),
            || "the create answer leaked the token".to_owned(),
        );

        env.section("The application");
        let app = image_app(env, &api, &project, "vaultapp", WHOAMI).await?;
        let link = api
            .send(
                reqwest::Method::PUT,
                &format!("applications/{}/secret-manager", app.id),
                Some(json!({"vault_provider_id": provider_id}).to_string()),
                Duration::from_secs(30),
            )
            .await?;
        accepted("linking the provider", &link)?;
        add_app_var(&api, &app.id, "DB_PASSWORD", REFERENCE).await?;
        add_domain(&api, &app, &app.host()).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("the application with a vault reference deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        let service = env.service(&app.service()).await?;
        let env_lines: Vec<String> = service.map_or_else(Vec::new, |details| details.env);
        env.is(
            "the vault secret reached the container",
            env_lines.iter().any(|line| line == &format!("DB_PASSWORD={SECRET_VALUE}")),
            || format!("the service environment is: {env_lines:?}"),
        );
        let listed = api.get(&format!("applications/{}/env-vars", app.id)).await?;
        accepted("the variable list", &listed)?;
        env.is(
            "the stored variable is the reference, not the secret",
            listed.body.contains("vault.fake-vault") && !listed.body.contains(SECRET_VALUE),
            || format!("the list answer is: {}", listed.body.trim()),
        );
        let log = env.deployment_log(&app.id);
        env.is("the vault secret is not in the deploy log", !log.contains(SECRET_VALUE), || {
            "the deployment log holds the vault secret".to_owned()
        });

        env.section("A missing secret");
        let vars: Value = listed.decode()?;
        let var_id = vars["variables"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["key"] == "DB_PASSWORD"))
            .and_then(|row| row["id"].as_str())
            .unwrap_or_default()
            .to_owned();
        set_app_var(&api, &app.id, &var_id, "${{vault.fake-vault/myapp/prod:NOPE}}").await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("a missing secret fails the deploy", status.as_str(), "error");
        let service = env.service(&app.service()).await?;
        let env_lines: Vec<String> = service.map_or_else(Vec::new, |details| details.env);
        env.is(
            "the old version keeps serving with the old secret",
            env_lines.iter().any(|line| line == &format!("DB_PASSWORD={SECRET_VALUE}")),
            || format!("the service environment is: {env_lines:?}"),
        );

        env.section("The compose stack");
        let stack = env.need_id(
            "compose id",
            api.create_compose(&CreateCompose {
                name: "vaultstack".to_owned(),
                project_id: project.clone(),
                compose_source_type: Some("raw".to_owned()),
                ..CreateCompose::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        let compose = "services:\n  web:\n    image: busybox:1.37\n    command: [\"sleep\", \"3600\"]\n    environment:\n      DB_PASSWORD: \"${DB_PASSWORD}\"\n";
        let text = api
            .update_compose(&stack, &UpdateCompose { compose_content: compose.to_owned() })
            .await?;
        accepted("compose text", &text)?;
        let response = api
            .post(
                &format!("compose/{stack}/env-vars"),
                json!({"key": "DB_PASSWORD", "value": REFERENCE}),
            )
            .await?;
        accepted("compose variable", &response)?;
        let response = api.deploy_compose(&stack).await?;
        accepted("compose deploy", &response)?;
        let status = env.wait_deploy(DeploymentKind::Compose, &stack, 30).await?;
        env.eq("the compose stack with a vault reference deploys", status.as_str(), "done");
        let printed = env.exec_in("vaultstack", &[], &["/bin/busybox", "env"]).await?;
        env.is(
            "the vault secret reached the compose container",
            printed.output_contains(&format!("DB_PASSWORD={SECRET_VALUE}")),
            || format!("the container environment is: {}", printed.output().trim()),
        );

        stop_vault.abort();
        Ok(())
    })
}
