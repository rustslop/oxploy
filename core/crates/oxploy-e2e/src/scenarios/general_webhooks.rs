//! General signed webhooks (P20.S06, AUT-010): a bad signature is a
//! 401, a non-matching branch is ignored, a matching branch runs the target.
use super::steps::{image_app, project};
use crate::Failure;
use crate::env::Env;
use futures_util::future::BoxFuture;
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use std::time::Duration;

fn sign(secret: &str, body: &str) -> String {
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return String::new();
    };
    mac.update(body.as_bytes());
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

/// The scenario (see the module docs).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project_id = project(env, &api, "hookproj").await?;
        let app = image_app(env, &api, &project_id, "hookapp", "nginx:1.27").await?;
        let created = api.post("automation/webhooks", json!({
            "name": "deploy-hook", "target_type": "application", "target_id": app.id, "branch_filter": "main",
        })).await?;
        let created: Value = created.decode()?;
        let hook_id = env.need("webhook id", created["id"].as_str().map(str::to_owned))?;
        let secret =
            env.need("webhook secret (shown once)", created["secret"].as_str().map(str::to_owned))?;
        let path = format!("automation-webhooks/{hook_id}/trigger");
        let timeout = Duration::from_secs(30);

        env.section("A bad signature is a 401 and runs nothing");
        let body = r#"{"ref":"refs/heads/main"}"#;
        let unsigned = api
            .send_with_headers(reqwest::Method::POST, &path, Some(body.to_owned()), timeout, &[])
            .await?;
        env.eq("an unsigned delivery is a 401", &unsigned.code(), &401);
        let forged = sign("not-the-secret", body);
        let bad = api
            .send_with_headers(
                reqwest::Method::POST,
                &path,
                Some(body.to_owned()),
                timeout,
                &[("x-oxploy-signature", &forged)],
            )
            .await?;
        env.eq("a forged signature is a 401", &bad.code(), &401);

        env.section("A non-matching branch is ignored");
        let dev_body = r#"{"ref":"refs/heads/dev"}"#;
        let dev_sig = sign(&secret, dev_body);
        let ignored = api
            .send_with_headers(
                reqwest::Method::POST,
                &path,
                Some(dev_body.to_owned()),
                timeout,
                &[("x-oxploy-signature", &dev_sig)],
            )
            .await?;
        let ignored: Value = ignored.decode()?;
        env.eq("the dev delivery is ignored", &ignored["ignored"], &json!(true));

        env.section("A matching branch runs the target");
        let sig = sign(&secret, body);
        let ran = api
            .send_with_headers(
                reqwest::Method::POST,
                &path,
                Some(body.to_owned()),
                timeout,
                &[("x-oxploy-signature", &sig)],
            )
            .await?;
        let ran: Value = ran.decode()?;
        env.eq("the main delivery runs", &ran["ignored"], &json!(false));
        env.is(
            "it answers the run it started",
            ran["job_id"].as_str().is_some_and(|j| !j.is_empty()),
            || format!("{ran}"),
        );
        Ok(())
    })
}
