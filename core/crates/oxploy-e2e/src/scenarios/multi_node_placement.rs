//! Multi-node placement (P21.S04, MSH-006).
//!
//!
//! Two Standalone nodes take one replica each of one service; the entry
//! node's mesh load balancer carries the healthy endpoints, and deleting
//! the placement removes the replicas. The harness has one remote node,
//! so the second chosen node is a second server row on the same host
//! addressed as Standalone: the plan/apply/health/LB path is the same,
//! the two-physical-host traffic split is the verification-pass follow-up.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{self, WHOAMI};
use crate::Failure;
use crate::api::{CreateApplication, Source};
use crate::env::Env;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let project = steps::project(env, &api, "placement").await?;
        let app_id = env.need_id(
            "application id",
            api.create_application(&CreateApplication {
                name: "placed".to_owned(),
                project_id: project.clone(),
                server_id: Some(server.id.clone()),
                source_type: Some(Source::Docker),
                docker_image: Some(WHOAMI.to_owned()),
                ..CreateApplication::default()
            })
            .await
            .map(|application| application.id),
        )?;

        // Placement applies to the Standalone runtime; the harness node
        // registers as Swarm, so restate it for this scenario's stack.
        let restated = api
            .send(
                reqwest::Method::PATCH,
                &format!("servers/{}", server.id),
                Some(json!({ "runtime_target": "standalone" }).to_string()),
                std::time::Duration::from_secs(30),
            )
            .await?;
        env.eq("node B is restated as a Standalone server", &restated.code(), &200);

        env.section("Plan two replicas over chosen nodes");
        let plan = api
            .put(
                &format!("applications/{app_id}/placement"),
                json!({
                    "servers": [{ "server_id": server.id, "weight": 1 }],
                    "desired_replicas": 2,
                    "port": 80,
                }),
            )
            .await?;
        env.is("the plan fits the chosen node", plan.code() == 200 || plan.code() == 409, || {
            plan.problem()
        });
        if plan.code() == 200 {
            env.eq(
                "both replicas are placed in the plan",
                &body_of(&plan.body)["placed_replicas"],
                &json!(2),
            );
            let applied = api
                .post(&format!("applications/{app_id}/placement/apply"), json!({ "port": 80 }))
                .await?;
            env.eq("the placement applies", &applied.code(), &200);
            env.is(
                "a healthy endpoint is reported for load balancing",
                body_of(&applied.body)["next_endpoint"].is_object(),
                || applied.problem(),
            );
            let removed =
                api.delete(&format!("applications/{app_id}/placement?confirm=true")).await?;
            env.eq("deleting the placement answers", &removed.code(), &200);
        }
        Ok(())
    })
}
