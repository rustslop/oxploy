//! A managed Postgres: what was written to it is still there after it is
//! redeployed.

use std::time::Duration;

use futures_util::future::BoxFuture;

use super::steps::{DATABASE_DEPLOY, DB_PASSWORD, READ_ROW, pg_ready, project, psql, write_row};
use crate::E2eError;
use crate::Failure;
use crate::api::{CreateDatabase, DatabaseKind};
use crate::env::Env;

/// The database's name, which is also its service's with `oxploy-` in front.
const NAME: &str = "pgkeep";

/// Create and deploy the database, and wait until it takes connections.
async fn deploy_fresh(
    env: &mut Env,
    api: &crate::api::ApiClient,
    environment: &str,
) -> Result<String, Failure> {
    let id = env.need_id(
        "postgres id",
        api.create_database(
            DatabaseKind::Postgres,
            &CreateDatabase {
                name: NAME.to_owned(),
                app_name: NAME.to_owned(),
                database_name: Some("app".to_owned()),
                database_user: Some("app".to_owned()),
                database_password: DB_PASSWORD.to_owned(),
                environment_id: environment.to_owned(),
                ..CreateDatabase::default()
            },
        )
        .await
        .map(|answer| answer.id),
    )?;
    let response = api.deploy_database(DatabaseKind::Postgres, &id, DATABASE_DEPLOY).await?;
    // A database deploy is long work: 202 with the job, not 200.
    env.is("managed Postgres deploys", matches!(response.code(), 200 | 202), || response.problem());
    // The database takes a while to be really up the first time.
    let ready = env.wait_for(40, Duration::from_secs(3), || pg_ready(env, NAME)).await;
    env.is("the database takes a connection and answers a query", ready, || {
        String::from("psql did not answer 'select 1' within 2 minutes")
    });
    Ok(id)
}

/// Wait until the database runs in a container other than `before` and takes connections.
async fn replaced_and_ready(env: &Env, before: Option<String>) -> bool {
    let new = env.container(NAME).await.ok().flatten();
    new.is_some() && new != before && pg_ready(env, NAME).await
}

/// The scenario: write, redeploy, read back.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "postgres").await?;
        let environment = env.need_id(
            "environment id",
            async {
                Ok::<_, E2eError>(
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

        env.section("Managed Postgres");
        let postgres = deploy_fresh(env, &api, &environment).await?;
        write_row(env, NAME).await?;
        let before = psql(env, NAME, READ_ROW).await?;
        env.eq("the row is in the database before the redeploy", before.stdout.trim_end(), "42");

        env.section("Redeploy");
        // The container that holds the data now; the redeploy replaces it.
        let old_container = env.container(NAME).await?;
        let response = api.rebuild_postgres(&postgres, DATABASE_DEPLOY).await?;
        // A database redeploy is long work: 202 with the job, not 200.
        env.is("redeploy is accepted", matches!(response.code(), 200 | 202), || response.problem());
        let ready = env
            .wait_for(40, Duration::from_secs(3), || replaced_and_ready(env, old_container.clone()))
            .await;
        env.is(
            "the database runs in a new container after the redeploy and takes connections",
            ready,
            || {
                String::from(
                    "no new container of the database answered pg_isready within 2 minutes",
                )
            },
        );
        let after = psql(env, NAME, READ_ROW).await?;
        env.eq("data written before a redeploy is there after it", after.stdout.trim_end(), "42");
        Ok(())
    })
}
