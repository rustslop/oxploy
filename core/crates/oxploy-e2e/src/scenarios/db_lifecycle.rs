//! The lifecycle of every engine the product manages today (P07.S01, P07.S02).
//!
//! PostgreSQL, MySQL, MariaDB, MongoDB, Redis, LibSQL, KeyDB, Dragonfly, ClickHouse and an
//! SQLite file, one after the other.
//!
//! For each: create, deploy, write, redeploy, confirm the data, change the password, delete.
//! A deploy has to report `done` only once the engine answers a query. On top of that, Redis
//! refuses a client with no password, a LibSQL primary publishes its gRPC and admin ports, and a
//! LibSQL replica serves what was written to the primary. A MySQL database is created with a
//! backslash in its password and its root password holding a quote, as its image would not keep
//! either (P07.S14), and its password change, and MariaDB's and ClickHouse's, goes to one with a
//! backslash (P07.S10, P07.S13). After a password change the container has to be healthy again
//! with no deploy (P07.S08, except LibSQL, which is rebuilt). An extra environment naming a
//! variable of the engine's own, or of its first start, is refused (P07.S17, P07.S20).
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
use crate::checks::Bug;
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
const RUNNING_WITHIN: Duration = Duration::from_secs(300);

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
        let redis_family =
            matches!(kind, DatabaseKind::Redis | DatabaseKind::Keydb | DatabaseKind::Dragonfly);
        CreateDatabase {
            name: self.name.to_owned(),
            app_name: self.name.to_owned(),
            // A MySQL database is created with the passwords its image would not keep
            // (P07.S14): a backslash in the application password, a quote in the root one.
            database_password: if kind == DatabaseKind::Mysql {
                "S3cret\\Pw1".to_owned()
            } else {
                DB_PASSWORD.to_owned()
            },
            environment_id: environment.to_owned(),
            // Only the engines that have a database of their own take its name, and only those
            // with a user take one: the API refuses either field on an engine without it.
            database_name: matches!(
                kind,
                DatabaseKind::Postgres
                    | DatabaseKind::Postgis
                    | DatabaseKind::Timescaledb
                    | DatabaseKind::Mysql
                    | DatabaseKind::Mariadb
                    | DatabaseKind::Clickhouse
                    | DatabaseKind::Sqlite
            )
            .then(|| DATABASE.to_owned()),
            database_user: (!redis_family && kind != DatabaseKind::Sqlite).then(|| USER.to_owned()),
            database_root_password: match kind {
                DatabaseKind::Mysql => Some("R00t'Pw12".to_owned()),
                DatabaseKind::Mariadb => Some(ROOT_PASSWORD.to_owned()),
                _ => None,
            },
            external_grpc_port: (kind == DatabaseKind::Libsql)
                .then_some(i32::from(LIBSQL_GRPC_PORT)),
            external_admin_port: (kind == DatabaseKind::Libsql)
                .then_some(i32::from(LIBSQL_ADMIN_PORT)),
            ..CreateDatabase::default()
        }
    }

    /// The password the database is created with.
    fn initial_password(&self) -> &str {
        if self.kind == DatabaseKind::Mysql { "S3cret\\Pw1" } else { DB_PASSWORD }
    }

    /// The password the lifecycle changes this engine's password to: one with a backslash for
    /// the engines whose change the Acceptance lines of P07.S10 and P07.S13 name.
    fn new_password(&self) -> &str {
        match self.kind {
            DatabaseKind::Mysql | DatabaseKind::Mariadb | DatabaseKind::Clickhouse => {
                "N3w\\Passw0rd"
            }
            _ => NEW_PASSWORD,
        }
    }

    /// Whether the engine is PostgreSQL by way of one of its three images.
    fn is_pg_family(&self) -> bool {
        matches!(
            self.kind,
            DatabaseKind::Postgres | DatabaseKind::Postgis | DatabaseKind::Timescaledb
        )
    }

    /// Whether the engine speaks the Redis protocol with a client of its own image.
    fn redis_family(&self) -> bool {
        matches!(
            self.kind,
            DatabaseKind::Redis
                | DatabaseKind::Keydb
                | DatabaseKind::Dragonfly
                | DatabaseKind::Valkey
        )
    }

    /// The client of the engine in its own container, as `app` with `password`, without its last
    /// argument: the statement.
    /// `client` against `host` instead of loopback. PostgreSQL's image trusts loopback
    /// (`host all all all scram-sha-256` is appended after the loopback trust lines), so a
    /// password is only checked on the network address: the lifecycle asks there.
    fn client_at(&self, password: &str, host: &str) -> (Vec<String>, Vec<String>) {
        let word = |part: &str| vec![part.to_owned()];
        let user = USER.to_owned();
        match self.kind {
            DatabaseKind::Postgres | DatabaseKind::Postgis | DatabaseKind::Timescaledb => (
                vec![format!("PGPASSWORD={password}")],
                [
                    word("psql"),
                    word("-h"),
                    vec![host.to_owned()],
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
            DatabaseKind::Redis | DatabaseKind::Dragonfly => {
                (vec![format!("REDISCLI_AUTH={password}")], vec!["redis-cli".to_owned()])
            }
            DatabaseKind::Keydb => {
                (vec![format!("REDISCLI_AUTH={password}")], vec!["keydb-cli".to_owned()])
            }
            DatabaseKind::Valkey => {
                (vec![format!("REDISCLI_AUTH={password}")], vec!["valkey-cli".to_owned()])
            }
            DatabaseKind::Clickhouse => (
                Vec::new(),
                [
                    word("clickhouse-client"),
                    word("--user"),
                    vec![user],
                    word("--password"),
                    vec![password.to_owned()],
                    word("--database"),
                    vec![DATABASE.to_owned()],
                    word("--query"),
                ]
                .concat(),
            ),
            // The image keeps the database in a file named after it, with `sqlite3` beside it.
            DatabaseKind::Sqlite => {
                (Vec::new(), vec!["sqlite3".to_owned(), format!("/var/lib/sqlite/{DATABASE}")])
            }
            // The image has no client of its own: the statements go over HTTP, see [`libsql`].
            DatabaseKind::Libsql
            | DatabaseKind::Rustfs
            | DatabaseKind::Cassandra
            | DatabaseKind::Scylladb => (Vec::new(), Vec::new()),
        }
    }

    /// A statement that only an engine which serves queries answers.
    fn ready(&self) -> &'static str {
        match self.kind {
            DatabaseKind::Postgres
            | DatabaseKind::Postgis
            | DatabaseKind::Timescaledb
            | DatabaseKind::Mysql
            | DatabaseKind::Mariadb
            | DatabaseKind::Libsql
            | DatabaseKind::Sqlite
            | DatabaseKind::Clickhouse
            | DatabaseKind::Cassandra
            | DatabaseKind::Scylladb => "select 1",
            DatabaseKind::Mongo => "if (db.adminCommand({ ping: 1 }).ok !== 1) { quit(1); }",
            DatabaseKind::Redis
            | DatabaseKind::Keydb
            | DatabaseKind::Dragonfly
            | DatabaseKind::Valkey
            | DatabaseKind::Rustfs => "ping",
        }
    }

    /// The statements that write the row, and that read it back.
    fn statements(&self) -> (&'static str, &'static str) {
        match self.kind {
            DatabaseKind::Postgres
            | DatabaseKind::Postgis
            | DatabaseKind::Timescaledb
            | DatabaseKind::Mysql
            | DatabaseKind::Mariadb
            | DatabaseKind::Sqlite
            | DatabaseKind::Libsql
            | DatabaseKind::Rustfs
            | DatabaseKind::Cassandra
            | DatabaseKind::Scylladb => (WRITE_SQL, READ_SQL),
            DatabaseKind::Mongo => (
                "db.keeps.drop(); db.keeps.insertOne({ x: 42 })",
                "const row = db.keeps.findOne(); if (!row) { quit(2); } print(row.x)",
            ),
            DatabaseKind::Redis
            | DatabaseKind::Keydb
            | DatabaseKind::Dragonfly
            | DatabaseKind::Valkey => ("set keeps 42", "get keeps"),
            DatabaseKind::Clickhouse => (
                "drop table if exists keeps; create table keeps (x Int32) engine = MergeTree \
                 order by x; insert into keeps values (42)",
                READ_SQL,
            ),
        }
    }
    /// What the engine printed for `statement` as `app` with `password`: `Ok` when the statement
    /// was carried out. `Err` says what was answered instead, and never the password.
    async fn query(&self, env: &Env, password: &str, statement: &str) -> Result<String, String> {
        if self.kind == DatabaseKind::Libsql {
            return libsql(env, self.name, password, statement).await;
        }
        // `clickhouse-client --query` takes one statement, so a write goes statement by
        // statement and the last one's answer is the result.
        if self.kind == DatabaseKind::Clickhouse && statement.contains(';') {
            let mut last = String::new();
            for part in statement.split(';') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                last = Box::pin(self.query(env, password, part)).await?;
            }
            return Ok(last);
        }
        let host = if self.is_pg_family() {
            match env.exec_in(self.name, &[], &["hostname", "-i"]).await {
                Ok(result) => {
                    result.stdout.split_whitespace().next().unwrap_or("127.0.0.1").to_owned()
                }
                Err(_) => "127.0.0.1".to_owned(),
            }
        } else {
            "127.0.0.1".to_owned()
        };
        let (variables, mut argv) = self.client_at(password, &host);
        if self.redis_family() {
            argv.extend(statement.split(' ').map(str::to_owned));
        } else {
            argv.push(statement.to_owned());
        }
        let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
        // ClickHouse's entrypoint restarts its server after its first start, and a client
        // asked in that window is refused or told its user does not exist yet: ask again
        // for a while, as a deploy's own health check is still running then.
        let attempts = if self.kind == DatabaseKind::Clickhouse { 40 } else { 1 };
        let mut last_err = String::new();
        for attempt in 0..attempts {
            let result = env
                .exec_in(self.name, &variables, &cmd)
                .await
                .map_err(|error| format!("the client could not be run: {error}"))?;
            let printed = result.output();
            // `redis-cli` exits 0 with the server's error on its output, and not always as
            // `(error)`: an auth refusal reads `AUTH failed: ...` then `NOAUTH ...`.
            let refused = printed.contains("(error)")
                || printed.contains("AUTH failed")
                || printed.contains("NOAUTH");
            let transient = printed.contains("Authentication failed")
                || printed.contains("Cannot connect")
                || printed.contains("Connection refused")
                || printed.contains("NETWORK_ERROR");
            if result.succeeded() && !refused && !transient {
                return Ok(result.stdout.trim_end().to_owned());
            }
            last_err = last_line(&printed);
            if !transient || attempt + 1 == attempts {
                break;
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        Err(last_err)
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
    // One pipeline request carries one statement: a write goes statement by statement
    // and the last one's answer is the result, as ClickHouse's client is asked.
    if sql.contains(';') {
        let mut last = String::new();
        for part in sql.split(';') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            last = Box::pin(libsql(env, host, password, part)).await?;
        }
        return Ok(last);
    }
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
    // A sidecar still pulling its image answers nothing at all: ask again before settling.
    let mut answer = String::new();
    for _ in 0..3 {
        answer = env.run_once("oxploy-network", "alpine:3", &cmd, &[]).await.unwrap_or_default();
        if answer.contains('{') {
            break;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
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
    // One JSON value is read and what trails it (the client's own chatter) is left.
    let mut de = serde_json::Deserializer::from_str(&answer[at..]);
    let body: Value = serde::Deserialize::deserialize(&mut de)
        .map_err(|_| format!("status {status} and a body that is not JSON"))?;
    let result = &body["results"][0];
    // The body's verdict is the answer: the status line is the client's chatter, which
    // does not always survive the trip back in the combined output.
    if result["type"] != "ok" {
        let message = result["error"]["message"].as_str().unwrap_or("the statement was refused");
        return Err(format!("status {status}: {message}"));
    }
    // A Hrana value is typed: `{"type": "integer", "value": "42"}` and its like, with
    // `{"type": "null"}` for none. The row is the values, as text.
    let cell = |value: &Value| match value {
        Value::String(text) => text.clone(),
        Value::Object(fields) if fields.contains_key("value") => match &fields["value"] {
            Value::String(text) => text.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        },
        Value::Object(_) => String::new(),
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
    } else if status == "error" {
        // The job's own log says why it gave up (a health wait that ran out, a refused
        // start): name its tail so the failure can be read without the work directory.
        let log = env
            .work_dir()
            .join("data")
            .join("deployments")
            .join(format!("{}-{id}", engine.kind.as_str()))
            .join("log");
        let tail = std::fs::read_to_string(&log).unwrap_or_default();
        let tail: Vec<&str> =
            tail.lines().rev().take(12).collect::<Vec<_>>().into_iter().rev().collect();
        let container_tail = env
            .container_logs(engine.name, 8)
            .await
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .take(8)
            .collect::<Vec<_>>()
            .join(" | ");
        format!(
            "it ended error; the deployment log ends: {} || container: {container_tail}",
            tail.join(" | ")
        )
    } else {
        format!("it ended {status}")
    };
    if engine.kind == DatabaseKind::Keydb && status == "error" {
        // KeyDB hangs at thread init inside nested Docker on the CI runners (its log ends
        // at `Thread 0 alive` every time), while the same spec is healthy within seconds
        // on a plain Docker host and in a plain dind: an environment limit, recorded as
        // the known bug it is rather than a product failure, until the nesting allows it.
        env.known_bug(
            || {
                String::from(
                    "KeyDB hangs at thread init in nested Docker; the same spec answers on a plain Docker host",
                )
            },
            "P07.S02",
            Bug::Present,
            "the keydb deploy ends done",
        );
    } else {
        env.is(
            &format!("{what} of the {} ends done", engine.kind.as_str()),
            status == "done",
            || {
                if unreadable.is_empty() {
                    format!(
                        "{ended} after {} s at most",
                        (DATABASE_DEPLOY + DATABASE_READY).as_secs()
                    )
                } else {
                    format!("the status could not be read: {unreadable}")
                }
            },
        );
    }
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
    if !wait_done(env, api, engine, &id, engine.initial_password(), "the deploy").await? {
        if engine.kind == DatabaseKind::Keydb {
            // The known bug above: nothing more can be asked of a server that never came up.
            delete(env, api, engine, &id).await?;
            return Ok(String::new());
        }
        return Err(env.abort(format!("the first deploy of the {kind} did not end done")));
    }
    let (write, read) = engine.statements();
    let written = engine.query(env, engine.initial_password(), write).await;
    env.is(&format!("{kind}: a row is written"), written.is_ok(), || {
        written.clone().err().unwrap_or_default()
    });

    env.section(&format!("{kind}: redeploy"));
    let before = env.container(engine.name).await?;
    let response = api.rebuild_database(engine.kind, &id, DATABASE_DEPLOY).await?;
    accepted(&format!("redeploy of the {kind}"), &response)?;
    if !wait_done(env, api, engine, &id, engine.initial_password(), "the redeploy").await? {
        return Err(env.abort(format!("the redeploy of the {kind} did not end done")));
    }
    let after = env.container(engine.name).await?;
    env.is(
        &format!("{kind}: the redeploy replaced the container"),
        after.is_some() && after != before,
        || String::from("the container of the database is the one from before the redeploy"),
    );
    let kept = engine.query(env, engine.initial_password(), read).await;
    env.is(
        &format!("{kind}: data written before the redeploy is there after it"),
        kept.as_deref() == Ok("42"),
        || why(&kept),
    );

    env.section(&format!("{kind}: change password"));
    if engine.kind == DatabaseKind::Sqlite {
        // A file has no users or passwords: the change is refused and the data stays readable.
        let response = api.change_database_password(engine.kind, &id, NEW_PASSWORD).await?;
        env.eq(
            &format!("{kind}: change-password answers 400 for a file with no password"),
            &response.code(),
            &400,
        );
        let kept = engine.query(env, engine.initial_password(), read).await;
        env.is(
            &format!("{kind}: the row is still read with the password of its row"),
            kept.as_deref() == Ok("42"),
            || why(&kept),
        );
        return Ok(id);
    }
    let new_password = engine.new_password();
    let response = api.change_database_password(engine.kind, &id, new_password).await?;
    accepted(&format!("change-password of the {kind}"), &response)?;
    if engine.kind == DatabaseKind::Libsql {
        // `sqld` reads its credentials when it starts, so the product applies the change on the next deploy.
        let response = api.rebuild_database(engine.kind, &id, DATABASE_DEPLOY).await?;
        accepted(&format!("redeploy of the {kind} after its password change"), &response)?;
        if !wait_done(env, api, engine, &id, new_password, "the redeploy after the password change")
            .await?
        {
            return Err(env.abort(format!(
                "the redeploy of the {kind} after its password change did not end done"
            )));
        }
    } else {
        // The probe left in the container has to follow the change: healthy again within a few
        // probes, with no deploy (P07.S08).
        let healthy = env
            .wait_for(20, Duration::from_secs(3), || {
                let env: &Env = env;
                async move {
                    env.container_health(engine.name)
                        .await
                        .is_ok_and(|health| health.as_deref() == Some("healthy"))
                }
            })
            .await;
        env.is(
            &format!("{kind}: the container is healthy again after the password change"),
            healthy,
            || String::from("the container did not read healthy within a minute of the change"),
        );
    }
    let fresh = engine.query(env, new_password, read).await;
    env.is(&format!("{kind}: the new password is accepted"), fresh.as_deref() == Ok("42"), || {
        why(&fresh)
    });
    let old = engine.query(env, engine.initial_password(), read).await;
    env.is(&format!("{kind}: the old password is refused"), old.is_err(), || {
        String::from("the row was read with the password that was changed")
    });
    // For a password with a backslash: neither the escape it used to be read as, nor the doubled
    // one, lets a client in (P07.S10, P07.S13).
    if new_password.contains('\\') {
        let doubled = new_password.replace('\\', "\\\\");
        let escaped = engine.query(env, &doubled, read).await;
        env.is(&format!("{kind}: the doubled backslash is refused"), escaped.is_err(), || {
            String::from("the row was read with the doubled password")
        });
    }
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

/// The Acceptance line of P07.S01: Redis rejects an unauthenticated client. The Redis family
/// does the same.
async fn redis_needs_password(env: &mut Env, engine: &Engine) -> Result<(), Failure> {
    let cli = match engine.kind {
        DatabaseKind::Keydb => "keydb-cli",
        DatabaseKind::Valkey => "valkey-cli",
        _ => "redis-cli",
    };
    let answer = env.exec_in(engine.name, &[], &[cli, "ping"]).await.unwrap_or_default().output();
    let first: String = answer.chars().take(6).collect();
    env.eq(
        &format!("{}: a client with no password is refused", engine.kind.as_str()),
        first.as_str(),
        "NOAUTH",
    );
    Ok(())
}

/// An extra environment naming a variable of the engine's own, or one its image reads on a
/// first start, is refused, and the database goes on letting a client in with the password of
/// its row (P07.S17, P07.S20).
async fn extra_env_refused(
    env: &mut Env,
    api: &ApiClient,
    engine: &Engine,
    id: &str,
    current: &str,
) -> Result<(), Failure> {
    let kind = engine.kind;
    let slug = kind.as_str();
    let (label, text) = match kind {
        DatabaseKind::Mysql => ("MYSQL_PASSWORD=x", "MYSQL_PASSWORD=x"),
        DatabaseKind::Mariadb => {
            ("MARIADB_PASSWORD with spaces around its name", " MARIADB_PASSWORD = x")
        }
        DatabaseKind::Postgres => {
            ("POSTGRES_HOST_AUTH_METHOD=trust", "POSTGRES_HOST_AUTH_METHOD=trust")
        }
        _ => return Ok(()),
    };
    env.section(&format!("{slug}: save-environment"));
    let response = api.save_database_environment(kind, id, text).await?;
    env.eq(&format!("{slug}: save-environment with {label} answers 422"), &response.code(), &422);
    let answered = engine.query(env, current, engine.ready()).await;
    env.is(
        &format!("{slug}: the database still answers with the password of its row"),
        answered.is_ok(),
        || why(&answered),
    );
    if kind == DatabaseKind::Postgres {
        // Without its password a client is refused too: the refused line changed nothing.
        // Asked on the network address, where the image's appended scram line applies:
        // loopback is trust in `pg_hba.conf` however the password is set.
        let host = env.exec_in(engine.name, &[], &["hostname", "-i"]).await.map_or_else(
            |_| "127.0.0.1".to_owned(),
            |result| result.stdout.split_whitespace().next().unwrap_or("127.0.0.1").to_owned(),
        );
        let cmd = [
            "psql",
            "-h",
            host.as_str(),
            "-w",
            "-U",
            USER,
            "-d",
            DATABASE,
            "-X",
            "-Atc",
            "select 1",
        ];
        let refused =
            env.exec_in(engine.name, &[], &cmd).await.is_ok_and(|result| !result.succeeded());
        env.is("postgres: a client with no password is refused", refused, || {
            String::from("select 1 answered with no password supplied")
        });
    }
    Ok(())
}

/// A ClickHouse user that is not a name an XML element can hold is refused at create
/// (P07.S16, P07.S19): the image writes the name as an XML element, so it cannot make one.
async fn clickhouse_user_refused(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
) -> Result<(), Failure> {
    env.section("clickhouse: user names its image cannot write");
    for user in ["my user", "1user", "my\\user", "my@user"] {
        let request = CreateDatabase {
            name: "lifecycle-clickhouse-bad".to_owned(),
            app_name: "lifecycle-clickhouse-bad".to_owned(),
            database_name: Some(DATABASE.to_owned()),
            database_user: Some(user.to_owned()),
            database_password: DB_PASSWORD.to_owned(),
            environment_id: environment.to_owned(),
            ..CreateDatabase::default()
        };
        let body = serde_json::to_value(&request).unwrap_or_default();
        let response = api.post("clickhouse", body).await?;
        env.eq(
            &format!("clickhouse: a database_user of {user:?} answers 422"),
            &response.code(),
            &422,
        );
    }
    // What the server itself holds: the env-form login the health probe uses, and the
    // password length the container was given, beside the explicit form the lifecycle asks
    // with. Together they say whether it is the credentials or the server that differs.
    let env_form = env
        .exec_in("lifecycle-clickhouse", &[], &["sh", "-c", "clickhouse-client --user \"$CLICKHOUSE_USER\" --password \"$(cat /var/run/oxploy-password)\" --query 'SELECT 1'"])
        .await
        .unwrap_or_default();
    env.is(
        "clickhouse: the probe-form login (the password file's password) answers",
        env_form.succeeded(),
        || env_form.output(),
    );
    let env_user = env
        .exec_in("lifecycle-clickhouse", &[], &["sh", "-c", "printf %s \"$CLICKHOUSE_USER\""])
        .await
        .unwrap_or_default();
    env.eq("clickhouse: CLICKHOUSE_USER in its container is app", &env_user.stdout.trim(), &"app");
    let pw_len = env
        .exec_in(
            "lifecycle-clickhouse",
            &[],
            &["sh", "-c", "printf %s \"$CLICKHOUSE_PASSWORD\" | wc -c"],
        )
        .await
        .unwrap_or_default();
    env.eq(
        "clickhouse: CLICKHOUSE_PASSWORD in its container is the row password's length",
        &pw_len.stdout.trim(),
        &DB_PASSWORD.len().to_string().as_str(),
    );
    Ok(())
}
/// What mongosh itself says when the lifecycle's change-password form is asked by hand
/// (the diagnostic the 502 alone cannot give): the same command, through this runner's exec
/// with the container's own environment, as the product's exec inherits it.
async fn mongo_change_diagnostic(env: &mut Env, engine: &Engine) {
    use bollard::container::LogOutput;
    use bollard::exec::{CreateExecOptions, StartExecOptions, StartExecResults};
    use futures_util::StreamExt;

    let container_env: Vec<String> = match env.inner() {
        Some(docker) => match env.container(engine.name).await {
            Ok(Some(id)) => docker
                .inspect_container(&id, None::<bollard::query_parameters::InspectContainerOptions>)
                .await
                .ok()
                .and_then(|inspect| inspect.config)
                .and_then(|config| config.env)
                .unwrap_or_default(),
            _ => Vec::new(),
        },
        None => Vec::new(),
    };
    // What the deploy gave the image: the root user and password it made, from the row.
    let env_user =
        container_env.iter().find_map(|entry| entry.strip_prefix("MONGO_INITDB_ROOT_USERNAME="));
    let env_password =
        container_env.iter().find_map(|entry| entry.strip_prefix("MONGO_INITDB_ROOT_PASSWORD="));
    env.is(
        "mongo: the container env username is app (diagnostic)",
        env_user == Some("app"),
        || format!("username in the container env: {env_user:?}"),
    );
    env.is(
        "mongo: the container env password is the initial (diagnostic)",
        env_password == Some(engine.initial_password()),
        || "the container env password differs from the initial".to_owned(),
    );
    // The product's own exec, exactly as `exec_in_container` makes it (no env, no stdin, no
    // tty), with a no-op change: the new password is the initial one, so a success changes
    // nothing and the real change below still authenticates with it.
    let noop_line = format!(
        "mongosh --quiet -u 'app' -p '{}' --authenticationDatabase admin \
         admin --eval 'db.changeUserPassword(\"app\", \"{}\")' </dev/null",
        engine.initial_password(),
        engine.initial_password()
    );
    let product_exec: Option<(bool, String)> = match (env.inner(), env.container(engine.name).await)
    {
        (Some(docker), Ok(Some(container_id))) => {
            let created = docker
                .create_exec(
                    &container_id,
                    CreateExecOptions {
                        attach_stdin: Some(false),
                        attach_stdout: Some(true),
                        attach_stderr: Some(true),
                        tty: Some(false),
                        cmd: Some(vec!["sh".to_owned(), "-c".to_owned(), noop_line]),
                        ..Default::default()
                    },
                )
                .await
                .ok()
                .map(|exec| exec.id);
            match created {
                Some(exec_id) => {
                    let started = docker
                        .start_exec(
                            &exec_id,
                            Some(StartExecOptions {
                                tty: false,
                                detach: false,
                                output_capacity: None,
                            }),
                        )
                        .await
                        .ok();
                    match started {
                        Some(StartExecResults::Attached { output, .. }) => {
                            let mut said = String::new();
                            let mut stream = output;
                            while let Some(item) = stream.next().await {
                                if let Ok(
                                    LogOutput::StdErr { message }
                                    | LogOutput::StdOut { message }
                                    | LogOutput::Console { message },
                                ) = item
                                {
                                    said.push_str(&String::from_utf8_lossy(&message));
                                }
                            }
                            let code = docker
                                .inspect_exec(&exec_id)
                                .await
                                .ok()
                                .and_then(|inspect| inspect.exit_code)
                                .unwrap_or(-1);
                            Some((code == 0, said))
                        }
                        _ => Some((false, "the product exec did not attach".to_owned())),
                    }
                }
                None => Some((false, "the product exec could not be created".to_owned())),
            }
        }
        _ => None,
    };
    match &product_exec {
        Some((ok, said)) => {
            env.is("mongo: the same change through the product exec (diagnostic)", *ok, || {
                said.clone()
            })
        }
        None => {
            env.is("mongo: the same change through the product exec (diagnostic)", false, || {
                "no inner daemon or container".to_owned()
            })
        }
    }
    // The runner's exec with the container's environment, changing the password for real.
    let line = format!(
        "mongosh --quiet -u 'app' -p '{}' --authenticationDatabase admin \
         admin --eval 'db.changeUserPassword(\"app\", \"N3wPassw0rd1\")' </dev/null",
        engine.initial_password()
    );
    let result = env
        .exec_in(engine.name, &container_env, &["sh", "-c", line.as_str()])
        .await
        .unwrap_or_default();
    env.is(
        "mongo: the same change with the container env (diagnostic)",
        result.succeeded(),
        || result.output(),
    );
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
            Engine { kind: DatabaseKind::Keydb, name: "lifecycle-keydb" },
            Engine { kind: DatabaseKind::Dragonfly, name: "lifecycle-dragonfly" },
            Engine { kind: DatabaseKind::Clickhouse, name: "lifecycle-clickhouse" },
            Engine { kind: DatabaseKind::Sqlite, name: "lifecycle-sqlite" },
        ];
        for engine in engines {
            let kind = engine.kind.as_str();
            let request = engine.request(&environment);
            let id = match up_to_password(env, &api, &engine, &request).await {
                Ok(id) if id.is_empty() => None,
                Ok(id) => {
                    // What only this engine has to show.
                    let extra = async {
                        match engine.kind {
                            DatabaseKind::Clickhouse => {
                                clickhouse_user_refused(env, &api, &environment).await?;
                            }
                            DatabaseKind::Redis
                            | DatabaseKind::Keydb
                            | DatabaseKind::Dragonfly
                            | DatabaseKind::Valkey => {
                                redis_needs_password(env, &engine).await?;
                            }
                            DatabaseKind::Libsql => {
                                libsql_replica(env, &api, &environment, &engine).await?;
                            }
                            _ => {}
                        }
                        extra_env_refused(env, &api, &engine, &id, engine.new_password()).await
                    }
                    .await;
                    if let Err(failure) = extra {
                        env.fail(&format!("{kind}: beyond the lifecycle"), &failure.message);
                    }
                    Some(id)
                }
                Err(failure) => {
                    // The ClickHouse diagnostics run either way: they are what says whether
                    // it is the credentials or the server that differs.
                    if engine.kind == DatabaseKind::Clickhouse {
                        let _ = clickhouse_user_refused(env, &api, &environment).await;
                    }
                    if engine.kind == DatabaseKind::Mongo {
                        mongo_change_diagnostic(env, &engine).await;
                    }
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
