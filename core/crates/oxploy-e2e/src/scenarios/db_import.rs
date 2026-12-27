//! Importing a dump into a database (P07.S05), and what happens to a staged dump that no
//! import will read (P07.S09, P07.S12).
//!
//! A dump taken from one database imports into a new one and the row count matches, on
//! PostgreSQL, MySQL and SQLite. An import into a database that holds something ends without
//! `overwrite`, and with it replaces what the dump names. An import cancelled while its dump
//! is still streaming leaves nothing under `imports/`, and a staged file no job names and
//! nothing has written for over an hour goes at the next sweep while a fresh one stays.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::steps::{
    DB_PASSWORD, accepted, delete_database, deploy_database, project, project_environment,
    wait_database_done,
};
use crate::Failure;
use crate::api::{ApiClient, CreateDatabase, DatabaseKind};
use crate::env::Env;

/// The root password of the MySQL-family databases of this scenario.
const ROOT_PASSWORD: &str = "R00tPw123";

/// A database as this scenario creates it, with its source rows written by the caller.
fn request(kind: DatabaseKind, name: &str, environment: &str) -> CreateDatabase {
    let mut request = CreateDatabase {
        name: name.to_owned(),
        app_name: name.to_owned(),
        database_password: DB_PASSWORD.to_owned(),
        environment_id: environment.to_owned(),
        ..CreateDatabase::default()
    };
    match kind {
        DatabaseKind::Mysql | DatabaseKind::Mariadb => {
            request.database_name = Some("app".to_owned());
            request.database_user = Some("app".to_owned());
            request.database_root_password = Some(ROOT_PASSWORD.to_owned());
        }
        DatabaseKind::Postgres => {
            request.database_name = Some("app".to_owned());
            request.database_user = Some("app".to_owned());
        }
        DatabaseKind::Sqlite => {
            request.database_name = Some("app".to_owned());
        }
        _ => {}
    }
    request
}

/// Run one client statement in `name` as `app`, its answer trimmed.
async fn run_sql(
    env: &Env,
    kind: DatabaseKind,
    name: &str,
    statement: &str,
) -> Result<String, String> {
    let (variables, argv): (Vec<String>, Vec<String>) = match kind {
        DatabaseKind::Postgres => (
            vec![format!("PGPASSWORD={DB_PASSWORD}")],
            ["psql", "-h", "127.0.0.1", "-U", "app", "-d", "app", "-X", "-Atc", statement]
                .iter()
                .map(|part| part.to_string())
                .collect(),
        ),
        DatabaseKind::Mysql => (
            Vec::new(),
            [
                "mysql",
                "-h",
                "127.0.0.1",
                "-u",
                "app",
                &format!("-p{DB_PASSWORD}"),
                "app",
                "-N",
                "-B",
                "-e",
                statement,
            ]
            .iter()
            .map(|part| part.to_string())
            .collect(),
        ),
        DatabaseKind::Sqlite => (
            Vec::new(),
            ["sqlite3", "/var/lib/sqlite/app", statement]
                .iter()
                .map(|part| part.to_string())
                .collect(),
        ),
        other => return Err(format!("no client for {}", other.as_str())),
    };
    let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
    let result = env.exec_in(name, &variables, &cmd).await.map_err(|error| error.message)?;
    if result.succeeded() { Ok(result.stdout.trim().to_owned()) } else { Err(result.output()) }
}
/// The dump of the database `name`, as its own tool prints it in text form.
async fn dump_of(env: &Env, kind: DatabaseKind, name: &str) -> Result<String, Failure> {
    let (variables, argv): (Vec<String>, Vec<&str>) = match kind {
        DatabaseKind::Postgres => (
            vec![format!("PGPASSWORD={DB_PASSWORD}")],
            vec!["pg_dump", "-h", "127.0.0.1", "-U", "app", "-d", "app", "--clean", "--if-exists"],
        ),
        DatabaseKind::Mysql => (
            vec![format!("MYSQL_PWD={DB_PASSWORD}")],
            vec!["mysqldump", "-h", "127.0.0.1", "-u", "app", "app"],
        ),
        DatabaseKind::Sqlite => (Vec::new(), vec!["sqlite3", "/var/lib/sqlite/app", ".dump"]),
        other => return Err(Failure::new(format!("no dump tool call for {}", other.as_str()))),
    };
    let result =
        env.exec_in(name, &variables, &argv).await.map_err(|error| Failure::new(error.message))?;
    if result.succeeded() && !result.stdout.is_empty() {
        Ok(result.stdout)
    } else {
        Err(Failure::new(format!("the dump of {name} printed nothing usable")))
    }
}

/// Wait until job `job_id` ends, as its status reads (`done`, `failed`, `cancelled`), or
/// `timeout` when it never does.
async fn wait_job(env: &Env, api: &ApiClient, job_id: &str, rounds: usize) -> String {
    let _ = env;
    let mut status = String::from("timeout");
    for _ in 0..rounds {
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

/// One engine's import: a dump from a source database into a new one, the row count matching,
/// the overwrite guard holding, and an overwrite replacing only what the dump names.
async fn one_engine(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
    kind: DatabaseKind,
    source_name: &str,
    target_name: &str,
) -> Result<(), Failure> {
    let slug = kind.as_str();
    env.section(&format!("{slug}: import a dump"));
    let source = deploy_database(env, api, kind, &request(kind, source_name, environment)).await?;
    let done = wait_database_done(env, api, kind, &source).await;
    env.is(&format!("{slug}: the source deploy ends done"), done, || String::from("it did not"));
    let written = run_sql(
        env,
        kind,
        source_name,
        "drop table if exists keeps; create table keeps(x int); insert into keeps values (42)",
    )
    .await;
    env.is(&format!("{slug}: a row is written to the source"), written.is_ok(), || {
        written.clone().err().unwrap_or_default()
    });
    let dump = dump_of(env, kind, source_name).await?;

    let target = deploy_database(env, api, kind, &request(kind, target_name, environment)).await?;
    let done = wait_database_done(env, api, kind, &target).await;
    env.is(&format!("{slug}: the target deploy ends done"), done, || String::from("it did not"));

    let response = api.import_database(kind, &target, dump.as_bytes(), false).await?;
    accepted(&format!("the import into the new {slug} database"), &response)?;
    let job_id = response
        .decode::<Value>()
        .ok()
        .and_then(|body| body.get("job_id").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let ended = wait_job(env, api, &job_id, 100).await;
    env.eq(&format!("{slug}: the import job ends done"), &ended, &"done".to_owned());
    let counted = run_sql(env, kind, target_name, "select count(*) from keeps").await;
    env.is(
        &format!("{slug}: the row count matches ({counted:?})"),
        counted.as_deref() == Ok("1"),
        || format!("it was {counted:?}"),
    );

    // Without `overwrite` the same dump is refused by the job, and nothing changes.
    let response = api.import_database(kind, &target, dump.as_bytes(), false).await?;
    accepted(&format!("the guarded import into the {slug} database"), &response)?;
    let job_id = response
        .decode::<Value>()
        .ok()
        .and_then(|body| body.get("job_id").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let ended = wait_job(env, api, &job_id, 100).await;
    env.eq(
        &format!("{slug}: an import into a full database ends failed"),
        &ended,
        &"failed".to_owned(),
    );
    let counted = run_sql(env, kind, target_name, "select count(*) from keeps").await;
    env.is(
        &format!("{slug}: the guarded import changed nothing"),
        counted.as_deref() == Ok("1"),
        || format!("it was {counted:?}"),
    );

    // With `overwrite` the dump replaces what it names: still one row, not two.
    let response = api.import_database(kind, &target, dump.as_bytes(), true).await?;
    accepted(&format!("the overwrite import into the {slug} database"), &response)?;
    let job_id = response
        .decode::<Value>()
        .ok()
        .and_then(|body| body.get("job_id").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let ended = wait_job(env, api, &job_id, 100).await;
    env.eq(&format!("{slug}: the overwrite import ends done"), &ended, &"done".to_owned());
    let counted = run_sql(env, kind, target_name, "select count(*) from keeps").await;
    env.is(
        &format!("{slug}: the overwrite replaced, not appended"),
        counted.as_deref() == Ok("1"),
        || format!("it was {counted:?}"),
    );

    delete_database(env, api, kind, &target, target_name).await?;
    delete_database(env, api, kind, &source, source_name).await
}

const PG_IMPORT_SESSIONS: &str =
    "select count(*) from pg_stat_activity where application_name like 'oxploy-import-%'";

/// A big plain-SQL dump: enough rows that its import is still streaming when it is cancelled.
fn big_dump() -> String {
    let mut dump = String::from("create table big(x int);\n");
    for value in 0..400_000 {
        use std::fmt::Write as _;
        let _ = writeln!(dump, "insert into big values ({value});");
    }
    dump
}

/// An import cancelled while it runs leaves nothing under `imports/` (P07.S09).
async fn cancelled_import(
    env: &mut Env,
    api: &ApiClient,
    environment: &str,
) -> Result<(), Failure> {
    env.section("postgres: an import cancelled from the queue");
    let name = "import-cancel";
    let id = deploy_database(
        env,
        api,
        DatabaseKind::Postgres,
        &request(DatabaseKind::Postgres, name, environment),
    )
    .await?;
    let done = wait_database_done(env, api, DatabaseKind::Postgres, &id).await;
    env.is("the deploy ends done", done, || String::from("it did not end done"));
    for when in [CancelAt::Once, CancelAt::Streaming] {
        cancel_an_import(env, api, &id, name, when).await?;
    }
    delete_database(env, api, DatabaseKind::Postgres, &id, name).await
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CancelAt {
    Once,
    Streaming,
}

async fn cancel_an_import(
    env: &mut Env,
    api: &ApiClient,
    id: &str,
    name: &str,
    when: CancelAt,
) -> Result<(), Failure> {
    let imports = imports_dir(env);
    let response =
        api.import_database(DatabaseKind::Postgres, id, big_dump().as_bytes(), true).await?;
    accepted("the big import", &response)?;
    let job_id = response
        .decode::<Value>()
        .ok()
        .and_then(|body| body.get("job_id").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    if when == CancelAt::Streaming {
        let seen = PG_IMPORT_SESSIONS;
        let mut streaming = false;
        for _ in 0..60 {
            if run_sql(env, DatabaseKind::Postgres, name, seen).await.as_deref() == Ok("1") {
                streaming = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        env.is("the import is writing", streaming, || String::from("no session of it was seen"));
    }
    let cancelled = api.cancel_task(&job_id).await?;
    env.is("the cancel is accepted", (200..300).contains(&cancelled.code()), || {
        cancelled.problem()
    });
    let ended = wait_job(env, api, &job_id, 100).await;
    env.is(
        "the cancelled import does not end done",
        matches!(ended.as_str(), "cancelled" | "failed"),
        || format!("it ended {ended}"),
    );
    let left = staged_files(&imports);
    env.is("nothing is left under imports/", left.is_empty(), || format!("left behind: {left:?}"));
    let tables = "select count(*) from pg_tables where schemaname = 'public'";
    let held = run_sql(env, DatabaseKind::Postgres, name, tables).await;
    env.is("the cancelled import wrote nothing", held.as_deref() == Ok("0"), || {
        format!("the tables of the database: {held:?}")
    });
    Ok(())
}

/// `imports/` of the data directory of the server under test.
fn imports_dir(env: &Env) -> PathBuf {
    env.work_dir().join("data").join("imports")
}

/// The files under `dir`, by name.
fn staged_files(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir).map_or_else(
        |_| Vec::new(),
        |entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        },
    )
}

/// A staged file nothing writes any more goes at the next sweep; one just written stays
/// (P07.S12).
async fn stale_staged(env: &mut Env) -> Result<(), Failure> {
    env.section("imports/: a staged dump whose request died");
    let dir = imports_dir(env);
    std::fs::create_dir_all(&dir).map_err(|error| Failure::new(error.to_string()))?;
    let stale = dir.join("01stale.dump");
    std::fs::write(&stale, b"a dump whose upload died")
        .map_err(|error| Failure::new(error.to_string()))?;
    let times = std::fs::FileTimes::new().set_modified(SystemTime::now() - Duration::from_hours(2));
    std::fs::File::options()
        .write(true)
        .open(&stale)
        .map_err(|error| Failure::new(error.to_string()))?
        .set_times(times)
        .map_err(|error| Failure::new(error.to_string()))?;
    let fresh = dir.join("02fresh.dump");
    std::fs::write(&fresh, b"an upload still streaming")
        .map_err(|error| Failure::new(error.to_string()))?;
    let swept = env.wait_for(30, Duration::from_secs(3), || async { !stale.exists() }).await;
    env.is("the stale staged dump goes at the sweep", swept, || {
        String::from("it was still there after ninety seconds of sweeps")
    });
    env.is("the fresh staged dump stays", fresh.exists(), || {
        String::from("a file written a moment before was removed")
    });
    let _ = std::fs::remove_file(&fresh);
    Ok(())
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "db-import").await?;
        let environment = project_environment(env, &api, &project).await?;
        if let Err(failure) = one_engine(
            env,
            &api,
            &environment,
            DatabaseKind::Postgres,
            "import-src-pg",
            "import-dst-pg",
        )
        .await
        {
            env.fail("postgres import", &failure.message);
        }
        if let Err(failure) = one_engine(
            env,
            &api,
            &environment,
            DatabaseKind::Mysql,
            "import-src-my",
            "import-dst-my",
        )
        .await
        {
            env.fail("mysql import", &failure.message);
        }
        if let Err(failure) = one_engine(
            env,
            &api,
            &environment,
            DatabaseKind::Sqlite,
            "import-src-lite",
            "import-dst-lite",
        )
        .await
        {
            env.fail("sqlite import", &failure.message);
        }
        if let Err(failure) = cancelled_import(env, &api, &environment).await {
            env.fail("cancelled import", &failure.message);
        }
        if let Err(failure) = stale_staged(env).await {
            env.fail("stale staged dump", &failure.message);
        }
        Ok(())
    })
}
