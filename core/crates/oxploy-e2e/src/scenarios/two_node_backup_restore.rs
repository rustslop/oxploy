//! A managed Postgres on node B is backed up to S3, its data dropped, and a
//! restore brings it back - the dump streaming from node B (P03.S03).

use std::time::Duration;

use futures_util::future::BoxFuture;

use super::steps::{self, DATABASE_DEPLOY, DB_PASSWORD, READ_ROW, project, s3_answers};
use crate::E2eError;
use crate::Failure;
use crate::api::{ApiClient, CreateBackup, CreateDatabase, CreateDestination, DatabaseKind};
use crate::env::Env;
use crate::nodes::Node;

/// The database's name, which is also its container's.
const NAME: &str = "pgbakb";

/// The bucket the backup goes to on the S3 server.
const BUCKET: &str = "e2e-backup-b";

/// The identifier of the project's first environment.
async fn environment_of(api: &ApiClient, project: &str) -> Result<String, E2eError> {
    Ok(api.environments(project).await?.data.into_iter().next().map_or_default(|e| e.id))
}

/// The scenario: back up on B, drop the data, restore, read back - all on B.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let server = env.need("remote server id", env.remote_server())?;
        let node_b = env.node(Node::B)?.clone();
        crate::docker::init_swarm(&node_b, server.address).await?;
        let project = project(env, &api, "two-node-backup").await?;
        let environment = env.need_id("environment id", environment_of(&api, &project).await)?;

        env.section("A database on node B with data in it");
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
        let value = steps::psql_on(env, Node::B, NAME, READ_ROW).await?;
        env.eq("the row is in the database before the backup", value.stdout.trim_end(), "42");

        env.section("Backup to S3 from node B");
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

                provider: None,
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
                service_id: postgres.clone(),
                database: Some("app".to_owned()),
                schedule: Some("0 3 * * *".to_owned()),
                retention: Some(3),
                destination_id: Some(destination),

                wal_archiving: None,
                replica_destination_id: None,
                service_name: None,
                compression_cpu_percentage: None,
                include_encryption_key: None,
            })
            .await
            .map(|answer| answer.id),
        )?;
        let response = api.run_postgres_backup(&backup, Duration::from_secs(120)).await?;
        env.eq("manual backup is accepted", &response.code(), &200);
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
        env.assert_only_on(NAME, Node::B).await?;

        env.section("Drop the data, then restore on node B");
        let _ = steps::psql_on(env, Node::B, NAME, "delete from keeps").await;
        let gone = steps::psql_on(env, Node::B, NAME, READ_ROW).await?;
        env.eq("the data is gone after it was dropped", gone.stdout.trim_end(), "");
        let response = api.restore_backup(&backup, DATABASE_DEPLOY).await?;
        steps::accepted("restore", &response)?;
        let back = env
            .wait_for(30, Duration::from_secs(3), || async {
                steps::psql_on(env, Node::B, NAME, READ_ROW)
                    .await
                    .is_ok_and(|value| value.stdout.trim_end() == "42")
            })
            .await;
        let value = steps::psql_on(env, Node::B, NAME, READ_ROW).await.map_or_else(
            |_| String::from("<psql could not be run>"),
            |value| value.output().trim_end().to_owned(),
        );
        env.is("restore brings the data back on node B", back, || {
            format!("the query answered '{value}' 90 seconds after the restore")
        });
        env.assert_only_on(NAME, Node::B).await?;
        Ok(())
    })
}
