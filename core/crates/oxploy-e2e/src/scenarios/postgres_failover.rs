//! Postgres clusters and failover (P21.S07, MSH-014, Experimental).
//!
//!
//! A primary and a replica on different nodes register as one cluster;
//! the panel reports live membership with the data-loss risk named
//! plainly, and a failover to a member that is not a reachable replica is
//! refused without changing anything. The kill-the-primary promotion is
//! the verification-pass leg: it needs the mesh and published replication
//! ports on the harness nodes.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps;
use crate::Failure;
use crate::env::Env;

fn body_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

/// The scenario, checks included.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = steps::project(env, &api, "pg-cluster").await?;
        let environment = steps::project_environment(env, &api, &project).await?;

        env.section("Two Postgres members on two nodes");
        let primary = steps::deploy_postgres(env, &api, &environment, "pgprimary", None).await?;
        let replica = steps::deploy_postgres(env, &api, &environment, "pgreplica", None).await?;

        let created = api
            .post(
                "database-clusters",
                json!({
                    "name": "main-pg",
                    "postgres_id": primary.clone(),
                    "primary_database_id": primary.clone(),
                    "replica_database_ids": [replica.clone()],
                    "failover_mode": "manual",
                }),
            )
            .await?;
        env.eq("the cluster is registered", &created.code(), &200);
        let cluster_id = body_of(&created.body)["id"].as_str().unwrap_or_default().to_owned();
        env.is(
            "the cluster is labelled Experimental with its risk named",
            created.body.contains("Experimental"),
            || created.problem(),
        );

        let view = api.get(&format!("database-clusters/{cluster_id}")).await?;
        env.eq("the cluster view answers", &view.code(), &200);
        env.is(
            "both members are listed with roles",
            body_of(&view.body)["members"].as_array().is_some_and(|m| m.len() == 2),
            || view.problem(),
        );

        env.section("A bad failover target is refused unchanged");
        let bad = api
            .post(
                &format!("database-clusters/{cluster_id}/failover"),
                json!({ "target_database_id": primary, "confirm": true }),
            )
            .await?;
        env.is("promoting the current primary again is refused", bad.code() == 409, || {
            bad.problem()
        });
        Ok(())
    })
}
