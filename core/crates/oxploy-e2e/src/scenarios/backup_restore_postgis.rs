//! Restoring a PostGIS backup (P08.S11, BAK-030): a PostGIS dump restores
//! through the ordinary backup routes into an empty database of the same
//! major version, and the rows of its tables come back.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    DB_PASSWORD, READ_ROW, accepted, deploy_engine, environment_of, pg_ready, project, psql,
    s3_destination, wait_deployment, write_row,
};
use crate::Failure;
use crate::api::CreateBackup;
use crate::env::Env;

/// The database's name.
const NAME: &str = "pgis";

/// The bucket the backup goes to on the S3 server.
const BUCKET: &str = "e2e-postgis";

/// The scenario: deploy PostGIS, back it up, drop the data, restore it.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "postgis").await?;
        let environment = environment_of(&api, &project).await?;
        env.section("A PostGIS database with a row in it");
        let id = deploy_engine(
            &api,
            "postgis",
            json!({
                "name": NAME, "app_name": NAME,
                "database_name": "app", "database_user": "app",
                "database_password": DB_PASSWORD, "environment_id": environment,
            }),
        )
        .await?;
        let ready = env.wait_for(120, Duration::from_secs(3), || pg_ready(env, NAME)).await;
        let exit = env.container_exit(NAME).await;
        env.is("PostGIS takes a connection and answers a query", ready, || {
            format!("psql did not answer 'select 1' within 6 minutes; the container was {exit:?}")
        });
        write_row(env, NAME).await?;

        env.section("Back up and restore");
        let destination = s3_destination(env, &api, "s3", BUCKET, None).await?;
        let backup = env.need_id(
            "backup id",
            api.create_backup(&CreateBackup {
                service_type: "postgis".to_owned(),
                service_id: id,
                database: Some("app".to_owned()),
                schedule: Some("0 3 * * *".to_owned()),
                retention: Some(3),
                destination_id: Some(destination),
                ..CreateBackup::default()
            })
            .await
            .map(|answer| answer.id),
        )?;
        let response = api.post(&format!("backups/{backup}/manual/postgis"), json!({})).await?;
        env.is("the backup is accepted", matches!(response.code(), 200 | 202), || {
            response.problem()
        });
        let listed = env
            .wait_for(30, Duration::from_secs(3), || async {
                api.backup_files(&backup).await.is_ok_and(|f| f.total == 1)
            })
            .await;
        env.is("the dump reached S3", listed, || String::from("no file was listed"));

        let plan = api
            .get(&format!("backups/{backup}/restore-plan"))
            .await?
            .decode::<serde_json::Value>()?;
        env.is("the plan can run", plan["can_restore"].as_bool() == Some(true), || {
            format!("can_restore was {}", plan["can_restore"])
        });
        env.is("the plan is of a PostGIS database", plan["database_type"] == "postgres", || {
            format!("database_type was {}", plan["database_type"])
        });

        let _ = psql(env, NAME, "delete from keeps").await;
        let gone = psql(env, NAME, READ_ROW).await?;
        env.eq("the data is gone after it was dropped", gone.stdout.trim_end(), "");
        let response = api.post(&format!("backups/{backup}/restore-with-logs"), json!({})).await?;
        accepted("restore", &response)?;
        let deployment = response.decode::<serde_json::Value>()?["deployment_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let status = wait_deployment(&api, &deployment).await;
        env.eq("the restore ends well", status.as_str(), "done");
        let back = env
            .wait_for(20, Duration::from_secs(3), || async {
                psql(env, NAME, READ_ROW).await.is_ok_and(|v| v.stdout.trim_end() == "42")
            })
            .await;
        env.is("the rows of its tables come back", back, || {
            String::from("the row did not come back")
        });
        Ok(())
    })
}
