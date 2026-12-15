//! A managed Postgres is backed up to the S3 server, its data is dropped,
//! and a restore brings it back.
//!
//! The S3 server is the harness's own, on loopback; the backup code only
//! ever speaks S3 to it.

use std::time::Duration;

use futures_util::future::BoxFuture;

use super::steps::{
    DATABASE_DEPLOY, DB_PASSWORD, READ_ROW, accepted, pg_ready, project, psql, s3_answers,
    write_row,
};
use crate::api::{ApiClient, CreateBackup, CreateDatabase, CreateDestination, DatabaseKind};
use crate::env::Env;
use crate::{E2eError, Failure};

/// The database's name, which is also its service's with `oxploy-` in front.
const NAME: &str = "pgbak";

/// The bucket the backup goes to on the S3 server.
const BUCKET: &str = "e2e-backup";

/// The identifier of the project's first environment.
async fn environment_of(api: &ApiClient, project: &str) -> Result<String, E2eError> {
    Ok(api.environments(project).await?.data.into_iter().next().map_or_default(|e| e.id))
}

/// Create and deploy the database, and wait until it takes connections.
async fn deploy_fresh(
    env: &mut Env,
    api: &ApiClient,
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

/// The scenario: back up, drop the data, restore, read back.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "backup").await?;
        let environment = env.need_id("environment id", environment_of(&api, &project).await)?;

        env.section("A database with data in it");
        let postgres = deploy_fresh(env, &api, &environment).await?;
        write_row(env, NAME).await?;
        let value = psql(env, NAME, READ_ROW).await?;
        env.eq("the row is in the database before the backup", value.stdout.trim_end(), "42");

        env.section("Backup to S3");
        let s3 = env.s3_url();
        let http = env.http();
        let up = env.wait_for(20, Duration::from_secs(2), || s3_answers(&http, &s3)).await;
        env.is("the S3 server answers", up, || {
            format!("nothing answered on {s3} within 40 seconds")
        });
        let _ = http.put(format!("{s3}/{BUCKET}")).timeout(Duration::from_secs(5)).send().await;
        let organization = api
            .list_projects()
            .await?
            .data
            .into_iter()
            .next()
            .map_or_default(|project| project.organization_id);
        let destination = env.need_id(
            "destination id",
            api.create_destination(&CreateDestination {
                name: "s3".to_owned(),
                access_key: "any".to_owned(),
                secret_access_key: "any".to_owned(),
                bucket: BUCKET.to_owned(),
                region: "us-east-1".to_owned(),
                endpoint: s3.clone(),
                organization_id: organization,
                ..CreateDestination::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        let response = api.test_destination(&destination).await?;
        env.eq("S3 destination test", &response.code(), &200);
        let backup = env.need_id(
            "backup id",
            api.create_backup(&CreateBackup {
                service_type: "postgres".to_owned(),
                service_id: postgres,
                database: Some("app".to_owned()),
                schedule: Some("0 3 * * *".to_owned()),
                retention: Some(3),
                destination_id: Some(destination),
                ..CreateBackup::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        let response = api.run_postgres_backup(&backup, Duration::from_secs(60)).await?;
        env.eq("manual backup is accepted", &response.code(), &200);
        // The file is listed from the S3 server, so one file there means the backup reached it.
        let listed = env
            .wait_for(20, Duration::from_secs(2), || async {
                api.backup_files(&backup).await.is_ok_and(|files| files.total == 1)
            })
            .await;
        let files = api.backup_files(&backup).await;
        env.is("the backup is on S3, listed as one file", listed, || match &files {
            Err(error) => format!("the answer was not a file list: {error}"),
            Ok(files) => format!("expected '1', got '{}'", files.total),
        });

        env.section("Drop the data, then restore");
        let _ = psql(env, NAME, "delete from keeps").await;
        let gone = psql(env, NAME, READ_ROW).await?;
        env.eq("the data is gone after it was dropped", gone.stdout.trim_end(), "");
        let response = api.restore_backup(&backup, DATABASE_DEPLOY).await?;
        accepted("restore", &response)?;
        // The restore loads the dump into the running database; that takes a moment.
        let back = env
            .wait_for(30, Duration::from_secs(3), || async {
                psql(env, NAME, READ_ROW).await.is_ok_and(|value| value.stdout.trim_end() == "42")
            })
            .await;
        let value = psql(env, NAME, READ_ROW).await.map_or_else(
            |_| String::from("<psql could not be run>"),
            |value| value.output().trim_end().to_owned(),
        );
        env.is("restore brings the data back", back, || {
            format!("the query answered '{value}' 90 seconds after the restore")
        });
        Ok(())
    })
}
