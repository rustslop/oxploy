//! A managed Postgres assigned to node B deploys, stops, starts and keeps
//! its data entirely on node B (P03.S03).

use std::time::Duration;

use futures_util::future::BoxFuture;

use super::steps::{self, DB_PASSWORD, READ_ROW, project};
use crate::Failure;
use crate::api::{CreateDatabase, DatabaseKind};
use crate::env::Env;
use crate::nodes::Node;

/// The database's name, which is also its container's.
const NAME: &str = "pgb";

/// The scenario: deploy on B, write, stop, start, read back - all on B.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        crate::docker::init_swarm(&node_b, server.address).await?;
        let project = project(env, &api, "two-node-db").await?;
        let environment = env.need_id(
            "environment id",
            async {
                Ok::<_, crate::E2eError>(
                    api.environments(&project)
                        .await?
                        .data
                        .into_iter()
                        .next()
                        .map_or_default(|e| e.id),
                )
            }
            .await,
        )?;

        env.section("Managed Postgres on node B");
        let postgres = steps::deploy_database(
            env,
            &api,
            DatabaseKind::Postgres,
            &CreateDatabase {
                name: NAME.to_owned(),
                app_name: NAME.to_owned(),
                database_name: Some("app".to_owned()),
                database_user: Some("app".to_owned()),
                database_password: DB_PASSWORD.to_owned(),
                environment_id: environment,
                server_id: Some(server.id.clone()),
                ..CreateDatabase::default()
            },
        )
        .await?;
        let ready = env
            .wait_for(40, Duration::from_secs(3), || steps::pg_ready_on(env, Node::B, NAME))
            .await;
        env.is("the database on node B takes a connection and answers a query", ready, || {
            String::from("psql on node B did not answer 'select 1' within 2 minutes")
        });
        env.assert_only_on(NAME, Node::B).await?;
        steps::write_row_on(env, Node::B, NAME).await?;

        env.section("Stop and start on node B");
        let stopped = api.post(&format!("postgres/{postgres}/stop"), serde_json::json!({})).await?;
        env.is(
            "stopping the database on node B is accepted",
            matches!(stopped.code(), 200 | 202),
            || stopped.problem(),
        );
        let down = env
            .wait_for(20, Duration::from_secs(2), || async {
                !steps::pg_ready_on(env, Node::B, NAME).await
            })
            .await;
        env.is("the database on node B stops answering", down, || {
            String::from("it still answered psql after the stop")
        });
        let placed = env.where_is(NAME).await?;
        env.is(
            "nothing of the database is on node A while it is stopped",
            placed.on(Node::A).is_empty(),
            || placed.describe(),
        );
        let started =
            api.post(&format!("postgres/{postgres}/start"), serde_json::json!({})).await?;
        env.is(
            "starting the database on node B is accepted",
            matches!(started.code(), 200 | 202),
            || started.problem(),
        );
        let ready = env
            .wait_for(40, Duration::from_secs(3), || steps::pg_ready_on(env, Node::B, NAME))
            .await;
        env.is("the database on node B answers again after start", ready, || {
            String::from("psql on node B did not answer after the start")
        });
        let value = steps::psql_on(env, Node::B, NAME, READ_ROW).await?;
        env.eq("the row written before the stop is there after it", value.stdout.trim_end(), "42");
        env.assert_only_on(NAME, Node::B).await?;
        Ok(())
    })
}
