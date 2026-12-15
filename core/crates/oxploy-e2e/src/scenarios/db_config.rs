//! Custom args, a custom config file, init scripts and a flush (P07.S04).
//!
//! A stored extra arg reaches the running PostgreSQL process (`SHOW max_connections`), a
//! custom config file sets it another way, an init script makes a table on the first start
//! alone, a Redis flush needs its confirm and empties the database, and a MySQL config its
//! image refuses ends the deploy in `error` before anything is replaced.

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

/// A database of a scenario, by the name it is created and deployed under.
fn request(kind: DatabaseKind, name: &str, environment: &str) -> CreateDatabase {
    let mut request = CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        ..CreateDatabase::default()
    };
    match kind {
        DatabaseKind::Postgres
        | DatabaseKind::Mysql
        | DatabaseKind::Mariadb
        | DatabaseKind::Clickhouse => {
            request.database_name = Some("app".to_owned());
            request.database_user = Some("app".to_owned());
        }
        _ => {}
    }
    if kind == DatabaseKind::Mysql || kind == DatabaseKind::Mariadb {
        request.database_root_password = Some("R00tPw123".to_owned());
    }
    request
}

/// `statement` in the Postgres `name` as `app`, its answer trimmed.
async fn psql(env: &Env, name: &str, statement: &str) -> Result<String, String> {
    let cmd = ["psql", "-h", "127.0.0.1", "-U", "app", "-d", "app", "-X", "-Atc", statement];
    let result = env
        .exec_in(name, &[format!("PGPASSWORD={DB_PASSWORD}")], &cmd)
        .await
        .map_err(|error| error.message)?;
    if result.succeeded() { Ok(result.stdout.trim().to_owned()) } else { Err(result.output()) }
}

/// A stored `-c max_connections=200` reaches the running process.
async fn args_reach_process(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
) -> Result<(), Failure> {
    env.section("postgres: a stored extra argument");
    let name = "config-args";
    let created = request(DatabaseKind::Postgres, name, environment);
    let id = env.need_id(
        "postgres id",
        api.create_database(DatabaseKind::Postgres, &created).await.map(|answer| answer.id),
    )?;
    let response = api
        .update_database(
            DatabaseKind::Postgres,
            &id,
            json!({ "args": ["-c", "max_connections=200"] }),
        )
        .await?;
    accepted("the args update", &response)?;
    let response =
        api.deploy_database(DatabaseKind::Postgres, &id, Duration::from_mins(15)).await?;
    accepted("the deploy", &response)?;
    let done = wait_database_done(env, api, DatabaseKind::Postgres, &id).await;
    env.is("the deploy with the argument ends done", done, || String::from("it did not end done"));
    let shown = psql(env, name, "show max_connections").await;
    env.is(
        "SHOW max_connections is the stored argument's 200",
        shown.as_deref() == Ok("200"),
        || format!("it was {shown:?}"),
    );
    delete_database(env, api, DatabaseKind::Postgres, &id, name).await
}

/// A custom config file sets `max_connections` another way, and an init script makes its
/// table once, on the first start alone.
async fn config_and_init_script(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
) -> Result<(), Failure> {
    env.section("postgres: a custom config and an init script");
    let name = "config-file";
    let mut created = request(DatabaseKind::Postgres, name, environment);
    created.config = Some("max_connections = 202\n".to_owned());
    created.init_scripts = Some(json!([{
        "filename": "01-schema.sql",
        "content": "create table inited(x int); insert into inited values (7);",
    }]));
    let id = deploy_database(env, api, DatabaseKind::Postgres, &created).await?;
    let done = wait_database_done(env, api, DatabaseKind::Postgres, &id).await;
    env.is("the deploy with a config and an init script ends done", done, || {
        String::from("it did not end done")
    });
    let shown = psql(env, name, "show max_connections").await;
    env.is("SHOW max_connections is the config file's 202", shown.as_deref() == Ok("202"), || {
        format!("it was {shown:?}")
    });
    let inited = psql(env, name, "select x from inited").await;
    env.is("the init script's row is there", inited.as_deref() == Ok("7"), || {
        format!("it was {inited:?}")
    });
    // A redeploy does not run the script again: its row is still the only one.
    let response =
        api.rebuild_database(DatabaseKind::Postgres, &id, Duration::from_mins(15)).await?;
    accepted("the redeploy", &response)?;
    let done = wait_database_redeployed(env, api, DatabaseKind::Postgres, &id).await;
    env.is("the redeploy ends done", done, || String::from("it did not end done"));
    let rows = psql(env, name, "select count(*) from inited").await;
    env.is(
        "the init script ran once: still one row after the redeploy",
        rows.as_deref() == Ok("1"),
        || format!("it was {rows:?}"),
    );
    delete_database(env, api, DatabaseKind::Postgres, &id, name).await
}

/// A config MySQL refuses ends its deploy in `error`, checked before anything runs.
async fn refused_config(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("mysql: a refused config");
    let name = "config-refused";
    let mut created = request(DatabaseKind::Mysql, name, environment);
    created.config = Some("[mysqld]\nmax_connections = notanumber\n".to_owned());
    let id = deploy_database(env, api, DatabaseKind::Mysql, &created).await?;
    // The deploy is refused by the engine's own check, so it ends error and no container stands.
    let status = env
        .wait_for(200, Duration::from_secs(3), || async {
            api.database_status(DatabaseKind::Mysql, &id)
                .await
                .is_ok_and(|status| status == "error")
        })
        .await;
    env.is("the deploy with a refused config ends error", status, || {
        String::from("the deploy did not end error within ten minutes")
    });
    if env.container(name).await.ok().flatten().is_some() {
        let shown = env
            .exec_in(
                name,
                &[],
                &[
                    "sh",
                    "-c",
                    "ls -la /etc/mysql/ /etc/mysql/conf.d/ /etc/mysql/mysql.conf.d/ 2>&1; grep -rn includedir /etc/my.cnf /etc/mysql/my.cnf 2>/dev/null; echo ---FILE---; cat /etc/mysql/conf.d/oxploy.cnf; echo ---PRINTDEFAULTS---; mysqld --print-defaults 2>/dev/null | tr ' ' '\\n' | grep -i max_conn; echo ---VALIDATE---; mysqld --validate-config --user=mysql; echo validate-exit:$?",
                ],
            )
            .await
            .unwrap_or_default();
        env.is("mysql: diagnostic (conf.d in the running container)", false, || shown.output());
        let logs = env.container_logs(name, 30).await.unwrap_or_default();
        env.is("mysql: diagnostic container logs", false, || logs);
    }
    delete_database(env, api, DatabaseKind::Mysql, &id, name).await
}

/// A flush refuses without its confirm, and empties Redis with it.
async fn flush_redis(env: &mut Env, api: &ApiClient, environment: &str) -> Result<(), Failure> {
    env.section("redis: flush");
    let name = "config-flush";
    let created = request(DatabaseKind::Redis, name, environment);
    let id = deploy_database(env, api, DatabaseKind::Redis, &created).await?;
    let done = wait_database_done(env, api, DatabaseKind::Redis, &id).await;
    env.is("the redis deploy ends done", done, || String::from("it did not end done"));
    let auth = format!("REDISCLI_AUTH={DB_PASSWORD}");
    let set = env
        .exec_in(name, std::slice::from_ref(&auth), &["redis-cli", "set", "keeps", "42"])
        .await
        .unwrap_or_default();
    env.is("a key is written", set.succeeded(), || set.output());
    let refused = api.flush_database(DatabaseKind::Redis, &id, false).await?;
    env.eq("a flush without its confirm answers 422", &refused.code(), &422);
    let kept = env
        .exec_in(name, std::slice::from_ref(&auth), &["redis-cli", "get", "keeps"])
        .await
        .unwrap_or_default();
    env.eq("the key is still there", &kept.stdout.trim(), &"42");
    let flushed = api.flush_database(DatabaseKind::Redis, &id, true).await?;
    env.eq("a confirmed flush answers 200", &flushed.code(), &200);
    let gone = env.exec_in(name, &[auth], &["redis-cli", "get", "keeps"]).await.unwrap_or_default();
    env.is("the flush emptied the database", !gone.stdout.contains("42"), || gone.output());
    delete_database(env, api, DatabaseKind::Redis, &id, name).await
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "db-config").await?;
        let environment = project_environment(env, &api, &project).await?;
        if let Err(failure) = args_reach_process(env, &api, &environment).await {
            env.fail("args", &failure.message);
        }
        if let Err(failure) = config_and_init_script(env, &api, &environment).await {
            env.fail("config and init", &failure.message);
        }
        if let Err(failure) = refused_config(env, &api, &environment).await {
            env.fail("refused config", &failure.message);
        }
        if let Err(failure) = flush_redis(env, &api, &environment).await {
            env.fail("flush", &failure.message);
        }
        Ok(())
    })
}
