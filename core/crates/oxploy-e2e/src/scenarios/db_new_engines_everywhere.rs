//! The new engines in transfers, mounts and dependency edges (P07.S08, P07.S11).
//!
//! A ClickHouse database clones with its volume data and mounts a file its deploy writes.
//! A Valkey database clones with its volume data, and an application with an edge to it
//! (`depends_on_type` `valkey`) is deployed once the Valkey deploy that queued it is healthy.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{
    DB_PASSWORD, WHOAMI, accepted, delete_database, deploy_database, image_app, project,
    project_environment, wait_database_done, wait_database_redeployed,
};
use crate::Failure;
use crate::api::{ApiClient, CreateDatabase, DatabaseKind, DeploymentKind};
use crate::env::Env;

/// The app name a clone is given, and the row its clone response names.
struct Cloned {
    /// Its identifier.
    id: String,
    /// Its container name.
    app_name: String,
}

/// Clone `id` of `kind` with its volume data, and wait for the transfer job and the clone's
/// own deploy to end. Returns the clone.
async fn clone_with_data(
    env: &mut Env,
    api: &ApiClient,
    kind: DatabaseKind,
    id: &str,
    clone_name: &str,
) -> Result<Cloned, Failure> {
    let response = api
        .post(
            &format!("{}/{id}/clone", kind.as_str()),
            json!({ "name": clone_name, "app_name": clone_name, "copy_volume_data": true }),
        )
        .await?;
    accepted(&format!("the {} clone", kind.as_str()), &response)?;
    let body: Value = response.decode().unwrap_or_default();
    let cloned = Cloned {
        id: body["id"].as_str().unwrap_or_default().to_owned(),
        app_name: body["app_name"].as_str().unwrap_or_default().to_owned(),
    };
    env.is(
        &format!("{}: the clone response names its row", kind.as_str()),
        !cloned.id.is_empty(),
        || format!("it was {body}"),
    );
    if let Some(job_id) = body["job_id"].as_str() {
        let mut status = String::from("timeout");
        for _ in 0..100 {
            if let Ok(seen) = api.task_status(job_id).await {
                status.clone_from(&seen);
                if seen == "done" {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        env.eq(
            &format!("{}: the clone transfer job ends done", kind.as_str()),
            &status,
            &"done".to_owned(),
        );
        if status != "done" {
            let detail = api
                .get(&format!("tasks/{job_id}"))
                .await
                .ok()
                .and_then(|response| response.decode::<Value>().ok());
            env.is(&format!("{}: diagnostic clone task", kind.as_str()), detail.is_none(), || {
                format!("{detail:?}")
            });
        }
    }
    // A clone is made idle with its copied volumes: deploying it is its own step, as for every
    // other kind, so queue that deploy here and wait for it.
    let response = api.deploy_database(kind, &cloned.id, Duration::from_mins(15)).await?;
    accepted(&format!("the {} clone deploy", kind.as_str()), &response)?;
    let done = wait_database_done(env, api, kind, &cloned.id).await;
    env.is(&format!("{}: the clone deploy ends done", kind.as_str()), done, || {
        String::from("the clone did not end done after its transfer")
    });
    Ok(cloned)
}

/// One ClickHouse statement in `name` as `app`, its answer trimmed.
async fn ch_query(env: &Env, name: &str, statement: &str) -> Result<String, String> {
    let argv = [
        "clickhouse-client".to_owned(),
        "--user".to_owned(),
        "app".to_owned(),
        "--password".to_owned(),
        DB_PASSWORD.to_owned(),
        "--database".to_owned(),
        "app".to_owned(),
        "--query".to_owned(),
        statement.to_owned(),
    ];
    let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
    let result = env.exec_in(name, &[], &cmd).await.map_err(|error| error.message)?;
    if result.succeeded() { Ok(result.stdout.trim().to_owned()) } else { Err(result.output()) }
}

/// Run `statement` statement by statement (the client takes one query each).
async fn ch_write(env: &Env, name: &str, statements: &str) -> Result<(), String> {
    for part in statements.split(';') {
        let part = part.trim();
        if !part.is_empty() {
            ch_query(env, name, part).await?;
        }
    }
    Ok(())
}

/// ClickHouse: a clone with its data, and a file mount its deploy writes (P07.S08).
async fn clickhouse_everywhere(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
) -> Result<(), Failure> {
    env.section("clickhouse: clone with volume data, and a mount");
    let name = "everywhere-clickhouse";
    let request = CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_name: Some("app".to_owned()),
        database_user: Some("app".to_owned()),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        ..CreateDatabase::default()
    };
    let id = deploy_database(env, api, DatabaseKind::Clickhouse, &request).await?;
    let done = wait_database_done(env, api, DatabaseKind::Clickhouse, &id).await;
    env.is("the clickhouse deploy ends done", done, || String::from("it did not end done"));
    let written = ch_write(
        env,
        name,
        "drop table if exists keeps; create table keeps (x Int32) engine = MergeTree order by x; insert into keeps values (42)",
    )
    .await;
    env.is("a row is written", written.is_ok(), || written.clone().err().unwrap_or_default());

    // A file mount on the database, written by its next deploy.
    let mount = api
        .post(
            "mounts",
            json!({
                "mount_type": "file",
                "service_type": "engine_database",
                "engine_database_id": id,
                "mount_path": "/tmp/oxploy-mount.txt",
                "file_path": "note.txt",
                "content": "mounted-by-oxploy",
            }),
        )
        .await?;
    env.eq("the file mount is created", &mount.code(), &200);
    let response =
        api.rebuild_database(DatabaseKind::Clickhouse, &id, Duration::from_mins(15)).await?;
    accepted("the clickhouse redeploy", &response)?;
    // Its row already reads `done` from the first deploy until this one starts.
    let done = wait_database_redeployed(env, api, DatabaseKind::Clickhouse, &id).await;
    env.is("the redeploy ends done", done, || String::from("it did not end done"));
    let mounted =
        env.exec_in(name, &[], &["cat", "/tmp/oxploy-mount.txt"]).await.unwrap_or_default();
    env.eq("the deploy mounted the file", &mounted.stdout.trim(), &"mounted-by-oxploy");
    if mounted.stdout.trim() != "mounted-by-oxploy" {
        let listed = env
            .exec_in(
                name,
                &[],
                &["sh", "-c", "ls -la /tmp/ 2>&1 | head -20; stat /tmp/oxploy-mount.txt 2>&1"],
            )
            .await
            .unwrap_or_default();
        env.is("the mount target (diagnostic)", false, || listed.output());
    }

    let cloned =
        clone_with_data(env, api, DatabaseKind::Clickhouse, &id, "everywhere-clickhouse-clone")
            .await?;
    let kept = ch_query(env, &cloned.app_name, "select x from keeps").await;
    env.is("the clone serves the source's row", kept.as_deref() == Ok("42"), || {
        format!("it was {kept:?}")
    });
    delete_database(env, api, DatabaseKind::Clickhouse, &cloned.id, &cloned.app_name).await?;
    delete_database(env, api, DatabaseKind::Clickhouse, &id, name).await
}

/// Valkey: a clone with its keys, and an application redeployed through its edge (P07.S11).
async fn valkey_everywhere(
    env: &mut Env,
    api: &ApiClient,
    project_id: &str,
    environment: &str,
) -> Result<(), Failure> {
    env.section("valkey: clone with volume data, and a dependent application");
    let name = "everywhere-valkey";
    let request = CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_password: DB_PASSWORD.to_owned(),
        database_user: Some("app".to_owned()),
        environment_id: environment.to_owned(),
        ..CreateDatabase::default()
    };
    let id = deploy_database(env, api, DatabaseKind::Valkey, &request).await?;
    let done = wait_database_done(env, api, DatabaseKind::Valkey, &id).await;
    env.is("the valkey deploy ends done", done, || String::from("it did not end done"));
    let auth = vec![format!("REDISCLI_AUTH={DB_PASSWORD}")];
    let set =
        env.exec_in(name, &auth, &["valkey-cli", "set", "keeps", "42"]).await.unwrap_or_default();
    env.is("a key is written", set.succeeded(), || set.output());
    // The volume copy that follows reads files, so save the key to the volume first: a key
    // only in memory would not be in what the clone copies.
    let saved =
        env.exec_in(name, &auth, &["valkey-cli", "SAVE"]).await.unwrap_or_default();
    env.is("the key is saved", saved.succeeded(), || saved.output());

    // An application that depends on this Valkey, made before the clone's deploy.
    let app = image_app(env, api, project_id, "everywhere-app", WHOAMI).await?;
    let edge = api
        .post(
            &format!("projects/{project_id}/dependencies"),
            json!({
                "service_type": "application",
                "service_id": app.id,
                "depends_on_type": "valkey",
                "depends_on_id": id,
            }),
        )
        .await?;
    env.is("the dependency edge is added", (200..300).contains(&edge.code()), || edge.problem());

    let cloned =
        clone_with_data(env, api, DatabaseKind::Valkey, &id, "everywhere-valkey-clone").await?;
    let kept = env
        .exec_in(&cloned.app_name, &auth, &["valkey-cli", "get", "keeps"])
        .await
        .unwrap_or_default();
    env.eq("the clone answers with the source's keys", &kept.stdout.trim(), &"42");
    delete_database(env, api, DatabaseKind::Valkey, &cloned.id, &cloned.app_name).await?;

    // Deploying the Valkey again queues the dependent application once it is healthy.
    let response = api.deploy_database(DatabaseKind::Valkey, &id, Duration::from_mins(15)).await?;
    accepted("the valkey deploy the edge hangs on", &response)?;
    let done = wait_database_done(env, api, DatabaseKind::Valkey, &id).await;
    env.is("that valkey deploy ends done", done, || String::from("it did not end done"));
    let ended = env.wait_deploy(DeploymentKind::Application, &app.id, 100).await?;
    env.eq("the dependent application is deployed after it", &ended, &"done".to_owned());
    delete_database(env, api, DatabaseKind::Valkey, &id, name).await
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "db-new-engines-everywhere").await?;
        let environment = project_environment(env, &api, &project).await?;
        if let Err(failure) = clickhouse_everywhere(env, &api, &environment).await {
            env.fail("clickhouse everywhere", &failure.message);
        }
        if let Err(failure) = valkey_everywhere(env, &api, &project, &environment).await {
            env.fail("valkey everywhere", &failure.message);
        }
        Ok(())
    })
}
