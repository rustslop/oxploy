//! Applications on separate managed networks cannot reach each other by
//! name, and both answer through the proxy (P04.S05).

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{WHOAMI, add_domain, deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// Create a managed network and return its id.
async fn create_network(
    env: &Env,
    api: &crate::api::ApiClient,
    name: &str,
) -> Result<String, Failure> {
    let orgs = api.organizations().await.map_err(|e| Failure::new(e.to_string()))?;
    let org = orgs
        .data
        .first()
        .map(|o| o.id.clone())
        .ok_or_else(|| Failure::new("no organization to own the network"))?;
    let (network, _) = (name, org.clone());
    let answer = api
        .post("networks", json!({ "name": network, "organization_id": org }))
        .await
        .map_err(|e| Failure::new(e.to_string()))?;
    if !(200..300).contains(&answer.code()) {
        return Err(env.abort(format!("creating network {name}: {}", answer.problem())));
    }
    let body: serde_json::Value = answer.decode().map_err(|e| Failure::new(e.to_string()))?;
    let id = body["network_id"].as_str().unwrap_or_default().to_owned();
    if id.is_empty() {
        return Err(env.abort(format!("creating network {name} gave no network_id: {body}")));
    }
    Ok(id)
}

/// The scenario: two apps, two networks, proxy reaches both, names do not cross.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "network-isolation").await?;
        let net_a = create_network(env, &api, "iso-net-a").await?;
        let net_b = create_network(env, &api, "iso-net-b").await?;
        let app_a = image_app(env, &api, &project, "netaapp", WHOAMI).await?;
        let app_b = image_app(env, &api, &project, "netbapp", WHOAMI).await?;

        env.section("Deploy targets");
        let bad = api
            .patch_application_raw(&app_a.id, json!({ "network_id": "no-such-network" }))
            .await?;
        env.eq("a network that does not exist is rejected", &bad.code(), &422);
        for (app, net) in [(&app_a, &net_a), (&app_b, &net_b)] {
            let saved = api.patch_application_raw(&app.id, json!({ "network_id": net })).await?;
            env.eq(&format!("{} is put on its network", app.name), &saved.code(), &200);
            add_domain(&api, app, &app.host()).await?;
        }

        env.section("Both answer through the proxy");
        for app in [&app_a, &app_b] {
            let status = deploy(env, &api, app).await?;
            env.eq(&format!("{} deploys on its network", app.name), status.as_str(), "done");
            let code = env.wait_route(&app.host(), 200, 15).await;
            env.eq(&format!("{} answers through the proxy", app.name), &code, &200);
        }

        env.section("Names do not cross networks");
        let probe = |target: &str| {
            format!("wget -q -T 5 -O - http://{target}:80/ 2>&1 | head -c 200; true")
        };
        let same = env
            .run_once("iso-net-a", "alpine:3", &["sh", "-c", &probe(&app_a.service())], &[])
            .await
            .unwrap_or_default();
        env.is("an app answers by name on its own network", same.contains("Hostname:"), || {
            format!("probe on iso-net-a for {} said: {same}", app_a.service())
        });
        let cross = env
            .run_once("iso-net-a", "alpine:3", &["sh", "-c", &probe(&app_b.service())], &[])
            .await
            .unwrap_or_default();
        env.is(
            "the other network's app does not answer by name across",
            !cross.contains("Hostname:"),
            || format!("probe on iso-net-a for {} said: {cross}", app_b.service()),
        );
        Ok(())
    })
}
