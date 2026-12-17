//! Developer-tools P22 gaps proven through the panel API (DEV-010, DEV-013).
//!
//! Project-group shared variables reach every member application on its next
//! deploy, and credential detection is a live scan that redacts values and
//! only verifies on demand (never dialing a database URL).

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{accepted, deploy, image_app, project};
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;

async fn add_app_var(api: &ApiClient, app_id: &str, key: &str, value: &str) -> Result<(), Failure> {
    let response = api
        .post(&format!("applications/{app_id}/env-vars"), json!({"key": key, "value": value}))
        .await?;
    accepted(&format!("application variable {key}"), &response)
}

async fn service_env(env: &Env, app_name: &str) -> Result<Vec<String>, Failure> {
    let name = format!("oxploy-{app_name}");
    let _ = env.wait_service(&name, "1/1", 30).await?;
    let service = env.service(&name).await?;
    Ok(service.map_or_else(Vec::new, |details| details.env))
}

fn has_env(lines: &[String], expected: &str) -> bool {
    lines.iter().any(|line| line == expected)
}

/// The scenario: group variables across members, then credential checks.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project_id = project(env, &api, "devtools").await?;

        env.section("Project groups: a shared variable reaches every member");
        let created = api
            .post(&format!("projects/{project_id}/project-groups"), json!({ "name": "web-stack" }))
            .await?;
        accepted("create project group", &created)?;
        let group: Value = created.decode()?;
        let group_id = env
            .need("project group id", group.get("id").and_then(Value::as_str).map(str::to_owned))?;
        let app_a = image_app(env, &api, &project_id, "groupa", "nginx:1.29").await?;
        let app_b = image_app(env, &api, &project_id, "groupb", "nginx:1.29").await?;
        for app in [&app_a, &app_b] {
            let response = api
                .post(
                    &format!("project-groups/{group_id}/members"),
                    json!({"application_id": app.id, "apply_repository": false}),
                )
                .await?;
            accepted(&format!("add {} to the group", app.name), &response)?;
        }
        let vars = api
            .put(
                &format!("project-groups/{group_id}/env-vars"),
                json!({
                    "variables": [
                        {"key": "GROUP_SHARED", "value": "first", "build_time": false, "runtime": true}
                    ]
                }),
            )
            .await?;
        accepted("save the group variable", &vars)?;

        for app in [&app_a, &app_b] {
            let status = deploy(env, &api, app).await?;
            env.eq(
                &format!("{} deploys with the group variable", app.name),
                status.as_str(),
                "done",
            );
            let lines = service_env(env, &app.name).await?;
            env.is(
                &format!("{} receives GROUP_SHARED=first", app.name),
                has_env(&lines, "GROUP_SHARED=first"),
                || format!("the service environment is: {lines:?}"),
            );
        }

        let vars = api
            .put(
                &format!("project-groups/{group_id}/env-vars"),
                json!({
                    "variables": [
                        {"key": "GROUP_SHARED", "value": "second", "build_time": false, "runtime": true}
                    ]
                }),
            )
            .await?;
        accepted("change the group variable", &vars)?;
        for app in [&app_a, &app_b] {
            let status = deploy(env, &api, app).await?;
            env.eq(
                &format!("{} redeploys with the changed group variable", app.name),
                status.as_str(),
                "done",
            );
            let lines = service_env(env, &app.name).await?;
            env.is(
                &format!("{} receives GROUP_SHARED=second", app.name),
                has_env(&lines, "GROUP_SHARED=second"),
                || format!("the service environment is: {lines:?}"),
            );
        }

        env.section("Credential detection: live scan, redacted, verify only on demand");
        let credential_app = image_app(env, &api, &project_id, "credapp", "nginx:1.29").await?;
        let secret_db = "postgres://user:sup3r-s3cret@127.0.0.1:1/creds";
        let secret_github = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";
        add_app_var(&api, &credential_app.id, "DATABASE_URL", secret_db).await?;
        add_app_var(&api, &credential_app.id, "GITHUB_TOKEN", secret_github).await?;
        let scan = api
            .post(
                "credential-checks",
                json!({"resource_type": "application", "resource_id": credential_app.id}),
            )
            .await?;
        accepted("scan credentials", &scan)?;
        env.is(
            "the scan answer carries no raw secret values",
            !scan.body.contains("sup3r-s3cret") && !scan.body.contains(secret_github),
            || format!("the scan answer leaked a value: {}", scan.body.trim()),
        );
        let findings: Vec<Value> = scan.decode()?;
        let find = |kind: &str| {
            findings
                .iter()
                .find(|finding| finding.get("kind").and_then(Value::as_str) == Some(kind))
                .cloned()
        };
        let db_finding = find("database_url_with_password");
        let github_finding = find("github_token");
        env.is(
            "the live scan finds the database URL and GitHub token",
            db_finding.is_some() && github_finding.is_some(),
            || format!("the scan findings are: {findings:?}"),
        );
        env.is(
            "the findings previews hide the secrets",
            findings.iter().all(|finding| {
                let preview = finding.get("value_preview").and_then(Value::as_str).unwrap_or("");
                !preview.contains("sup3r-s3cret") && !preview.contains(secret_github)
            }),
            || format!("the scan findings are: {findings:?}"),
        );
        let listed =
            api.get(&format!("credential-checks/application/{}", credential_app.id)).await?;
        accepted("list credential findings", &listed)?;
        env.is(
            "the stored findings include the scanned database URL",
            listed.body.contains("database_url_with_password")
                && !listed.body.contains("sup3r-s3cret"),
            || format!("the stored findings are: {}", listed.body.trim()),
        );
        if let Some(db) = db_finding {
            let id = db.get("id").and_then(Value::as_str).unwrap_or_default();
            let started = std::time::Instant::now();
            let verified = api.post(&format!("credential-checks/{id}/verify"), json!({})).await?;
            let elapsed = started.elapsed();
            accepted("verify the database URL finding", &verified)?;
            let body: Value = verified.decode()?;
            env.eq(
                "verifying a database URL does not dial it",
                body.get("verified_status").and_then(Value::as_str).unwrap_or_default(),
                "unknown",
            );
            env.is(
                "the verify answer says asking would dial the host",
                body.get("verified_detail")
                    .and_then(Value::as_str)
                    .is_some_and(|detail| detail.contains("dial")),
                || format!("the verify answer is: {body}"),
            );
            env.is(
                "the verify answer came back at once, not after a connection attempt",
                elapsed < std::time::Duration::from_secs(2),
                || format!("verify took {elapsed:?}"),
            );
        }
        Ok(())
    })
}
