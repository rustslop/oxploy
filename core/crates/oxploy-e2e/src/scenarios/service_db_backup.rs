//! A database inside a service (P06.S05): detection offers a backup with
//! the generated credentials, the manual run dumps it to S3, and a restore
//!
//! brings the dropped data back — on a randomized stack too.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{READ_ROW, WRITE_ROW, compose_environment, env_value, project};
use crate::Failure;
use crate::api::CreateDestination;
use crate::env::Env;

/// The bucket the backup goes to on the harness S3 server.
const BUCKET: &str = "e2e-svcdb";

/// `psql` inside the service's Postgres, as its user.
async fn svc_psql(env: &Env, needle: &str, password: &str, sql: &str) -> Result<String, Failure> {
    let result = env
        .exec_in(
            needle,
            &[format!("PGPASSWORD={password}")],
            &["psql", "-h", "127.0.0.1", "-U", "app", "-d", "app", "-Atc", sql],
        )
        .await?;
    Ok(if result.succeeded() { result.stdout.trim_end().to_owned() } else { String::new() })
}

/// The scenario: detect, back up, drop, restore.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "svcdb").await?;
        env.section("A Postgres service with a generated password");
        let file = "services:\n  postgres:\n    image: postgres:16-alpine\n    environment:\n      - POSTGRES_PASSWORD=$SERVICE_PASSWORD_POSTGRES\n      - POSTGRES_USER=app\n      - POSTGRES_DB=app\n    volumes:\n      - pgdata:/var/lib/postgresql/data\nvolumes:\n  pgdata:\n";
        let deployed = api
            .post(
                "compose/templates/deploy",
                json!({
                    "name": "svcdbpg", "project_id": project, "compose_content": file,
                }),
            )
            .await?;
        env.is("the template deploy is accepted", matches!(deployed.code(), 200 | 202), || {
            deployed.problem()
        });
        let deployed_json: Value = deployed.decode()?;
        let id = env.need(
            "compose id",
            deployed_json.get("composeId").and_then(Value::as_str).map(str::to_owned),
        )?;
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &id, 120).await?;
        env.eq("the Postgres service deploys", status.as_str(), "done");
        let environment = compose_environment(&api, &id).await?;
        let password = env_value(&environment, "SERVICE_PASSWORD_POSTGRES").unwrap_or_default();
        env.is("the password was generated", !password.is_empty(), || {
            "no SERVICE_PASSWORD_POSTGRES row".to_owned()
        });
        let ready = env
            .wait_for(40, Duration::from_secs(3), || async {
                svc_psql(env, "svcdbpg-postgres", &password, "select 1")
                    .await
                    .is_ok_and(|out| out.trim() == "1")
            })
            .await;
        env.is("the service answers with the generated password", ready, || {
            "psql never answered select 1".to_owned()
        });
        let _ = svc_psql(env, "svcdbpg-postgres", &password, WRITE_ROW).await;
        env.eq(
            "a row is written",
            svc_psql(env, "svcdbpg-postgres", &password, READ_ROW).await?.as_str(),
            "42",
        );

        env.section("Detection");
        let detected: Value = api.get(&format!("compose/{id}/databases")).await?.decode()?;
        let entry = detected
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["service"] == json!("postgres")))
            .cloned()
            .unwrap_or(Value::Null);
        env.is(
            "the Postgres service is listed as a database",
            entry["engine"] == json!("postgres") && entry["database"] == json!("app"),
            || format!("databases were {detected}"),
        );
        env.is(
            "its generated password is known",
            entry["password_known"].as_bool() == Some(true),
            || format!("entry was {entry}"),
        );

        env.section("Backup to S3");
        let s3 = env.s3_url();
        let http = env.http();
        let _ = http.put(format!("{s3}/{BUCKET}")).timeout(Duration::from_secs(5)).send().await;
        let organization = api
            .list_projects()
            .await?
            .data
            .into_iter()
            .next()
            .map_or_default(|p| p.organization_id);
        let destination = env.need_id(
            "destination id",
            api.create_destination(&CreateDestination {
                name: "s3".to_owned(),
                access_key: "any".to_owned(),
                secret_access_key: "any".to_owned(),
                bucket: BUCKET.to_owned(),
                region: "us-east-1".to_owned(),
                endpoint: s3,
                organization_id: organization,

                provider: None,
            })
            .await
            .map(|answer| answer.id),
        )?;
        let scheduled = api
            .post(
                &format!("compose/{id}/databases/postgres/backup"),
                json!({ "destination_id": destination }),
            )
            .await?;
        env.is("the scheduled backup is made", matches!(scheduled.code(), 200 | 201), || {
            scheduled.problem()
        });
        let scheduled_json: Value = scheduled.decode()?;
        let backup_id = env.need(
            "backup id",
            scheduled_json
                .get("backup")
                .and_then(|b| b.get("id"))
                .and_then(Value::as_str)
                .map(str::to_owned),
        )?;
        let manual =
            api.post(&format!("backups/{backup_id}/manual/service-database"), json!({})).await?;
        env.is("the manual run is accepted", matches!(manual.code(), 200 | 202), || {
            manual.problem()
        });
        let dumped = env
            .wait_for(30, Duration::from_secs(3), || async {
                api.backup_files(&backup_id).await.is_ok_and(|files| files.total >= 1)
            })
            .await;
        env.is("the dump is on S3", dumped, || "no file listed for the backup".to_owned());

        env.section("Drop and restore");
        let _ = svc_psql(env, "svcdbpg-postgres", &password, "delete from keeps").await;
        env.eq(
            "the data is gone",
            svc_psql(env, "svcdbpg-postgres", &password, READ_ROW).await?.as_str(),
            "",
        );
        let restore = api.post(&format!("backups/{backup_id}/restore"), json!({})).await?;
        env.is("the restore is accepted", matches!(restore.code(), 200 | 202), || {
            restore.problem()
        });
        let back = env
            .wait_for(40, Duration::from_secs(3), || async {
                svc_psql(env, "svcdbpg-postgres", &password, READ_ROW)
                    .await
                    .is_ok_and(|out| out.trim() == "42")
            })
            .await;
        env.is("the restore brings the data back", back, || "the row did not come back".to_owned());

        env.section("On a randomized stack");
        let patched = api.patch(&format!("compose/{id}"), json!({ "randomize": true })).await?;
        env.is("randomize is set", matches!(patched.code(), 200 | 202), || patched.problem());
        let redeploy = api.post(&format!("compose/{id}/redeploy"), json!({})).await?;
        env.is("the randomized redeploy is accepted", matches!(redeploy.code(), 200 | 202), || {
            redeploy.problem()
        });
        let status = env.wait_deploy(crate::api::DeploymentKind::Compose, &id, 120).await?;
        env.eq("the randomized stack deploys", status.as_str(), "done");
        let manual =
            api.post(&format!("backups/{backup_id}/manual/service-database"), json!({})).await?;
        env.is(
            "the manual run on the randomized stack is accepted",
            matches!(manual.code(), 200 | 202),
            || manual.problem(),
        );
        let dumped = env
            .wait_for(30, Duration::from_secs(3), || async {
                api.backup_files(&backup_id).await.is_ok_and(|files| files.total >= 2)
            })
            .await;
        env.is("a second dump lands on S3 from the randomized stack", dumped, || {
            "no second file listed".to_owned()
        });
        Ok(())
    })
}
