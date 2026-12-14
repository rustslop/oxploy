//! A domain naming its uploaded certificate (P09.S13): on Caddy the
//! site block carries `tls <cert> <key>` for the named certificate and
//!
//! the host answers with it, on either deploy runtime; a `custom`
//! HTTPS domain naming none is refused with 422 before its row.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    WHOAMI, create_domain_raw, deploy, image_app, self_signed_cert, served_debug, upload_cert,
    wait_fingerprint, wait_https,
};
use crate::Failure;
use crate::env::Env;

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = api.create_project("domaincert").await?;
        let app = image_app(env, &api, &project.id, "namedapp", WHOAMI).await?;
        let host = app.host();

        env.section("Refused without a certificate");
        let refused = create_domain_raw(
            &api,
            json!({
                "host": host,
                "https": true,
                "port": 80,
                "certificate_type": "custom",
                "application_id": app.id,
            }),
        )
        .await?;
        // Only Caddy refuses: it serves an uploaded certificate solely
        // to a site that names it. Traefik chooses a certificate by the
        // SNI the request asks for, so it needs no name.
        if env.proxy() == "caddy" {
            env.eq(
                "a custom HTTPS domain naming no certificate is refused on Caddy",
                &refused.code(),
                &422,
            );
        } else {
            env.is(
                "a custom HTTPS domain naming no certificate is accepted on Traefik",
                (200..300).contains(&refused.code()),
                || refused.problem(),
            );
        }

        env.section("Named certificate");
        let (chain, key, fp) = self_signed_cert(env, "named-cert", &host)?;
        let cert_id =
            upload_cert(&api, &project.organization_id, "named-cert", &chain, &key).await?;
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
            "the named-certificate domain is accepted",
            (200..300).contains(&domain.code()),
            || domain.problem(),
        );
        env.eq("the app answers over HTTPS", &wait_https(env, &host, "/", 200, 15).await, &200);
        let served = wait_fingerprint(env, &host, &fp, 15).await;
        let debug = served_debug(env);
        env.is("the named certificate is the one served", served == fp, || {
            format!("expected {fp}, got {served}; s_client: {debug}")
        });

        // Deleting a certificate a domain names is a conflict.
        let deleted = api
            .send(
                reqwest::Method::DELETE,
                &format!("certificates/{cert_id}"),
                None,
                std::time::Duration::from_secs(30),
            )
            .await?;
        env.eq("deleting a named certificate answers 409", &deleted.code(), &409);
        Ok(())
    })
}
