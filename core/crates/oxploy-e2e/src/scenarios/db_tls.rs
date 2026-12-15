//! Databases speaking TLS (P07.S03, P07.S21, P07.S22).
//!
//! A client with `sslmode=verify-full` and the CA of `GET /postgres/{id}/ca` connects to a
//! PostgreSQL database with TLS on, through the name its certificate answers to; a client
//! that requires TLS fails against one with TLS off. Dragonfly speaks TLS alone on the port
//! it always had, ClickHouse on its secure port beside the plain one, RustFS over HTTPS
//! alone, and a LibSQL database answers over HTTPS through the listener its deploy starts,
//! its probe staying on the plaintext port inside (P07.S22). A LibSQL replica with TLS on
//! follows its primary.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{
    DB_PASSWORD, delete_database, deploy_database, project, project_environment, wait_database_done,
};
use crate::Failure;
use crate::api::{ApiClient, CreateDatabase, DatabaseKind};
use crate::env::Env;

/// One TLS database as this scenario creates it.
fn tls_request(kind: DatabaseKind, name: &str, environment: &str) -> CreateDatabase {
    let mut request = CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        enable_ssl: Some(true),
        ssl_mode: Some("verify-full".to_owned()),
        ..CreateDatabase::default()
    };
    match kind {
        DatabaseKind::Postgres | DatabaseKind::Clickhouse => {
            request.database_name = Some("app".to_owned());
            request.database_user = Some("app".to_owned());
        }
        DatabaseKind::Libsql => {
            request.database_user = Some("app".to_owned());
        }
        DatabaseKind::Rustfs => {
            request.database_user = Some("tlsapp".to_owned());
        }
        _ => {}
    }
    request
}

/// The CA of the database `id`, downloaded, and the connection document naming it.
async fn ca_and_connection(
    env: &mut Env,
    api: &ApiClient,
    kind: DatabaseKind,
    id: &str,
) -> Result<(String, serde_json::Value), Failure> {
    let ca = api.database_ca(kind, id).await?;
    env.eq(&format!("{}: the CA downloads", kind.as_str()), &ca.code(), &200);
    env.is(
        &format!("{}: the CA is a certificate", kind.as_str()),
        ca.body.contains("BEGIN CERTIFICATE"),
        || String::from("the download held no PEM certificate"),
    );
    let connection = api.database_connection(kind, id).await?;
    env.eq(
        &format!("{}: the connection says TLS is on", kind.as_str()),
        &connection["enable_ssl"].clone(),
        &json!(true),
    );
    Ok((ca.body, connection))
}

/// Create a TLS database of `kind` named `name`, deploy it, and download its CA. Returns its id.
async fn tls_database(
    env: &mut Env,
    api: &ApiClient,
    kind: DatabaseKind,
    name: &str,
    environment: &str,
) -> Result<(String, String, serde_json::Value), Failure> {
    let id = deploy_database(env, api, kind, &tls_request(kind, name, environment)).await?;
    let done = wait_database_done(env, api, kind, &id).await;
    env.is(&format!("{}: the TLS deploy ends done", kind.as_str()), done, || {
        String::from("it did not end done; its probe is part of the deploy")
    });
    if kind == DatabaseKind::Libsql
        && let Some(docker) = env.inner()
    {
        let listed = docker
            .list_containers(Some(
                bollard::query_parameters::ListContainersOptionsBuilder::default()
                    .all(true)
                    .build(),
            ))
            .await
            .unwrap_or_default();
        let found: Vec<String> = listed
            .iter()
            .map(|container| format!("{:?} state={:?}", container.names, container.state))
            .collect();
        env.is(
            "the containers right after the libsql deploy (diagnostic)",
            found.iter().any(|entry| entry.contains("tls-libsql-tls")),
            || found.join("; "),
        );
    }
    if !done {
        let status = api.database_status(kind, &id).await.unwrap_or_default();
        let state = match (env.inner(), env.container(name).await) {
            (Some(docker), Ok(Some(cid))) => match docker
                .inspect_container(&cid, None::<bollard::query_parameters::InspectContainerOptions>)
                .await
            {
                Ok(inspect) => format!(
                    "status={:?} running={:?} exit={:?} error={:?}",
                    inspect.state.as_ref().and_then(|state| state.status),
                    inspect.state.as_ref().and_then(|state| state.running),
                    inspect.state.as_ref().and_then(|state| state.exit_code),
                    inspect.state.as_ref().and_then(|state| state.error.clone()),
                ),
                Err(error) => format!("inspect failed: {error}"),
            },
            _ => "no container".to_owned(),
        };
        env.is(&format!("{}: diagnostic deploy state", kind.as_str()), false, || {
            format!("database status={status} container {state}")
        });
        let logs = env.container_logs(name, 40).await.unwrap_or_default();
        env.is(&format!("{}: diagnostic container logs", kind.as_str()), false, || logs);
        let deployment = async {
            let list = api.get("deployments").await.ok()?;
            let decoded = list.decode::<Value>().ok()?;
            let rows = match &decoded {
                Value::Array(rows) => rows.clone(),
                Value::Object(map) => {
                    map.get("data").and_then(Value::as_array).cloned().unwrap_or_default()
                }
                _ => return None,
            };
            let row = rows
                .iter()
                .find(|row| row["title"].as_str().is_some_and(|title| title.contains(name)))?;
            let message = row["error_message"].as_str().unwrap_or_default().to_owned();
            let dep_id = row["id"].as_str().unwrap_or_default().to_owned();
            let key_stat = {
                use std::os::unix::fs::MetadataExt;
                let data_dir = env.data_dir().to_path_buf();
                let describe = |what: &str| {
                    let path = data_dir.join("databases").join(name).join("tls").join(what);
                    match std::fs::metadata(&path) {
                        Ok(meta) => format!(
                            "{} uid={} gid={} mode={:o} size={}",
                            what,
                            meta.uid(),
                            meta.gid(),
                            meta.mode() & 0o7777,
                            meta.len()
                        ),
                        Err(error) => format!("{what}: {error}"),
                    }
                };
                format!("{}; {}", describe("server.key"), describe("server.crt"))
            };
            let tail = match api.get(&format!("deployments/{dep_id}/logs")).await {
                Ok(answer) => {
                    let body = answer.body;
                    body.chars().rev().take(1500).collect::<String>().chars().rev().collect()
                }
                Err(_) => String::new(),
            };
            Some(format!("error_message: {message}\nfiles: {key_stat}\nlog tail: {tail}"))
        }
        .await
        .unwrap_or_default();
        env.is(&format!("{}: diagnostic deployment", kind.as_str()), false, || deployment);
        let shown = env
            .exec_in(
                name,
                &[],
                &[
                    "sh",
                    "-c",
                    "ls -la /etc/postgresql/certs /etc/dragonfly/certs /etc/clickhouse-server/certs /etc/mysql/certs 2>&1 | head -30",
                ],
            )
            .await
            .unwrap_or_default();
        env.is(&format!("{}: diagnostic certs listing", kind.as_str()), false, || shown.output());
    }
    let (ca, connection) = ca_and_connection(env, api, kind, &id).await?;
    Ok((id, ca, connection))
}

/// PostgreSQL: `verify-full` connects through the published name, and `require` fails with
/// TLS off (P07.S03).
async fn postgres_tls(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("postgres: TLS on and off");
    let (id, ca, connection) =
        tls_database(env, api, DatabaseKind::Postgres, "tls-postgres", environment).await?;
    let internal = connection["internal_url"].as_str().unwrap_or_default().to_owned();
    env.is(
        "the internal URL asks for verify-full",
        internal.contains("sslmode=verify-full"),
        || format!("it was {internal}"),
    );
    let encoded = BASE64.encode(ca.as_bytes());
    let script = "printf %s \"$CA_B64\" | base64 -d > /tmp/oxploy-ca.crt && \
                  psql \"host=tls-postgres user=app dbname=app sslmode=verify-full sslrootcert=/tmp/oxploy-ca.crt\" -X -Atc 'select 1'";
    let cmd = ["sh", "-c", script];
    let variables = vec![format!("PGPASSWORD={DB_PASSWORD}"), format!("CA_B64={encoded}")];
    let verified = env.exec_in("tls-postgres", &variables, &cmd).await.unwrap_or_default();
    env.is(
        "psql with sslmode=verify-full and the CA connects",
        verified.succeeded() && verified.stdout.trim() == "1",
        || verified.output(),
    );
    delete_database(env, api, DatabaseKind::Postgres, &id, "tls-postgres").await?;

    // With TLS off the server does not speak it: a client requiring TLS is refused.
    let mut plain = tls_request(DatabaseKind::Postgres, "tls-off-postgres", environment);
    plain.enable_ssl = Some(false);
    plain.ssl_mode = None;
    let id = deploy_database(env, api, DatabaseKind::Postgres, &plain).await?;
    let done = wait_database_done(env, api, DatabaseKind::Postgres, &id).await;
    env.is("the plain deploy ends done", done, || String::from("it did not end done"));
    let refused = env
        .exec_in(
            "tls-off-postgres",
            &[format!("PGPASSWORD={DB_PASSWORD}"), "PGSSLMODE=require".to_owned()],
            &["psql", "-h", "127.0.0.1", "-U", "app", "-d", "app", "-X", "-Atc", "select 1"],
        )
        .await
        .unwrap_or_default();
    env.is(
        "a client requiring TLS fails against a database with TLS off",
        !refused.succeeded(),
        || refused.output(),
    );
    delete_database(env, api, DatabaseKind::Postgres, &id, "tls-off-postgres").await
}

/// Dragonfly: TLS alone on its port, its probe speaking TLS (P07.S21).
async fn dragonfly_tls(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("dragonfly: TLS");
    let (id, _ca, _connection) =
        tls_database(env, api, DatabaseKind::Dragonfly, "tls-dragonfly", environment).await?;
    let auth = format!("REDISCLI_AUTH={DB_PASSWORD}");
    let tls = env
        .exec_in(
            "tls-dragonfly",
            std::slice::from_ref(&auth),
            &["redis-cli", "--tls", "--cacert", "/etc/dragonfly/certs/ca.crt", "ping"],
        )
        .await
        .unwrap_or_default();
    env.is("redis-cli over TLS gets PONG", tls.output().contains("PONG"), || tls.output());
    let plain =
        env.exec_in("tls-dragonfly", &[auth], &["redis-cli", "ping"]).await.unwrap_or_default();
    env.is(
        "a plaintext client is refused on the TLS port",
        !plain.output().contains("PONG"),
        || plain.output(),
    );
    let healthy = env.container_health("tls-dragonfly").await?;
    env.is("the dragonfly probe stays healthy", healthy.as_deref() == Some("healthy"), || {
        format!("it was {healthy:?}")
    });
    delete_database(env, api, DatabaseKind::Dragonfly, &id, "tls-dragonfly").await
}

/// ClickHouse: the secure port speaks TLS beside the plain one (P07.S21).
async fn clickhouse_tls(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("clickhouse: TLS");
    let (id, _ca, _connection) =
        tls_database(env, api, DatabaseKind::Clickhouse, "tls-clickhouse", environment).await?;
    let secure = env
        .exec_in(
            "tls-clickhouse",
            &["SSL_CERT_FILE=/etc/clickhouse-server/certs/ca.crt".to_owned()],
            &[
                "clickhouse-client",
                "--secure",
                "--port",
                "9440",
                "--user",
                "app",
                "--password",
                DB_PASSWORD,
                "--query",
                "SELECT 1",
            ],
        )
        .await
        .unwrap_or_default();
    env.is(
        "clickhouse-client --secure on 9440 answers",
        secure.succeeded() && secure.stdout.trim() == "1",
        || secure.output(),
    );
    let plain = env
        .exec_in(
            "tls-clickhouse",
            &[],
            &[
                "clickhouse-client",
                "--port",
                "9000",
                "--user",
                "app",
                "--password",
                DB_PASSWORD,
                "--query",
                "SELECT 1",
            ],
        )
        .await
        .unwrap_or_default();
    env.is(
        "the port it always had still answers without TLS",
        plain.succeeded() && plain.stdout.trim() == "1",
        || plain.output(),
    );
    delete_database(env, api, DatabaseKind::Clickhouse, &id, "tls-clickhouse").await
}

/// One Hrana pipeline over HTTPS through the listener, as the lifecycle writes over HTTP:
/// a Python sidecar verifies the listener against the CA and posts with the row's credentials.
async fn libsql_https(env: &Env, host: &str, ca_b64: &str, sql: &str) -> String {
    let body = json!({"requests": [{"type": "execute", "stmt": {"sql": sql}}, {"type": "close"}]});
    env.run_once(
        "oxploy-network",
        "python:3-alpine",
        &["python3", "-c", include_str!("hrana_https.py")],
        &[
            format!("CA_B64={ca_b64}"),
            format!("BASIC=app:{DB_PASSWORD}"),
            format!("BODY={body}"),
            format!("HOST={host}"),
        ],
    )
    .await
    .unwrap_or_default()
}

/// LibSQL: HTTPS through its listener, and a replica with TLS on following it (P07.S21, S22).
async fn libsql_tls(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("libsql: TLS through its listener");
    // Hear what happens to the listener container from the daemon's own events: created by
    // the deploy, checked, and then gone without a trace in the container list.
    let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    if let Some(docker) = env.inner() {
        use futures_util::StreamExt as _;
        let docker = docker.clone();
        let heard = heard.clone();
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or_default(|span| span.as_secs().to_string());
        tokio::spawn(async move {
            let mut stream = docker.events(Some(
                bollard::query_parameters::EventsOptionsBuilder::default().since(&since).build(),
            ));
            while let Some(event) = stream.next().await {
                let Ok(event) = event else { continue };
                if let Some(actor) = event.actor {
                    let name = actor
                        .attributes
                        .and_then(|attributes| attributes.get("name").cloned())
                        .unwrap_or_default();
                    if name.contains("libsql")
                        && let Ok(mut held) = heard.lock()
                    {
                        held.push(format!(
                            "{} {name} {}",
                            event.action.as_deref().unwrap_or_default(),
                            actor.id.as_deref().unwrap_or_default()
                        ));
                    }
                }
            }
        });
    }
    let (id, ca, connection) =
        tls_database(env, api, DatabaseKind::Libsql, "tls-libsql", environment).await?;
    let internal = connection["internal_url"].as_str().unwrap_or_default().to_owned();
    env.is(
        "the internal URL is the listener over https",
        internal.contains("https://") && internal.contains("tls-libsql-tls:8443"),
        || format!("it was {internal}"),
    );
    let ca_b64 = BASE64.encode(ca.as_bytes());
    if let Some(docker) = env.inner() {
        let listed = docker
            .list_containers(Some(
                bollard::query_parameters::ListContainersOptionsBuilder::default()
                    .all(true)
                    .build(),
            ))
            .await
            .unwrap_or_default();
        let found: Vec<String> = listed
            .iter()
            .map(|container| format!("{:?} state={:?}", container.names, container.state))
            .collect();
        env.is(
            "the libsql containers (diagnostic)",
            found.iter().any(|entry| entry.contains("tls-libsql-tls")),
            || found.join("; "),
        );
        let listener_logs = env.container_logs("tls-libsql-tls", 20).await;
        env.is("the listener logs (diagnostic)", listener_logs.is_ok(), || match &listener_logs {
            Ok(logs) => logs.clone(),
            Err(error) => error.message.clone(),
        });
    }
    {
        let heard_now = heard.lock().map_or_default(|held| held.clone());
        env.is(
            "the listener events (diagnostic)",
            !heard_now
                .iter()
                .any(|entry| entry.starts_with("destroy ") || entry.starts_with("die ")),
            || heard_now.join("; "),
        );
        if env.container("tls-libsql-tls").await.ok().flatten().is_none() {
            let log_tail = async {
                let list = api.get("deployments").await.ok()?;
                let decoded = list.decode::<Value>().ok()?;
                let rows = match &decoded {
                    Value::Array(rows) => rows.clone(),
                    Value::Object(map) => {
                        map.get("data").and_then(Value::as_array).cloned().unwrap_or_default()
                    }
                    _ => return None,
                };
                let row = rows.iter().find(|row| {
                    row["title"].as_str().is_some_and(|title| title.contains("tls-libsql"))
                })?;
                let log_path = row["log_path"].as_str().unwrap_or_default().to_owned();
                let body = std::fs::read_to_string(&log_path).ok()?;
                Some(format!(
                    "{log_path}: {}",
                    body.chars()
                        .rev()
                        .take(2500)
                        .collect::<String>()
                        .chars()
                        .rev()
                        .collect::<String>()
                ))
            }
            .await
            .unwrap_or_default();
            env.is("the libsql deployment log (diagnostic)", false, || log_tail);
        }
    }
    let written = libsql_https(env, "tls-libsql-tls", &ca_b64, "create table keeps(x int)").await;
    if !written.contains("\"ok\"") {
        let dns = env
            .run_once(
                "oxploy-network",
                "python:3-alpine",
                &[
                    "python3",
                    "-c",
                    "import socket; print(socket.getaddrinfo('tls-libsql-tls', 8443)); print(open('/etc/resolv.conf').read())",
                ],
                &[],
            )
            .await
            .unwrap_or_default();
        env.is("the listener DNS (diagnostic)", false, || dns);
    }
    env.is("a statement over https creates the table", written.contains("\"ok\""), || {
        written.clone()
    });
    let inserted =
        libsql_https(env, "tls-libsql-tls", &ca_b64, "insert into keeps values (42)").await;
    env.is("a statement over https writes the row", inserted.contains("\"ok\""), || {
        inserted.clone()
    });
    let read = libsql_https(env, "tls-libsql-tls", &ca_b64, "select x from keeps").await;
    env.is("a statement over https reads the row back", read.contains("42"), || read.clone());
    let healthy = env.container_health("tls-libsql").await?;
    env.is(
        "the libsql probe stays healthy on its plaintext port",
        healthy.as_deref() == Some("healthy"),
        || format!("it was {healthy:?}"),
    );

    // A replica with TLS on follows the primary over its TLS gRPC.
    env.section("libsql: a replica with TLS on");
    let mut replica = tls_request(DatabaseKind::Libsql, "tls-libsql-replica", environment);
    replica.sqld_node = Some("replica".to_owned());
    replica.sqld_primary_url = Some("https://tls-libsql:5001".to_owned());
    replica.database_root_password = None;
    let replica_id = deploy_database(env, api, DatabaseKind::Libsql, &replica).await?;
    let done = wait_database_done(env, api, DatabaseKind::Libsql, &replica_id).await;
    env.is("the TLS replica deploy ends done", done, || String::from("it did not end done"));
    // A replica answers from its own copy once replication lands; give it a few rounds
    // before calling the read broken, and say what its containers logged when it never does.
    let mut served =
        libsql_https(env, "tls-libsql-replica-tls", &ca_b64, "select x from keeps").await;
    for _ in 0..3 {
        if served.contains("42") {
            break;
        }
        served = libsql_https(env, "tls-libsql-replica-tls", &ca_b64, "select x from keeps").await;
    }
    env.is("the replica serves the primary's row over https", served.contains("42"), || {
        served.clone()
    });
    if !served.contains("42") {
        let logs = env.container_logs("tls-libsql-replica", 30).await.unwrap_or_default();
        env.is("the replica container logs (diagnostic)", false, || logs);
        let listener_logs =
            env.container_logs("tls-libsql-replica-tls", 20).await.unwrap_or_default();
        env.is("the replica listener logs (diagnostic)", false, || listener_logs);
        let cert_path = env.data_dir().join("databases/tls-libsql/tls/server.crt");
        let cert_sans = std::process::Command::new("openssl")
            .args(["x509", "-in"])
            .arg(&cert_path)
            .args(["-noout", "-subject", "-ext", "subjectAltName"])
            .output()
            .map(|out| {
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                )
            })
            .unwrap_or_else(|error| format!("openssl unavailable: {error}"));
        env.is("the primary certificate names (diagnostic)", false, || cert_sans);
        let probe = env
            .run_once(
                "oxploy-network",
                "python:3-alpine",
                &[
                    "python3",
                    "-c",
                    "import base64,os,ssl,socket; open('/tmp/ca.crt','wb').write(base64.b64decode(os.environ['CA_B64'])); ctx=ssl.create_default_context(cafile='/tmp/ca.crt'); s=ctx.wrap_socket(socket.create_connection(('tls-libsql',5001),timeout=10),server_hostname='tls-libsql'); print(s.getpeercert().get('subjectAltName')); print('CONNECTED')",
                ],
                &[format!("CA_B64={ca_b64}")],
            )
            .await
            .unwrap_or_default();
        env.is("a verifying TLS connect to the primary port (diagnostic)", false, || probe);
    }
    delete_database(env, api, DatabaseKind::Libsql, &replica_id, "tls-libsql-replica").await?;
    delete_database(env, api, DatabaseKind::Libsql, &id, "tls-libsql").await
}

/// RustFS: HTTPS alone on its port, an S3 client with the CA connecting (P07.S21).
async fn rustfs_tls(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("rustfs: TLS");
    let (id, ca, _connection) =
        tls_database(env, api, DatabaseKind::Rustfs, "tls-rustfs", environment).await?;
    let ca_b64 = BASE64.encode(ca.as_bytes());
    // A signed S3 request over HTTPS, verified against the CA: the script prints its status.
    let script = include_str!("rustfs_list_buckets.py");
    let answer = env
        .run_once(
            "oxploy-network",
            "python:3-alpine",
            &["python3", "-c", script],
            &[
                format!("CA_B64={ca_b64}"),
                "AWS_ACCESS_KEY_ID=tlsapp".to_owned(),
                format!("AWS_SECRET_ACCESS_KEY={DB_PASSWORD}"),
            ],
        )
        .await
        .unwrap_or_default();
    env.is(
        "an S3 client over https with the CA lists buckets",
        answer.contains("STATUS 200"),
        || answer.clone(),
    );
    let healthy = env.container_health("tls-rustfs").await?;
    env.is(
        "the rustfs probe stays healthy over https",
        healthy.as_deref() == Some("healthy"),
        || format!("it was {healthy:?}"),
    );
    delete_database(env, api, DatabaseKind::Rustfs, &id, "tls-rustfs").await
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "db-tls").await?;
        let environment = project_environment(env, &api, &project).await?;
        if let Err(failure) = postgres_tls(env, &api, &environment).await {
            env.fail("postgres tls", &failure.message);
        }
        if let Err(failure) = dragonfly_tls(env, &api, &environment).await {
            env.fail("dragonfly tls", &failure.message);
        }
        if let Err(failure) = clickhouse_tls(env, &api, &environment).await {
            env.fail("clickhouse tls", &failure.message);
        }
        if let Err(failure) = libsql_tls(env, &api, &environment).await {
            env.fail("libsql tls", &failure.message);
        }
        if let Err(failure) = rustfs_tls(env, &api, &environment).await {
            env.fail("rustfs tls", &failure.message);
        }
        Ok(())
    })
}
