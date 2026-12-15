//! Passwords that follow a change (P07.S08, P07.S13, P07.S14, P07.S16, P07.S19).
//!
//! A ClickHouse database whose user is `my_user` starts and lets a client in as that user;
//! after `change-password` to a password with a backslash it lets a client in with that
//! password and neither the doubled one nor the old one, and its container is healthy again
//! with no deploy. A MySQL database created with a backslash and a quote in its passwords
//! keeps them from its first deploy. A Redis password change leaves its container healthy.

use std::time::Duration;

use futures_util::future::BoxFuture;

use super::steps::{
    DB_PASSWORD, accepted, delete_database, deploy_database, project, project_environment,
    wait_database_done, wait_database_redeployed,
};
use crate::Failure;
use crate::api::{ApiClient, CreateDatabase, DatabaseKind};
use crate::env::Env;

/// Wait until the container `name` reads healthy again, within about a minute.
async fn healthy_again(env: &Env, name: &str) -> bool {
    env.wait_for(20, Duration::from_secs(3), || {
        let env: &Env = env;
        async move {
            env.container_health(name)
                .await
                .is_ok_and(|health| health.as_deref() == Some("healthy"))
        }
    })
    .await
}

/// One ClickHouse statement in `name` as `my_user` with `password`, its answer trimmed.
async fn ch_query(
    env: &Env,
    name: &str,
    password: &str,
    statement: &str,
) -> Result<String, String> {
    let argv = [
        "clickhouse-client".to_owned(),
        "--user".to_owned(),
        "my_user".to_owned(),
        "--password".to_owned(),
        password.to_owned(),
        "--database".to_owned(),
        "app".to_owned(),
        "--query".to_owned(),
        statement.to_owned(),
    ];
    let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
    let result = env.exec_in(name, &[], &cmd).await.map_err(|error| error.message)?;
    if result.succeeded() { Ok(result.stdout.trim().to_owned()) } else { Err(result.output()) }
}
/// ClickHouse with a `my_user` name and a backslash password change (P07.S13, P07.S19).
async fn clickhouse(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("clickhouse: my_user and a backslash password");
    let name = "health-clickhouse";
    let request = CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_name: Some("app".to_owned()),
        database_user: Some("my_user".to_owned()),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        ..CreateDatabase::default()
    };
    let id = deploy_database(env, api, DatabaseKind::Clickhouse, &request).await?;
    let done = wait_database_done(env, api, DatabaseKind::Clickhouse, &id).await;
    env.is("the deploy ends done", done, || String::from("it did not end done"));
    let written = ch_query(
        env,
        name,
        DB_PASSWORD,
        "create table keeps (x Int32) engine = MergeTree order by x",
    )
    .await;
    env.is("my_user writes in its database", written.is_ok(), || {
        written.clone().err().unwrap_or_default()
    });
    let inserted = ch_query(env, name, DB_PASSWORD, "insert into keeps values (42)").await;
    env.is("my_user inserts the row", inserted.is_ok(), || {
        inserted.clone().err().unwrap_or_default()
    });

    let changed = api.change_database_password(DatabaseKind::Clickhouse, &id, "Chan\\ged1").await?;
    accepted("the backslash password change", &changed)?;
    let users = env
        .exec_in(name, &[], &["sh", "-c", "cat /etc/clickhouse-server/users.d/default-user.xml"])
        .await
        .unwrap_or_default();
    env.is(
        "the users.d file holds the changed password (diagnostic)",
        users.stdout.contains("Chan\\ged1"),
        || users.output(),
    );
    let healthy = healthy_again(env, name).await;
    env.is("the container is healthy again with no deploy", healthy, || {
        String::from("it did not read healthy within a minute of the change")
    });
    let read = ch_query(env, name, "Chan\\ged1", "select x from keeps").await;
    if read.is_err() {
        let retry = env
            .exec_in(
                name,
                &[],
                &[
                    "sh",
                    "-c",
                    "kill -HUP 1; sleep 3; clickhouse-client --user my_user --password \"Chan\\\\ged1\" --database app --query 'select x from keeps'",
                ],
            )
            .await
            .unwrap_or_default();
        env.is(
            "the backslash password after a manual reload (diagnostic)",
            retry.succeeded(),
            || retry.output(),
        );
    }
    env.is("the backslash password is accepted", read.as_deref() == Ok("42"), || {
        format!("it was {read:?}")
    });
    let doubled = ch_query(env, name, "Chan\\\\ged1", "select x from keeps").await;
    env.is("the doubled backslash is refused", doubled.is_err(), || {
        String::from("the row was read with the doubled password")
    });
    let old = ch_query(env, name, DB_PASSWORD, "select x from keeps").await;
    env.is("the old password is refused", old.is_err(), || {
        String::from("the row was read with the old password")
    });
    delete_database(env, api, DatabaseKind::Clickhouse, &id, name).await
}

/// MySQL keeps the passwords it was given at its first start (P07.S14).
async fn mysql_first_password(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
) -> Result<(), Failure> {
    env.section("mysql: a first password with a backslash and a quote");
    let name = "health-mysql";
    let app_password = "S3cret\\Pw'1";
    let request = CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_name: Some("app".to_owned()),
        database_user: Some("app".to_owned()),
        database_password: app_password.to_owned(),
        database_root_password: Some("R00t\\Pw'1".to_owned()),
        environment_id: environment.to_owned(),
        ..CreateDatabase::default()
    };
    let id = deploy_database(env, api, DatabaseKind::Mysql, &request).await?;
    let done = wait_database_done(env, api, DatabaseKind::Mysql, &id).await;
    env.is("the deploy ends done", done, || String::from("it did not end done"));
    let query = |password: &str, statement: &str| {
        let argv = [
            "mysql",
            "-h",
            "127.0.0.1",
            "-u",
            "app",
            &format!("-p{password}"),
            "app",
            "-N",
            "-B",
            "-e",
            statement,
        ];
        (argv.iter().map(|part| part.to_string()).collect::<Vec<_>>(), format!("-p{password}"))
    };
    let (argv, _owned) = query(app_password, "select 1");
    let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
    let first = env.exec_in(name, &[], &cmd).await.unwrap_or_default();
    env.is(
        "the client is in with the backslash-and-quote password from the first deploy",
        first.succeeded(),
        || first.output(),
    );
    let (argv, _owned) =
        query(app_password, "create table keeps(x int); insert into keeps values (42)");
    let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
    let written = env.exec_in(name, &[], &cmd).await.unwrap_or_default();
    env.is("a row is written with that password", written.succeeded(), || written.output());
    // The escape the image used to read is not the password.
    let (argv, _owned) = query("S3cretPw'1", "select x from keeps");
    let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
    let escaped = env.exec_in(name, &[], &cmd).await.unwrap_or_default();
    env.is("the unescaped password is refused", !escaped.succeeded(), || escaped.output());
    let response = api.rebuild_database(DatabaseKind::Mysql, &id, Duration::from_mins(15)).await?;
    accepted("the mysql redeploy", &response)?;
    let done = wait_database_redeployed(env, api, DatabaseKind::Mysql, &id).await;
    env.is("the redeploy ends done", done, || String::from("it did not end done"));
    let (argv, _owned) = query(app_password, "select x from keeps");
    let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
    let kept = env.exec_in(name, &[], &cmd).await.unwrap_or_default();
    env.is(
        "the row is read with that password after the redeploy",
        kept.succeeded() && kept.stdout.trim() == "42",
        || kept.output(),
    );
    delete_database(env, api, DatabaseKind::Mysql, &id, name).await
}

/// Redis stays healthy through a password change (P07.S08).
async fn redis(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("redis: healthy through a password change");
    let name = "health-redis";
    let request = CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        ..CreateDatabase::default()
    };
    let id = deploy_database(env, api, DatabaseKind::Redis, &request).await?;
    let done = wait_database_done(env, api, DatabaseKind::Redis, &id).await;
    env.is("the deploy ends done", done, || String::from("it did not end done"));
    let changed = api.change_database_password(DatabaseKind::Redis, &id, "N3wPassw0rd1").await?;
    accepted("the redis password change", &changed)?;
    let healthy = healthy_again(env, name).await;
    env.is("the container is healthy again with no deploy", healthy, || {
        String::from("it did not read healthy within a minute of the change")
    });
    let fresh = env
        .exec_in(name, &["REDISCLI_AUTH=N3wPassw0rd1".to_owned()], &["redis-cli", "ping"])
        .await
        .unwrap_or_default();
    env.is("the new password pings", fresh.output().contains("PONG"), || fresh.output());
    let stale = env
        .exec_in(name, &[format!("REDISCLI_AUTH={DB_PASSWORD}")], &["redis-cli", "ping"])
        .await
        .unwrap_or_default();
    env.is("the old password is refused", !stale.output().contains("PONG"), || stale.output());
    delete_database(env, api, DatabaseKind::Redis, &id, name).await
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "password-health").await?;
        let environment = project_environment(env, &api, &project).await?;
        if let Err(failure) = clickhouse(env, &api, &environment).await {
            env.fail("clickhouse password health", &failure.message);
        }
        if let Err(failure) = mysql_first_password(env, &api, &environment).await {
            env.fail("mysql first password", &failure.message);
        }
        if let Err(failure) = redis(env, &api, &environment).await {
            env.fail("redis password health", &failure.message);
        }
        Ok(())
    })
}
