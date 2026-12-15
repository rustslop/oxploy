//! A PostgreSQL major version upgrade with a forced backup first (DBS-031, P07.S07).
//!
//! A database on PostgreSQL 15 is upgraded to 16 through `POST /postgres/{id}/major-upgrade`:
//! the job dumps it, tars its data directory, starts 16 fresh on the wiped directory and
//! restores the dump, so its row is still there on the new major. An upgrade to a major that
//! does not exist fails before anything is touched, and the database is still on 15 with its
//! row. A plain deploy of the 16 image against the 15 data directory is refused by name, and
//! the upgrade route is the repair that then takes it to 16.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::json;

use super::steps::{
    DB_PASSWORD, accepted, delete_database, deploy_database, project, project_environment,
    wait_database_done, wait_database_redeployed,
};
use crate::Failure;
use crate::api::{ApiClient, CreateDatabase, DatabaseKind};
use crate::env::Env;

/// A PostgreSQL database as this scenario creates it, on `image`.
fn request(name: &str, environment: &str, image: &str) -> CreateDatabase {
    CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        database_name: Some("app".to_owned()),
        database_user: Some("app".to_owned()),
        docker_image: Some(image.to_owned()),
        ..CreateDatabase::default()
    }
}

/// `statement` in `name` as `app`, its answer trimmed.
async fn psql(env: &Env, name: &str, statement: &str) -> Result<String, String> {
    let result = env
        .exec_in(
            name,
            &[format!("PGPASSWORD={DB_PASSWORD}")],
            &["psql", "-h", "127.0.0.1", "-U", "app", "-d", "app", "-X", "-Atc", statement],
        )
        .await
        .map_err(|error| error.message)?;
    if result.succeeded() { Ok(result.stdout.trim().to_owned()) } else { Err(result.output()) }
}

/// Wait until job `job_id` ends, as its status reads.
async fn wait_job(api: &ApiClient, job_id: &str) -> String {
    let mut status = String::from("timeout");
    for _ in 0..200 {
        if let Ok(seen) = api.task_status(job_id).await {
            status.clone_from(&seen);
            if matches!(seen.as_str(), "done" | "failed" | "cancelled") {
                break;
            }
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    status
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "db-major-upgrade").await?;
        let environment = project_environment(env, &api, &project).await?;
        env.section("postgres: 15 to 16");
        let name = "upgrade-postgres";
        let id = deploy_database(
            env,
            &api,
            DatabaseKind::Postgres,
            &request(name, &environment, "postgres:15-alpine"),
        )
        .await?;
        let done = wait_database_done(env, &api, DatabaseKind::Postgres, &id).await;
        env.is("the 15 deploy ends done", done, || String::from("it did not end done"));
        let version = psql(env, name, "SHOW server_version").await;
        env.is(
            "it is PostgreSQL 15",
            version.as_deref().is_ok_and(|v| v.starts_with("15.")),
            || format!("it was {version:?}"),
        );
        let written =
            psql(env, name, "create table keeps(x int); insert into keeps values (42)").await;
        env.is("a row is written", written.is_ok(), || written.clone().err().unwrap_or_default());

        // A major that does not exist fails before anything is touched.
        let response = api
            .post(&format!("postgres/{id}/major-upgrade"), json!({"target_major": "99"}))
            .await?;
        accepted("the upgrade to 99 is queued", &response)?;
        let job_id = response
            .decode::<serde_json::Value>()
            .ok()
            .and_then(|body| {
                body.get("job_id").and_then(serde_json::Value::as_str).map(str::to_owned)
            })
            .unwrap_or_default();
        let ended = wait_job(&api, &job_id).await;
        env.eq("the upgrade to 99 ends failed", &ended, &"failed".to_owned());
        let still = psql(env, name, "select x from keeps").await;
        env.is("the row is still there on 15", still.as_deref() == Ok("42"), || {
            format!("it was {still:?}")
        });

        // The mismatch is named by a plain deploy of the 16 image, and the upgrade repairs it.
        let response = api
            .update_database(
                DatabaseKind::Postgres,
                &id,
                json!({"docker_image": "postgres:16-alpine", "redeploy": true}),
            )
            .await?;
        accepted("the image update with a redeploy", &response)?;
        let refused = env
            .wait_for(100, Duration::from_secs(3), || async {
                api.database_status(DatabaseKind::Postgres, &id)
                    .await
                    .is_ok_and(|status| status == "error")
            })
            .await;
        env.is("a plain deploy of 16 against 15 data ends error", refused, || {
            String::from("it did not end error within ten minutes")
        });

        // The upgrade itself: dump, backup, wipe, fresh 16, restore.
        let response = api
            .post(&format!("postgres/{id}/major-upgrade"), json!({"target_major": "16"}))
            .await?;
        accepted("the upgrade to 16 is queued", &response)?;
        let job_id = response
            .decode::<serde_json::Value>()
            .ok()
            .and_then(|body| {
                body.get("job_id").and_then(serde_json::Value::as_str).map(str::to_owned)
            })
            .unwrap_or_default();
        let ended = wait_job(&api, &job_id).await;
        env.eq("the upgrade job ends done", &ended, &"done".to_owned());
        let done = wait_database_done(env, &api, DatabaseKind::Postgres, &id).await;
        env.is("the database reads done on 16", done, || String::from("it did not end done"));
        let version = psql(env, name, "SHOW server_version").await;
        env.is(
            "it is PostgreSQL 16 now",
            version.as_deref().is_ok_and(|v| v.starts_with("16.")),
            || format!("it was {version:?}"),
        );
        let kept = psql(env, name, "select x from keeps").await;
        env.is("the row survived the upgrade", kept.as_deref() == Ok("42"), || {
            format!("it was {kept:?}")
        });

        // And it redeploys plainly on the new major.
        let response =
            api.rebuild_database(DatabaseKind::Postgres, &id, Duration::from_mins(15)).await?;
        accepted("the redeploy on 16", &response)?;
        let done = wait_database_redeployed(env, &api, DatabaseKind::Postgres, &id).await;
        env.is("the redeploy on 16 ends done", done, || String::from("it did not end done"));
        let kept = psql(env, name, "select x from keeps").await;
        env.is("the row is there after the redeploy on 16", kept.as_deref() == Ok("42"), || {
            format!("it was {kept:?}")
        });

        delete_database(env, &api, DatabaseKind::Postgres, &id, name).await
    })
}
