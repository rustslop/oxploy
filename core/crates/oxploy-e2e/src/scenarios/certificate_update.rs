//! Certificate update (P09.S05): a domain served with an uploaded
//! certificate answers with it, and after `PATCH /certificates/{id}`
//!
//! replaces the chain and key, the replaced certificate is what the
//! proxy serves.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    WHOAMI, create_domain_raw, deploy, https_get, image_app, self_signed_cert, served_debug,
    served_fingerprint, upload_cert, wait_fingerprint,
};
use crate::Failure;
use crate::env::Env;

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = api.create_project("certupdate").await?;
        let app = image_app(env, &api, &project.id, "certapp", WHOAMI).await?;
        let host = app.host();

        env.section("Upload and serve");
        let (chain_a, key_a, fp_a) = self_signed_cert(env, "cert-a", &host)?;
        let cert_id =
            upload_cert(&api, &project.organization_id, "cert-a", &chain_a, &key_a).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        let domain = create_domain_raw(
            &api,
            json!({
                "host": host,
                "https": true,
                "port": 80,
                "certificate_type": "custom",
                "certificate_id": cert_id,
                "application_id": app.id,
            }),
        )
        .await?;
        env.is(
            "the custom-certificate domain is accepted",
            (200..300).contains(&domain.code()),
            || domain.problem(),
        );
        let status = super::steps::wait_https(env, &host, "/", 200, 15).await;
        env.eq("the app answers over HTTPS", &status, &200);
        let served = wait_fingerprint(env, &host, &fp_a, 15).await;
        let debug = served_debug(env);
        env.is("the uploaded certificate is the one served", served == fp_a, || {
            format!("expected {fp_a}, got {served}; s_client: {debug}")
        });

        env.section("Replace it");
        let (chain_b, key_b, fp_b) = self_signed_cert(env, "cert-b", &host)?;
        let patched = api
            .patch(
                &format!("certificates/{cert_id}"),
                json!({ "certificate_chain": chain_b, "private_key": key_b }),
            )
            .await?;
        env.is(
            "replacing the certificate is accepted",
            (200..300).contains(&patched.code()),
            || patched.problem(),
        );
        let served = wait_fingerprint(env, &host, &fp_b, 15).await;
        let manual_reload = env
            .exec_in(
                "oxploy-caddy",
                &[],
                &["caddy", "reload", "--config", "/etc/caddy/Caddyfile", "--adapter", "caddyfile"],
            )
            .await
            .map_or_else(|e| e.message, |r| format!("exit {:?}: {}", r.exit_code, r.output()));
        let served_after_manual = wait_fingerprint(env, &host, &fp_b, 10).await;
        let debug = served_debug(env);
        let caddy_logs = env.container_logs("oxploy-caddy", 15).await.unwrap_or_default();
        let on_disk = super::steps::cert_fingerprint(
            &env.data_dir().join("traefik/certificates").join(&cert_id).join("chain.crt"),
        )
        .unwrap_or_default();
        env.is("the replaced certificate is now served", served == fp_b, || {
            format!("expected {fp_b}, got {served} (fp_a {fp_a}, on-disk {on_disk}) (after manual reload: {served_after_manual}; reload exec: {manual_reload}); caddy logs: {caddy_logs}")
        });
        let answer = https_get(env, &host, "/", false).await;
        env.is("the app still answers with the new certificate", answer.status == 200, || {
            format!("status {}", answer.status)
        });
        let _ = served_fingerprint(env, &host);
        Ok(())
    })
}
