//! The engines P07.S06 added, on the shared path: Valkey, PostGIS, TimescaleDB and RustFS.
//!
//! Each starts with enforced credentials and keeps its data across a rebuild. A PostGIS dump
//! taken from one database comes back through `import` into a new one. RustFS is spoken to
//! as S3: without credentials it refuses, with them a bucket and an object round-trip across
//! a rebuild and a secret-key change. Cassandra and ScyllaDB (DBS-028) are not here: no
//! image of either reads a password from its environment, so neither is started yet.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{
    DB_PASSWORD, accepted, delete_database, deploy_database, project, project_environment,
    wait_database_done, wait_database_redeployed,
};
use crate::Failure;
use crate::api::{ApiClient, CreateDatabase, DatabaseKind};
use crate::env::Env;

/// A database of `kind` as this scenario creates it.
fn request(kind: DatabaseKind, name: &str, environment: &str) -> CreateDatabase {
    let mut request = CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        ..CreateDatabase::default()
    };
    match kind {
        DatabaseKind::Postgis | DatabaseKind::Timescaledb => {
            request.database_name = Some("app".to_owned());
            request.database_user = Some("app".to_owned());
        }
        DatabaseKind::Rustfs => {
            request.database_user = Some("extraapp".to_owned());
        }
        // A Valkey row has a user its create asks for, though its image takes none.
        DatabaseKind::Valkey => {
            request.database_user = Some("app".to_owned());
        }
        _ => {}
    }
    request
}

/// `statement` in the PostgreSQL-family `name` as `app`, its answer trimmed.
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

/// Wait until job `job_id` ends.
async fn wait_job(api: &ApiClient, job_id: &str) -> String {
    let mut status = String::from("timeout");
    for _ in 0..100 {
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

/// Valkey: enforced credentials, data across a rebuild, a password change that applies.
async fn valkey(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("valkey");
    let name = "extra-valkey";
    let id = deploy_database(
        env,
        api,
        DatabaseKind::Valkey,
        &request(DatabaseKind::Valkey, name, environment),
    )
    .await?;
    let done = wait_database_done(env, api, DatabaseKind::Valkey, &id).await;
    env.is("the valkey deploy ends done", done, || String::from("it did not end done"));
    let auth = format!("REDISCLI_AUTH={DB_PASSWORD}");
    // `valkey-cli` also reads a password from its environment, and the container's own
    // environment carries the row's: judged by the refusal, which is what a client without
    // the credentials of its own gets either way.
    let unauthenticated = env
        .exec_in(
            name,
            &["VALKEY_PASSWORD=".to_owned(), "REDISCLI_AUTH=".to_owned()],
            &["valkey-cli", "ping"],
        )
        .await
        .unwrap_or_default();
    env.is(
        "valkey refuses a client with no password",
        !unauthenticated.output().contains("PONG"),
        || unauthenticated.output(),
    );
    let set = env
        .exec_in(name, std::slice::from_ref(&auth), &["valkey-cli", "set", "keeps", "42"])
        .await
        .unwrap_or_default();
    env.is("a key is written", set.succeeded(), || set.output());
    let response = api.rebuild_database(DatabaseKind::Valkey, &id, Duration::from_mins(15)).await?;
    accepted("the valkey redeploy", &response)?;
    let done = wait_database_redeployed(env, api, DatabaseKind::Valkey, &id).await;
    env.is("the valkey redeploy ends done", done, || String::from("it did not end done"));
    let kept = env
        .exec_in(name, std::slice::from_ref(&auth), &["valkey-cli", "get", "keeps"])
        .await
        .unwrap_or_default();
    env.eq("the key is there after the rebuild", &kept.stdout.trim(), &"42");
    let changed = api.change_database_password(DatabaseKind::Valkey, &id, "N3wPassw0rd1").await?;
    accepted("the valkey password change", &changed)?;
    let fresh = env
        .exec_in(name, &["REDISCLI_AUTH=N3wPassw0rd1".to_string()], &["valkey-cli", "get", "keeps"])
        .await
        .unwrap_or_default();
    env.eq("the new password reads the key with no deploy", &fresh.stdout.trim(), &"42");
    let stale =
        env.exec_in(name, &[auth], &["valkey-cli", "get", "keeps"]).await.unwrap_or_default();
    env.is("the old password is refused", !stale.stdout.contains("42"), || stale.output());
    delete_database(env, api, DatabaseKind::Valkey, &id, name).await
}

/// PostGIS and TimescaleDB: the PostgreSQL lifecycle, their extension present, and a dump
/// from one PostGIS database imported into a new one.
async fn postgis_and_timescale(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
) -> Result<(), Failure> {
    for (kind, name, extension_check) in [
        (
            DatabaseKind::Postgis,
            "extra-postgis",
            "select count(*) from pg_extension where extname = 'postgis'",
        ),
        (
            DatabaseKind::Timescaledb,
            "extra-timescale",
            "select count(*) from pg_extension where extname = 'timescaledb'",
        ),
    ] {
        env.section(&format!("{}: lifecycle", kind.as_str()));
        let id = deploy_database(env, api, kind, &request(kind, name, environment)).await?;
        let done = wait_database_done(env, api, kind, &id).await;
        env.is(&format!("{}: the deploy ends done", kind.as_str()), done, || {
            String::from("it did not")
        });
        if kind == DatabaseKind::Timescaledb {
            // The image preloads its extension, so the database can make it; nothing here does.
            let made = psql(env, name, "create extension if not exists timescaledb").await;
            env.is("the timescaledb extension is created", made.is_ok(), || {
                made.clone().err().unwrap_or_default()
            });
        }
        let extension = psql(env, name, extension_check).await;
        env.is(
            &format!("{}: its extension is installed", kind.as_str()),
            extension.as_deref() == Ok("1"),
            || format!("it was {extension:?}"),
        );
        let written =
            psql(env, name, "create table keeps(x int); insert into keeps values (42)").await;
        env.is(&format!("{}: a row is written", kind.as_str()), written.is_ok(), || {
            written.clone().err().unwrap_or_default()
        });
        let response = api.rebuild_database(kind, &id, Duration::from_mins(15)).await?;
        accepted(&format!("the {} redeploy", kind.as_str()), &response)?;
        let done = wait_database_redeployed(env, api, kind, &id).await;
        env.is(&format!("{}: the redeploy ends done", kind.as_str()), done, || {
            String::from("it did not")
        });
        let kept = psql(env, name, "select x from keeps").await;
        env.is(
            &format!("{}: the row is there after the rebuild", kind.as_str()),
            kept.as_deref() == Ok("42"),
            || format!("it was {kept:?}"),
        );

        if kind == DatabaseKind::Postgis {
            // Its dump comes back through import into a new PostGIS database.
            let dumped = env
                .exec_in(
                    name,
                    &[format!("PGPASSWORD={DB_PASSWORD}")],
                    &[
                        "pg_dump",
                        "-h",
                        "127.0.0.1",
                        "-U",
                        "app",
                        "-d",
                        "app",
                        "--clean",
                        "--if-exists",
                    ],
                )
                .await
                .unwrap_or_default();
            env.is(
                "pg_dump prints the source dump",
                dumped.succeeded() && !dumped.stdout.is_empty(),
                || dumped.output(),
            );
            let clone_name = "extra-postgis-clone";
            let clone_id =
                deploy_database(env, api, kind, &request(kind, clone_name, environment)).await?;
            let done = wait_database_done(env, api, kind, &clone_id).await;
            env.is("the import target deploy ends done", done, || String::from("it did not"));
            // The PostGIS image initializes its extension in a new database, so the target
            // already holds the extension's objects: the import overwrites what the dump
            // names, as a dump taken with `--clean` does.
            let response =
                api.import_database(kind, &clone_id, dumped.stdout.as_bytes(), true).await?;
            accepted("the postgis import", &response)?;
            let job_id = response
                .decode::<Value>()
                .ok()
                .and_then(|body| body.get("job_id").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_default();
            let ended = wait_job(api, &job_id).await;
            env.eq("the postgis import ends done", &ended, &"done".to_owned());
            if ended != "done" {
                let detail = api
                    .get(&format!("tasks/{job_id}"))
                    .await
                    .ok()
                    .and_then(|response| response.decode::<Value>().ok());
                env.is("the postgis import task (diagnostic)", detail.is_none(), || {
                    format!("{detail:?}")
                });
            }
            let counted = psql(env, clone_name, "select count(*) from keeps").await;
            env.is("the imported row count matches", counted.as_deref() == Ok("1"), || {
                format!("it was {counted:?}")
            });
            delete_database(env, api, kind, &clone_id, clone_name).await?;
        }
        delete_database(env, api, kind, &id, name).await?;
    }
    Ok(())
}

/// One signed S3 request against the RustFS `name`, from a Python sidecar on the shared
/// network: the status it answers, as `STATUS <code>`.
async fn s3_request(
    env: &Env,
    name: &str,
    access: &str,
    secret: &str,
    op: &str,
    key: &str,
    body: &str,
) -> String {
    let script = include_str!("s3_request.py");
    env.run_once(
        "oxploy-network",
        "python:3-alpine",
        &["python3", "-c", script],
        &[
            format!("AWS_ACCESS_KEY_ID={access}"),
            format!("AWS_SECRET_ACCESS_KEY={secret}"),
            format!("OP={op}"),
            format!("KEY={key}"),
            format!("BODY={body}"),
            format!("HOST={name}"),
        ],
    )
    .await
    .unwrap_or_default()
}

/// RustFS: credentials enforced, an object across a rebuild, a secret change on the next start.
async fn rustfs(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("rustfs");
    let name = "extra-rustfs";
    let id = deploy_database(
        env,
        api,
        DatabaseKind::Rustfs,
        &request(DatabaseKind::Rustfs, name, environment),
    )
    .await?;
    let done = wait_database_done(env, api, DatabaseKind::Rustfs, &id).await;
    env.is("the rustfs deploy ends done", done, || String::from("it did not end done"));
    let refused = env
        .exec_in(
            name,
            &[],
            &[
                "curl",
                "-s",
                "-o",
                "/dev/null",
                "-w",
                "%{http_code}",
                "-X",
                "PUT",
                "http://127.0.0.1:9000/bucket1/key1",
                "-d",
                "x",
            ],
        )
        .await
        .unwrap_or_default();
    env.is(
        "rustfs refuses a write with no credentials",
        refused.stdout.trim() == "401" || refused.stdout.trim() == "403",
        || refused.output(),
    );
    let created = s3_request(env, name, "extraapp", DB_PASSWORD, "create-bucket", "", "").await;
    env.is("a bucket is made with the credentials", created.contains("STATUS 200"), || {
        created.clone()
    });
    let put = s3_request(env, name, "extraapp", DB_PASSWORD, "put", "key1", "42").await;
    env.is("an object is written with the credentials", put.contains("STATUS 200"), || put.clone());
    let response = api.rebuild_database(DatabaseKind::Rustfs, &id, Duration::from_mins(15)).await?;
    accepted("the rustfs redeploy", &response)?;
    let done = wait_database_redeployed(env, api, DatabaseKind::Rustfs, &id).await;
    env.is("the rustfs redeploy ends done", done, || String::from("it did not end done"));
    let got = s3_request(env, name, "extraapp", DB_PASSWORD, "get", "key1", "").await;
    env.is(
        "the object is there after the rebuild",
        got.contains("STATUS 200") && got.contains("BODY 42"),
        || got.clone(),
    );
    // The secret changes in the row and applies on the next start, as RustFS reads it there.
    let changed = api.change_database_password(DatabaseKind::Rustfs, &id, "N3wSecret99").await?;
    accepted("the rustfs secret change", &changed)?;
    let response = api.rebuild_database(DatabaseKind::Rustfs, &id, Duration::from_mins(15)).await?;
    accepted("the rustfs redeploy after the secret change", &response)?;
    let done = wait_database_redeployed(env, api, DatabaseKind::Rustfs, &id).await;
    env.is("the redeploy after the secret change ends done", done, || String::from("it did not"));
    let fresh = s3_request(env, name, "extraapp", "N3wSecret99", "get", "key1", "").await;
    env.is("the new secret reads the object", fresh.contains("STATUS 200"), || fresh.clone());
    let stale = s3_request(env, name, "extraapp", DB_PASSWORD, "get", "key1", "").await;
    env.is("the old secret is refused", !stale.contains("STATUS 200"), || stale.clone());
    delete_database(env, api, DatabaseKind::Rustfs, &id, name).await
}

/// One CQL statement in `name` as the `cassandra` superuser with `password`.
async fn cql(
    env: &Env,
    kind: DatabaseKind,
    name: &str,
    password: &str,
    statement: &str,
) -> Result<String, String> {
    let mut argv = vec![
        "cqlsh".to_owned(),
        "-u".to_owned(),
        "cassandra".to_owned(),
        "-p".to_owned(),
        password.to_owned(),
    ];
    if kind == DatabaseKind::Scylladb {
        // ScyllaDB listens on its container address alone, not on loopback.
        let ip = env.exec_in(name, &[], &["hostname", "-i"]).await.map_or_else(
            |_| String::new(),
            |result| result.stdout.split_whitespace().next().unwrap_or_default().to_owned(),
        );
        if !ip.is_empty() {
            argv.push(ip);
        }
    }
    argv.extend(["-e".to_owned(), statement.to_owned()]);
    let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
    let result = env.exec_in(name, &[], &cmd).await.map_err(|error| error.message)?;
    if result.succeeded() { Ok(result.stdout.trim().to_owned()) } else { Err(result.output()) }
}

/// Cassandra and ScyllaDB: enforced credentials from the first deploy, data across a
/// rebuild, and a password change through the API (DBS-028). Neither image reads a password
/// from its environment: the deploy changes the first superuser's password once it is up.
async fn cassandra_and_scylla(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
    kind: DatabaseKind,
    name: &str,
) -> Result<(), Failure> {
    let slug = kind.as_str();
    env.section(&format!("{slug}: first superuser password"));
    let id = deploy_database(env, api, kind, &request(kind, name, environment)).await?;
    let done = wait_database_done(env, api, kind, &id).await;
    env.is(&format!("{slug}: the deploy ends done"), done, || String::from("it did not end done"));
    if !done {
        // A stopped or restarting container has no running-container log to read through
        // `container_logs`, so ask the inner daemon directly: every container, running or
        // not, its inspect state, and its log by id.
        let status = api.database_status(kind, &id).await.unwrap_or_default();
        let diagnostic = async {
            let docker = env.inner()?;
            let listed = docker
                .list_containers(Some(
                    bollard::query_parameters::ListContainersOptionsBuilder::default()
                        .all(true)
                        .build(),
                ))
                .await
                .ok()?;
            let exact = format!("/{name}");
            let cid = listed
                .iter()
                .find(|container| {
                    container
                        .names
                        .as_ref()
                        .is_some_and(|names| names.iter().any(|candidate| candidate == &exact))
                })
                .and_then(|container| container.id.clone())?;
            let inspect = docker
                .inspect_container(
                    &cid,
                    None::<bollard::query_parameters::InspectContainerOptions>,
                )
                .await
                .ok()?;
            let state = inspect.state.as_ref();
            let logs = crate::docker::logs(docker, &cid, 40).await.unwrap_or_default();
            Some(format!(
                "status={status} container_status={:?} running={:?} exit={:?} error={:?} logs={logs}",
                state.and_then(|state| state.status),
                state.and_then(|state| state.running),
                state.and_then(|state| state.exit_code),
                state.and_then(|state| state.error.clone()),
            ))
        }
        .await
        .unwrap_or_else(|| format!("status={status} container=none found"));
        env.is(&format!("{slug}: diagnostic container logs"), false, || diagnostic);
    }
    let unauthenticated = cql(env, kind, name, "", "DESCRIBE KEYSPACES").await;
    env.is(
        &format!("{slug}: a client with no password is refused"),
        unauthenticated.is_err(),
        || String::from("DESCRIBE KEYSPACES answered with no password"),
    );
    for statement in [
        "CREATE KEYSPACE IF NOT EXISTS app WITH replication = {'class': 'SimpleStrategy', 'replication_factor': 1}",
        "CREATE TABLE IF NOT EXISTS app.keeps (x int PRIMARY KEY)",
        "INSERT INTO app.keeps (x) VALUES (42)",
    ] {
        let written = cql(env, kind, name, DB_PASSWORD, statement).await;
        env.is(&format!("{slug}: {statement}"), written.is_ok(), || {
            written.clone().err().unwrap_or_default()
        });
    }
    let response = api.rebuild_database(kind, &id, Duration::from_mins(15)).await?;
    accepted(&format!("the {slug} redeploy"), &response)?;
    let done = wait_database_redeployed(env, api, kind, &id).await;
    env.is(&format!("{slug}: the redeploy ends done"), done, || {
        String::from("it did not end done")
    });
    let kept = cql(env, kind, name, DB_PASSWORD, "SELECT x FROM app.keeps").await;
    env.is(
        &format!("{slug}: the row is there after the rebuild"),
        kept.as_ref().is_ok_and(|out| out.lines().any(|line| line.trim() == "42")),
        || format!("it was {kept:?}"),
    );
    let changed = api.change_database_password(kind, &id, "N3wPassw0rd1").await?;
    accepted(&format!("the {slug} password change"), &changed)?;
    let fresh = cql(env, kind, name, "N3wPassw0rd1", "SELECT x FROM app.keeps").await;
    env.is(
        &format!("{slug}: the new password reads the row"),
        fresh.as_ref().is_ok_and(|out| out.lines().any(|line| line.trim() == "42")),
        || format!("it was {fresh:?}"),
    );
    let stale = cql(env, kind, name, DB_PASSWORD, "SELECT x FROM app.keeps").await;
    env.is(&format!("{slug}: the old password is refused"), stale.is_err(), || {
        String::from("the row was read with the password that was changed")
    });
    delete_database(env, api, kind, &id, name).await
}
/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "db-engines-extra").await?;
        let environment = project_environment(env, &api, &project).await?;
        if let Err(failure) = valkey(env, &api, &environment).await {
            env.fail("valkey", &failure.message);
        }
        if let Err(failure) = postgis_and_timescale(env, &api, &environment).await {
            env.fail("postgis and timescale", &failure.message);
        }
        if let Err(failure) = rustfs(env, &api, &environment).await {
            env.fail("rustfs", &failure.message);
        }
        if let Err(failure) = cassandra_and_scylla(
            env,
            &api,
            &environment,
            DatabaseKind::Cassandra,
            "extra-cassandra",
        )
        .await
        {
            env.fail("cassandra", &failure.message);
        }
        if let Err(failure) =
            cassandra_and_scylla(env, &api, &environment, DatabaseKind::Scylladb, "extra-scylla")
                .await
        {
            env.fail("scylla", &failure.message);
        }
        Ok(())
    })
}
