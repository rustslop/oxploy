//! A `custom` domain over plain HTTP that names no certificate
//! (P09.S20): accepted on any proxy, its site is written without a
//!
//! `tls` line, and the host routes over plain HTTP.

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, create_domain_raw, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "plaincustom").await?;
        let app = image_app(env, &api, &project, "plainapp", WHOAMI).await?;
        let status = deploy(env, &api, &app).await?;
        env.eq("app deploys", status.as_str(), "done");
        let _ = env.wait_service(&app.service(), "1/1", 30).await?;
        let domain = create_domain_raw(
            &api,
            json!({
                "host": app.host(),
                "https": false,
                "port": 80,
                "certificate_type": "custom",
                "application_id": app.id,
            }),
        )
        .await?;
        env.is(
            "a custom domain over plain HTTP with no certificate is accepted (no 422)",
            (200..300).contains(&domain.code()),
            || domain.problem(),
        );
        env.eq(
            "the host routes over plain HTTP",
            &env.wait_route(&app.host(), 200, 15).await,
            &200,
        );
        // The rendered file for this host carries no tls line on the
        // plain-HTTP site (Caddy), and no certResolver (Traefik).
        let mut rendered = String::new();
        for dir in ["caddy/sites", "traefik/dynamic"] {
            if let Ok(entries) = std::fs::read_dir(env.data_dir().join(dir)) {
                for entry in entries.flatten() {
                    if let Ok(text) = std::fs::read_to_string(entry.path()) {
                        rendered.push_str(&text);
                    }
                }
            }
        }
        env.is(
            "no tls directive was written for the plain-HTTP custom domain",
            !rendered.contains("\ttls ") && !rendered.contains("certResolver"),
            || rendered.lines().take(20).collect::<Vec<_>>().join(" | "),
        );
        Ok(())
    })
}
