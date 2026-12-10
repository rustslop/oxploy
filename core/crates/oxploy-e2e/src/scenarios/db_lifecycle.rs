//! The lifecycle of every engine the product manages today, one after the other: PostgreSQL,
//! MySQL, MariaDB, MongoDB, Redis and LibSQL (P07.S01).
//!
//! For each: create, deploy, write, redeploy, confirm the data, change the password, delete.
//! A deploy has to report `done` only once the engine answers a query. On top of that, Redis
//! refuses a client with no password, a LibSQL primary publishes its gRPC and admin ports, and a
//! LibSQL replica serves what was written to the primary.
//!
//! One engine that cannot go on is reported and left there; the next one still runs.

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{
    DATABASE_DEPLOY, DATABASE_READY, DB_PASSWORD, accepted, deploy_database, project,
};
use crate::api::{ApiClient, CreateDatabase, DatabaseKind};
use crate::docker::{ContainerExit, network_settings, published_port};
use crate::env::Env;
use crate::{E2eError, Failure};

/// What every lifecycle changes the database's password to.
const NEW_PASSWORD: &str = "N3wPassw0rd1";

/// The superuser's password, for the engines whose image has one.
const ROOT_PASSWORD: &str = "R00tPw123";

/// The application user of every database, and the database of those that have one.
const USER: &str = "app";
const DATABASE: &str = "app";

/// How often the product is asked how a deploy is going.
const POLL: Duration = Duration::from_secs(3);

/// How long a deploy has to say it is running: the queue takes a job in well under that.
const RUNNING_WITHIN: Duration = Duration::from_secs(90);

/// The host ports the LibSQL primary publishes its gRPC and its admin API on.
const LIBSQL_GRPC_PORT: u16 = 5151;
const LIBSQL_ADMIN_PORT: u16 = 5150;

/// Drop the table `keeps`, make it, and put the one row in it.
const WRITE_SQL: &str =
    "drop table if exists keeps; create table keeps(x int); insert into keeps values (42)";

/// Read the row of `keeps` back.
const READ_SQL: &str = "select x from keeps";

/// One engine: its route at the API, and the name of its database, which is also its container's
/// and its host name on the shared network.
#[derive(Debug, Clone, Copy)]
struct Engine {
    kind: DatabaseKind,
    name: &'static str,
}

impl Engine {
    /// `POST /{kind}`: the database as the lifecycle creates it.
    fn request(&self, environment: &str) -> CreateDatabase {
        let kind = self.kind;
        CreateDatabase {
            name: self.name.to_owned(),
            app_name: self.name.to_owned(),
            database_password: DB_PASSWORD.to_owned(),
            environment_id: environment.to_owned(),
            // Redis has no users or databases; MongoDB authenticates its user on `admin`.
            database_name: (!matches!(kind, DatabaseKind::Redis | DatabaseKind::Mongo))
                .then(|| DATABASE.to_owned()),
            database_user: (kind != DatabaseKind::Redis).then(|| USER.to_owned()),
            database_root_password: matches!(kind, DatabaseKind::Mysql | DatabaseKind::Mariadb)
                .then(|| ROOT_PASSWORD.to_owned()),
            external_grpc_port: (kind == DatabaseKind::Libsql)
                .then_some(i32::from(LIBSQL_GRPC_PORT)),
            external_admin_port: (kind == DatabaseKind::Libsql)
                .then_some(i32::from(LIBSQL_ADMIN_PORT)),
            ..CreateDatabase::default()
        }
    }

    /// The client of the engine in its own container, as `app` with `password`, without its last
    /// argument: the statement.
    fn client(&self, password: &str) -> (Vec<String>, Vec<String>) {
        let word = |part: &str| vec![part.to_owned()];
        let user = USER.to_owned();
        match self.kind {
            DatabaseKind::Postgres => (
                vec![format!("PGPASSWORD={password}")],
                [
                    word("psql"),
                    word("-h"),
                    word("127.0.0.1"),
                    word("-U"),
                    vec![user],
                    word("-d"),
                    vec![DATABASE.to_owned()],
                    word("-X"),
                    word("-Atc"),
                ]
                .concat(),
            ),
            DatabaseKind::Mysql | DatabaseKind::Mariadb => {
                let client = if self.kind == DatabaseKind::Mysql { "mysql" } else { "mariadb" };
                (
                    Vec::new(),
                    [
                        word(client),
                        word("-h"),
                        word("127.0.0.1"),
                        word("-u"),
                        vec![user],
                        vec![format!("-p{password}")],
                        vec![DATABASE.to_owned()],
                        word("-N"),
                        word("-B"),
                        word("-e"),
                    ]
                    .concat(),
                )
            }
            DatabaseKind::Mongo => (
                Vec::new(),
                [
                    word("mongosh"),
                    word("-u"),
                    vec![user],
                    word("-p"),
                    vec![password.to_owned()],
                    word("--authenticationDatabase"),
                    word("admin"),
                    word("lifecycle"),
                    word("--eval"),
                ]
                .concat(),
            ),
            DatabaseKind::Redis => {
                (vec![format!("REDISCLI_AUTH={password}")], vec!["redis-cli".to_owned()])
            }
            // The image has no client of its own: the statements go over HTTP, see [`libsql`].
            DatabaseKind::Libsql => (Vec::new(), Vec::new()),
        }
    }

    /// A statement that only an engine which serves queries answers.
    fn ready(&self) -> &'static str {
        match self.kind {
            DatabaseKind::Postgres
            | DatabaseKind::Mysql
            | DatabaseKind::Mariadb
            | DatabaseKind::Libsql => "select 1",
            DatabaseKind::Mongo => "if (db.adminCommand({ ping: 1 }).ok !== 1) { quit(1); }",
            DatabaseKind::Redis => "ping",
        }
    }

    /// The statements that write the row, and that read it back.
    fn statements(&self) -> (&'static str, &'static str) {
        match self.kind {
            DatabaseKind::Postgres | DatabaseKind::Mysql | DatabaseKind::Mariadb => {
                (WRITE_SQL, READ_SQL)
            }
            DatabaseKind::Mongo => (
                "db.keeps.drop(); db.keeps.insertOne({ x: 42 })",
                "const row = db.keeps.findOne(); if (!row) { quit(2); } print(row.x)",
            ),
            DatabaseKind::Redis => ("set keeps 42", "get keeps"),
            DatabaseKind::Libsql => (WRITE_SQL, READ_SQL),
        }
    }

    /// What the engine printed for `statement` as `app` with `password`: `Ok` when the statement
    /// was carried out. `Err` says what was answered instead, and never the password.
    async fn query(&self, env: &Env, password: &str, statement: &str) -> Result<String, String> {
        if self.kind == DatabaseKind::Libsql {
            return libsql(env, self.name, password, statement).await;
        }
        let (variables, mut argv) = self.client(password);
        if self.kind == DatabaseKind::Redis {
            argv.extend(statement.split(' ').map(str::to_owned));
        } else {
            argv.push(statement.to_owned());
        }
        let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
        let result = env
            .exec_in(self.name, &variables, &cmd)
            .await
            .map_err(|error| format!("the client could not be run: {error}"))?;
        let printed = result.output();
        // `redis-cli` exits 0 with the server's error on its output.
        if result.succeeded() && !printed.contains("(error)") {
            Ok(result.stdout.trim_end().to_owned())
        } else {
            Err(last_line(&printed))
        }
    }
}

/// The last line that says something, cut short: what a check reports.
fn last_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect()
}

/// One statement to the LibSQL server `host`, over the shared network, as `app` with `password`:
/// a Hrana pipeline in one POST. `Ok` holds what the statement returned, one line a row and `|`
/// between its values. `Err` says what was answered instead.
async fn libsql(env: &Env, host: &str, password: &str, sql: &str) -> Result<String, String> {
    let body = json!({"requests": [{"type": "execute", "stmt": {"sql": sql}}, {"type": "close"}]});
    let cmd = [
        "wget".to_owned(),
        "-q".to_owned(),
        "-S".to_owned(),
        "-O".to_owned(),
        "-".to_owned(),
        format!("--post-data={body}"),
        "--header".to_owned(),
        "Content-Type: application/json".to_owned(),
        "--header".to_owned(),
        format!("Authorization: Basic {}", BASE64.encode(format!("{USER}:{password}"))),
        format!("http://{host}:8080/v2/pipeline"),
    ];
    let cmd: Vec<&str> = cmd.iter().map(String::as_str).collect();
    // The command line carries the password, so an error here says only that nothing answered.
    let answer = env.run_once("oxploy-network", "alpine:3", &cmd, &[]).await.unwrap_or_default();
    libsql_answer(&answer)
}

/// Read what `wget` printed for a pipeline: its status line, then the JSON body after it.
fn libsql_answer(answer: &str) -> Result<String, String> {
    let status = answer
        .lines()
        .find(|line| line.trim_start().starts_with("HTTP/"))
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("none");
    let Some(at) = answer.find('{') else {
        return Err(format!("status {status} and no JSON body"));
    };
    let body: Value = serde_json::from_str(&answer[at..])
        .map_err(|_| format!("status {status} and a body that is not JSON"))?;
    let result = &body["results"][0];
    if status != "200" || result["type"] != "ok" {
        let message = result["error"]["message"].as_str().unwrap_or("the statement was refused");
        return Err(format!("status {status}: {message}"));
    }
    let cell = |value: &Value| match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let rows = result["response"]["result"]["rows"].as_array().map_or_default(|rows| {
        rows.iter()
            .map(|row| {
                row.as_array().map_or_else(String::new, |cells| {
                    cells.iter().map(cell).collect::<Vec<_>>().join("|")
                })
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    Ok(rows)
}

/// Read what the product says of the status of a database. What could not be read says why in
/// `unreadable`, and the status read before stays.
async fn read_status(
    api: &ApiClient,
    kind: DatabaseKind,
    id: &str,
    status: &mut String,
    unreadable: &mut String,
) {
    match api.database_status(kind, id).await {
        Ok(seen) => *status = seen,
        Err(error) => *unreadable = error.to_string(),
    }
}

/// Why a query is not the answer a check wanted: what the engine answered instead, or what it
/// printed when it did answer.
fn why(answer: &Result<String, String>) -> String {
    answer.clone().err().unwrap_or_else(|| {
        format!("the engine answered '{}'", answer.as_deref().unwrap_or_default())
    })
}

/// Wait until the product no longer says a deploy of `engine` is on its way, and record what it
/// says: that the deploy said it was running, then that it ended `done`, and that `done` came
/// only once the engine answered as `password`. Says whether it did.
async fn wait_done(
    env: &mut Env,
    api: &ApiClient,
    engine: &Engine,
    id: &str,
    password: &str,
    what: &str,
) -> Result<bool, Failure> {
    // A `done` read at once is the one from before: the job has not started yet.
    let (mut status, mut unreadable) = (String::new(), String::new());
    let deadline = Instant::now() + RUNNING_WITHIN;
    while status != "running" && status != "error" && Instant::now() < deadline {
        read_status(api, engine.kind, id, &mut status, &mut unreadable).await;
        if status != "running" && status != "error" {
            tokio::time::sleep(POLL).await;
        }
    }
    env.is(
        &format!("{what} of the {} is reported running", engine.kind.as_str()),
        status == "running",
        || format!("its status was '{status}' after {} s", RUNNING_WITHIN.as_secs()),
    );

    // A deploy pulls an image first, and an engine takes a while to answer on its first start.
    let deadline = Instant::now() + DATABASE_DEPLOY + DATABASE_READY;
    while status != "done" && status != "error" && Instant::now() < deadline {
        tokio::time::sleep(POLL).await;
        read_status(api, engine.kind, id, &mut status, &mut unreadable).await;
    }
    // What became of a first start that failed is in the container's own exit and log.
    let ended = if status == "error"
        && let Ok(ContainerExit::Stopped(code, line)) = env.container_exit(engine.name).await
    {
        format!("it ended error; the container exited with code {code}; last log line: {line}")
    } else {
        format!("it ended {status}")
    };
    env.is(&format!("{what} of the {} ends done", engine.kind.as_str()), status == "done", || {
        if unreadable.is_empty() {
            format!("{ended} after {} s at most", (DATABASE_DEPLOY + DATABASE_READY).as_secs())
        } else {
            format!("the status could not be read: {unreadable}")
        }
    });
    if status != "done" {
        return Ok(false);
    }
    let answered = engine.query(env, password, engine.ready()).await;
    env.is(
        &format!(
            "{what} of the {} reports done only once the engine answers",
            engine.kind.as_str()
        ),
        answered.is_ok(),
        || why(&answered),
    );
    Ok(true)
}

/// Create, deploy, write, redeploy, confirm, change the password: everything before the delete.
/// Returns the database's id.
async fn up_to_password(
    env: &mut Env,
    api: &ApiClient,
    engine: &Engine,
    request: &CreateDatabase,
) -> Result<String, Failure> {
    let kind = engine.kind.as_str();
    env.section(&format!("{kind}: create and deploy"));
    let id = deploy_database(env, api, engine.kind, request).await?;
    if !wait_done(env, api, engine, &id, DB_PASSWORD, "the deploy").await? {
        return Err(env.abort(format!("the first deploy of the {kind} did not end done")));
    }
    let (write, read) = engine.statements();
    let written = engine.query(env, DB_PASSWORD, write).await;
    env.is(&format!("{kind}: a row is written"), written.is_ok(), || {
        written.clone().err().unwrap_or_default()
    });

    env.section(&format!("{kind}: redeploy"));
    let before = env.container(engine.name).await?;
    let response = api.rebuild_database(engine.kind, &id, DATABASE_DEPLOY).await?;
    accepted(&format!("redeploy of the {kind}"), &response)?;
    if !wait_done(env, api, engine, &id, DB_PASSWORD, "the redeploy").await? {
        return Err(env.abort(format!("the redeploy of the {kind} did not end done")));
    }
    let after = env.container(engine.name).await?;
    env.is(
        &format!("{kind}: the redeploy replaced the container"),
        after.is_some() && after != before,
        || String::from("the container of the database is the one from before the redeploy"),
    );
    let kept = engine.query(env, DB_PASSWORD, read).await;
    env.is(
        &format!("{kind}: data written before the redeploy is there after it"),
        kept.as_deref() == Ok("42"),
        || why(&kept),
    );

    env.section(&format!("{kind}: change password"));
    let response = api.change_database_password(engine.kind, &id, NEW_PASSWORD).await?;
    accepted(&format!("change-password of the {kind}"), &response)?;
    if engine.kind == DatabaseKind::Libsql {
        // `sqld` reads its credentials when it starts, so the product applies the change on the next deploy.
        let response = api.rebuild_database(engine.kind, &id, DATABASE_DEPLOY).await?;
        accepted(&format!("redeploy of the {kind} after its password change"), &response)?;
        if !wait_done(env, api, engine, &id, NEW_PASSWORD, "the redeploy after the password change")
            .await?
        {
            return Err(env.abort(format!(
                "the redeploy of the {kind} after its password change did not end done"
            )));
        }
    }
    let fresh = engine.query(env, NEW_PASSWORD, read).await;
    env.is(&format!("{kind}: the new password is accepted"), fresh.as_deref() == Ok("42"), || {
        why(&fresh)
    });
    let old = engine.query(env, DB_PASSWORD, read).await;
    env.is(&format!("{kind}: the old password is refused"), old.is_err(), || {
        String::from("the row was read with the password that was changed")
    });
    Ok(id)
}

/// Delete the database, and record that its container is gone and the API no longer knows it.
async fn delete(env: &mut Env, api: &ApiClient, engine: &Engine, id: &str) -> Result<(), Failure> {
    let kind = engine.kind.as_str();
    env.section(&format!("{kind}: delete"));
    let response = api.delete_database(engine.kind, id).await?;
    env.eq(&format!("{kind}: delete is accepted"), &response.code(), &200);
    let gone = env
        .wait_for(15, Duration::from_secs(2), || {
            let env: &Env = env;
            async move {
                env.container_exit(engine.name)
                    .await
                    .is_ok_and(|exit| exit == ContainerExit::Missing)
            }
        })
        .await;
    env.is(&format!("{kind}: delete removes the container"), gone, || {
        String::from("a container of that name is still on the daemon after 30 s")
    });
    let answer = api.get(&format!("{kind}/{id}")).await?;
    env.eq(&format!("{kind}: a deleted database is no longer found"), &answer.code(), &404);
    Ok(())
}

/// The Acceptance line of P07.S01: Redis rejects an unauthenticated client.
async fn redis_needs_password(env: &mut Env, engine: &Engine) -> Result<(), Failure> {
    let answer =
        env.exec_in(engine.name, &[], &["redis-cli", "ping"]).await.unwrap_or_default().output();
    let first: String = answer.chars().take(6).collect();
    env.eq("redis: a client with no password is refused", first.as_str(), "NOAUTH");
    Ok(())
}

/// The LibSQL primary publishes its gRPC and admin ports, its admin API answers, and a replica of
/// it serves what was written to it.
async fn libsql_replica(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
    primary: &Engine,
) -> Result<(), Failure> {
    env.section("libsql: gRPC and admin ports");
    let container = env.need("primary container id", env.container(primary.name).await?)?;
    let (grpc, admin) = {
        let Some(docker) = env.inner() else {
            return Err(env.abort("the throwaway Docker daemon never answered"));
        };
        let settings = network_settings(docker, &container).await?;
        (
            published_port(&settings, 5001).map(|address| address.port()),
            published_port(&settings, 5000).map(|address| address.port()),
        )
    };
    // No port published reads as an empty string.
    let grpc = grpc.map_or_else(String::new, |port| port.to_string());
    let admin = admin.map_or_else(String::new, |port| port.to_string());
    env.eq("libsql: the primary publishes its gRPC port", &grpc, &LIBSQL_GRPC_PORT.to_string());
    env.eq("libsql: the primary publishes its admin port", &admin, &LIBSQL_ADMIN_PORT.to_string());
    // The admin API needs no client in the image: it is asked from the shared network.
    let url = format!("http://{}:5000/", primary.name);
    let answer = env
        .run_once("oxploy-network", "alpine:3", &["wget", "-q", "-S", "-O", "-", url.as_str()], &[])
        .await
        .unwrap_or_default();
    env.is(
        "libsql: the admin API answers on the shared network",
        answer.contains(" 200 ") && answer.contains("sqld admin"),
        || String::from("no ` 200 ` with the admin API's greeting in the answer"),
    );

    env.section("libsql: replica");
    let replica = Engine { kind: DatabaseKind::Libsql, name: "lifecycle-replica" };
    let request = CreateDatabase {
        name: replica.name.to_owned(),
        app_name: replica.name.to_owned(),
        database_user: Some(USER.to_owned()),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        sqld_node: Some("replica".to_owned()),
        sqld_primary_url: Some(format!("http://{}:5001", primary.name)),
        ..CreateDatabase::default()
    };
    let id = deploy_database(env, api, DatabaseKind::Libsql, &request).await?;
    if !wait_done(env, api, &replica, &id, DB_PASSWORD, "the deploy of the replica").await? {
        return Err(env.abort("the deploy of the replica did not end done"));
    }
    let served = replica.query(env, DB_PASSWORD, READ_SQL).await;
    env.is(
        "a LibSQL replica serves data written on the primary",
        served.as_deref() == Ok("42"),
        || why(&served),
    );
    delete(env, api, &replica, &id).await
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "db-lifecycle").await?;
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
        let engines = [
            Engine { kind: DatabaseKind::Postgres, name: "lifecycle-postgres" },
            Engine { kind: DatabaseKind::Mysql, name: "lifecycle-mysql" },
            Engine { kind: DatabaseKind::Mariadb, name: "lifecycle-mariadb" },
            Engine { kind: DatabaseKind::Mongo, name: "lifecycle-mongo" },
            Engine { kind: DatabaseKind::Redis, name: "lifecycle-redis" },
            Engine { kind: DatabaseKind::Libsql, name: "lifecycle-libsql" },
        ];
        for engine in engines {
            let kind = engine.kind.as_str();
            let request = engine.request(&environment);
            let id = match up_to_password(env, &api, &engine, &request).await {
                Ok(id) => {
                    // What only this engine has to show.
                    let extra = match engine.kind {
                        DatabaseKind::Redis => redis_needs_password(env, &engine).await,
                        DatabaseKind::Libsql => {
                            libsql_replica(env, &api, &environment, &engine).await
                        }
                        _ => Ok(()),
                    };
                    if let Err(failure) = extra {
                        env.fail(&format!("{kind}: beyond the lifecycle"), &failure.message);
                    }
                    Some(id)
                }
                Err(failure) => {
                    env.fail(&format!("{kind}: the lifecycle"), &failure.message);
                    None
                }
            };
            if let Some(id) = id {
                delete(env, &api, &engine, &id).await?;
            }
        }
        Ok(())
    })
}
