//! A project's compose policy (P06.S07): with `refuse_privileged` on, a
//! privileged service is refused at deploy with the service named and
//!
//! nothing queued; turning it off lets the same stack deploy.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{compose_json, deploy_compose, project};
use crate::Failure;
use crate::env::Env;

/// Set a project's compose policy.
async fn set_policy(
    api: &crate::api::ApiClient,
    project: &str,
    body: serde_json::Value,
) -> Result<crate::api::Response, Failure> {
    Ok(api
        .send(
            reqwest::Method::PUT,
            &format!("projects/{project}/compose-policy"),
            Some(body.to_string()),
            Duration::from_secs(30),
        )
        .await?)
}

/// The scenario: refuse, then allow.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "compose-policy").await?;
        let policy = set_policy(
            &api,
            &project,
            json!({ "refuse_privileged": true, "refuse_host_network": true }),
        )
        .await?;
        env.eq("the policy is set", &policy.code(), &200);

        env.section("Refused under the policy");
        let privileged = compose_json(env, &api, json!({
            "name": "polpriv", "project_id": project, "compose_source_type": "raw",
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    privileged: true\n    command: [\"sleep\", \"100000\"]\n",
        })).await?;
        let refused = api.deploy_compose(&privileged).await?;
        env.eq("a privileged service is refused", &refused.code(), &422);
        env.is("the refusal names the service", refused.body.contains("web"), || {
            refused.body.clone()
        });
        let deployments: serde_json::Value =
            api.get(&format!("deployments/compose/{privileged}")).await?.decode()?;
        env.is("nothing was queued", deployments.as_array().is_some_and(Vec::is_empty), || {
            format!("deployments: {deployments}")
        });
        let hostnet = compose_json(env, &api, json!({
            "name": "polhost", "project_id": project, "compose_source_type": "raw",
            "compose_content": "services:\n  web:\n    image: busybox:1.37\n    network_mode: host\n    command: [\"sleep\", \"100000\"]\n",
        })).await?;
        let refused = api.deploy_compose(&hostnet).await?;
        env.eq("a host-network service is refused", &refused.code(), &422);

        env.section("Allowed once the policy is off");
        let off = set_policy(
            &api,
            &project,
            json!({ "refuse_privileged": false, "refuse_host_network": false }),
        )
        .await?;
        env.eq("the policy is turned off", &off.code(), &200);
        let status = deploy_compose(env, &api, &privileged, 60).await?;
        env.eq("the same privileged stack now deploys", status.as_str(), "done");
        Ok(())
    })
}
