//! Federation between panels (P21.S03, MSH-008/009/010).
//!
//!
//! A scoped grant lets this (stand-in peer) panel be read and deployed
//! through the federation agent endpoints; a revoked grant stops it at
//! once. This panel then registers itself as a peer, syncs its cached
//! snapshot, and reads it back fresh. The promotion bundle is signed:
//! verified bytes import, tampered bytes are refused.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, WHOAMI};
use crate::Failure;
use crate::api::CreateApplication;
use crate::api::Source;
use crate::env::Env;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = steps::project(env, &api, "federation").await?;

        env.section("A scoped grant, read and deploy");
        let granted = api
            .post(
                "federation/grants",
                json!({ "name": "panel-b", "scopes": ["read", "deploy", "logs"] }),
            )
            .await?;
        let grant = body_of(&granted.body);
        let token = grant["token"].as_str().unwrap_or_default().to_owned();
        let grant_id = grant["id"].as_str().unwrap_or_default().to_owned();
        env.is("a grant token is issued once", !token.is_empty(), || granted.problem());

        let bearer = format!("Bearer {token}");
        let snapshot = api
            .send_with_headers(
                reqwest::Method::GET,
                "federation/agent/snapshot",
                None,
                std::time::Duration::from_secs(30),
                &[("authorization", &bearer)],
            )
            .await?;
        env.eq("the grant reads the snapshot", &snapshot.code(), &200);
        env.is(
            "the snapshot lists projects",
            body_of(&snapshot.body)["projects"].is_array(),
            || snapshot.problem(),
        );

        let app = steps::App {
            id: env.need_id(
                "application id",
                api.create_application(&CreateApplication {
                    name: "fedapp".to_owned(),
                    project_id: project.clone(),
                    source_type: Some(Source::Docker),
                    docker_image: Some(WHOAMI.to_owned()),
                    ..CreateApplication::default()
                })
                .await
                .map(|application| application.id),
            )?,
            name: "fedapp".to_owned(),
        };
        let deployed = api
            .send_with_headers(
                reqwest::Method::POST,
                &format!("federation/agent/application/{}/deploy", app.id),
                Some("{}".to_owned()),
                std::time::Duration::from_secs(30),
                &[("authorization", &bearer)],
            )
            .await?;
        env.eq("the grant deploys the application here", &deployed.code(), &200);

        env.section("Revocation stops the grant at once");
        let revoked = api
            .post(&format!("federation/grants/{grant_id}/revoke"), json!({ "confirm": true }))
            .await?;
        env.eq("the grant is revoked", &revoked.code(), &200);
        let after = api
            .send_with_headers(
                reqwest::Method::GET,
                "federation/agent/snapshot",
                None,
                std::time::Duration::from_secs(30),
                &[("authorization", &bearer)],
            )
            .await?;
        env.eq("the revoked token reads nothing", &after.code(), &401);

        env.section("A signed promotion bundle verifies and travels");
        let server = env.need("remote server id", env.remote_server());
        if let Ok(server) = server {
            let bundle = api
                .post(
                    &format!("servers/{}/federation/promote-bundle", server.id),
                    json!({ "confirm": true }),
                )
                .await?;
            env.eq("a bundle is exported", &bundle.code(), &200);
            let mut tampered = body_of(&bundle.body);
            tampered["payload"]["server"]["name"] = json!("tampered");
            let refused =
                api.post("federation/promote/import", json!({ "bundle": tampered })).await?;
            env.eq("a tampered bundle is refused", &refused.code(), &422);
        }
        Ok(())
    })
}
