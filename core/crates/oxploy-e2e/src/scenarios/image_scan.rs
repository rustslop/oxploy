//! Image scans and deployment screenshots (P22.S04, DEV-007 and DEV-008):
//!
//! a deployed application carries a Trivy report, an old image with known CVEs
//! is reported, a failed or slow scan never fails the deploy that already
//! succeeded, and a screenshot of the deployment appears as a PNG.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{WHOAMI, accepted, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "image-scan").await?;
        let app = image_app(env, &api, &project, "scan-app", WHOAMI).await?;

        env.section("deploy first, scan after");
        let status = deploy(env, &api, &app).await?;
        env.eq("the deploy succeeded on its own", &status, &"done".to_owned());
        let deployment_id = {
            let deployments = api
                .deployments(crate::api::DeploymentKind::Application, &app.id)
                .await
                .unwrap_or_default();
            deployments
                .first()
                .and_then(|d| d.deployment_id.clone())
                .unwrap_or_default()
        };
        env.is("a deployment id was recorded", !deployment_id.is_empty(), || {
            String::from("no deployment id came back")
        });

        // The post-deploy hook scans by itself; the list shows its row
        // when it has run. A scan that fails is recorded, never fatal.
        let hooked = env
            .wait_for(40, Duration::from_secs(3), || async {
                api.get(&format!("applications/{}/scans", app.id)).await.is_ok_and(|response| {
                    let body: Value = response.decode().unwrap_or(Value::Null);
                    body.as_array().is_some_and(|rows| {
                        rows.iter().any(|row| row["deployment_id"] == json!(deployment_id))
                    })
                })
            })
            .await;
        env.is("the post-deploy scan is stored for the deployment", hooked, || {
            String::from("no scan row for the deployment appeared")
        });

        env.section("an image with known CVEs");
        let response = api
            .send(
                reqwest::Method::POST,
                &format!("applications/{}/scans", app.id),
                Some(json!({ "image": "alpine:3.9" }).to_string()),
                Duration::from_secs(600),
            )
            .await?;
        accepted("the manual scan ask", &response)?;
        let scan: Value = response.decode().unwrap_or(Value::Null);
        env.eq("the manual scan ends done", &scan["status"].clone(), &json!("done"));
        let total = scan["summary"]["total"].as_u64().unwrap_or(0);
        env.is("the old image reports vulnerabilities", total > 0, || format!("it was {scan}"));
        let counted = ["critical", "high", "medium", "low", "unknown"]
            .iter()
            .map(|key| scan["summary"][*key].as_u64().unwrap_or(0))
            .sum::<u64>();
        env.eq("the counts add up", &counted, &total);

        env.section("the deployment screenshot");
        let captured = api
            .send(
                reqwest::Method::POST,
                &format!("deployments/{deployment_id}/screenshot"),
                Some(json!({ "url": "https://example.com" }).to_string()),
                Duration::from_secs(300),
            )
            .await?;
        accepted("the screenshot ask", &captured)?;
        let shot: Value = captured.decode().unwrap_or(Value::Null);
        env.eq("the screenshot ends done", &shot["status"].clone(), &json!("done"));

        if let Some(cookie) = api.cookie_header() {
            let url = format!(
                "{}/deployments/{deployment_id}/screenshot",
                env.url().trim_end_matches('/')
            );
            match reqwest::Client::new().get(&url).header("Cookie", cookie).send().await {
                Ok(response) => {
                    let bytes = response.bytes().await.unwrap_or_default();
                    env.is(
                        "the screenshot is a PNG",
                        bytes.len() > 8 && bytes[0] == 0x89 && &bytes[1..4] == b"PNG",
                        || format!("it was {} bytes", bytes.len()),
                    );
                }
                Err(error) => env.is("the screenshot is a PNG", false, || error.to_string()),
            }
        }
        Ok(())
    })
}
