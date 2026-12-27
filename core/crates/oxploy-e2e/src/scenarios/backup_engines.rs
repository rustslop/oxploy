//! Backup and restore of the MySQL, MariaDB and MongoDB engines through the
//! queue (P02.S16, P02.S19, P02.S20, P02.S21, P02.S22).
//!
//! Each engine is deployed with a non-default application user whose
//! password holds a single quote. By hand and by schedule, its dump reaches
//! S3 (MySQL dumps as root, the others as their application user); dropping
//! the data and restoring brings it back, binary data included. While a
//! dump or a restore runs, no password and no MYSQL_PWD appears on a host
//! command line, and the MongoDB password config file never remains in the
//! container, after a passing run or a failing one.

use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::{DATABASE_DEPLOY, deploy_database, project, s3_answers};
use crate::Failure;
use crate::api::{ApiClient, CreateBackup, CreateDatabase, CreateDestination, DatabaseKind};
use crate::env::Env;

/// The bucket the backups go to on the S3 server.
const BUCKET: &str = "e2e-engines";

/// The non-default application user of every engine.
const USER: &str = "appuser";

/// Every application user's password: it holds a single quote.
const PW: &str = "S3cret'Pw1";

/// The superuser password of the MySQL-family engines: also quoted.
const ROOT_PW: &str = "R00t'Pw99";

/// The database the MySQL-family engines hold.
const DATABASE: &str = "app";

/// One engine under test.
#[derive(Debug, Clone, Copy)]
struct Engine {
    kind: DatabaseKind,
    /// The API slug of its manual backup route and backup `service_type`.
    slug: &'static str,
    /// Its service and container name.
    name: &'static str,
    /// Whether a backup by schedule is also asked for (P02.S16).
    scheduled: bool,
}

const ENGINES: [Engine; 3] = [
    Engine { kind: DatabaseKind::Mysql, slug: "mysql", name: "engmysql", scheduled: true },
    Engine { kind: DatabaseKind::Mariadb, slug: "mariadb", name: "engmariadb", scheduled: true },
    Engine { kind: DatabaseKind::Mongo, slug: "mongo", name: "engmongo", scheduled: false },
];

impl Engine {
    /// The create-database request for this engine.
    fn request(&self, environment: &str) -> CreateDatabase {
        CreateDatabase {
            name: self.name.to_owned(),
            app_name: self.name.to_owned(),
            database_name: (self.kind != DatabaseKind::Mongo).then(|| DATABASE.to_owned()),
            database_user: Some(USER.to_owned()),
            database_password: PW.to_owned(),
            database_root_password: matches!(
                self.kind,
                DatabaseKind::Mysql | DatabaseKind::Mariadb
            )
            .then(|| ROOT_PW.to_owned()),
            environment_id: environment.to_owned(),
            ..CreateDatabase::default()
        }
    }

    /// The database a backup of this engine dumps.
    fn database(&self) -> &'static str {
        if self.kind == DatabaseKind::Mongo { self.name } else { DATABASE }
    }

    /// Run one statement in the engine's own container as its application
    /// user. Returns what the client printed, or why it refused, without
    /// the password.
    async fn query(&self, env: &Env, statement: &str) -> Result<String, String> {
        let argv: Vec<String> = match self.kind {
            DatabaseKind::Mysql | DatabaseKind::Mariadb => {
                let client = if self.kind == DatabaseKind::Mysql { "mysql" } else { "mariadb" };
                vec![
                    client.into(),
                    "-h".into(),
                    "127.0.0.1".into(),
                    "-u".into(),
                    USER.into(),
                    format!("-p{PW}"),
                    DATABASE.into(),
                    "-N".into(),
                    "-B".into(),
                    "-e".into(),
                    statement.to_owned(),
                ]
            }
            DatabaseKind::Mongo => {
                vec![
                    "mongosh".into(),
                    "-u".into(),
                    USER.into(),
                    "-p".into(),
                    PW.into(),
                    "--authenticationDatabase".into(),
                    "admin".into(),
                    "--quiet".into(),
                    "--eval".into(),
                    format!("const d=db.getSiblingDB('{name}'); {statement}", name = self.name),
                ]
            }
            _ => Vec::new(),
        };
        let cmd: Vec<&str> = argv.iter().map(String::as_str).collect();
        let result = env
            .exec_in(self.name, &[], &cmd)
            .await
            .map_err(|e| format!("the client could not run: {e}"))?;
        if result.succeeded() {
            Ok(result.stdout.trim_end().to_owned())
        } else {
            Err(result
                .output()
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("refused")
                .chars()
                .take(200)
                .collect())
        }
    }

    /// Whether the engine answers a trivial statement as its user.
    async fn ready(&self, env: &Env) -> bool {
        let statement = if self.kind == DatabaseKind::Mongo {
            concat!("d.adminCommand(", "{", "ping:1", "}).ok")
        } else {
            "select 1"
        };
        self.query(env, statement).await.is_ok_and(|out| out.contains('1'))
    }

    /// Write the row, the binary blob and a table big enough for the dump
    /// to still be running while the scenario looks at process lists.
    async fn write_data(&self, env: &Env) -> Result<(), String> {
        match self.kind {
            DatabaseKind::Mongo => {
                self.query(env, "d.keeps.drop(); d.keeps.insertOne({x: 42}); d.blobs.drop(); d.blobs.insertOne({b: BinData(0, '3q2+7wD/')}); d.big.drop(); for (let i = 0; i < 60000; i++) { d.big.insertOne({n: i, p: 'x'.repeat(400)}); } print('done')").await.map(|_| ())
            }
            _ => {
                self.query(env, "drop table if exists keeps; create table keeps(x int); insert into keeps values (42); drop table if exists blobs; create table blobs(b blob); insert into blobs values (X'DEADBEEF00FF'); drop table if exists big; create table big as select (a.n*10000+b.n*1000+c.n*100+d.n*10+e.n) as n, repeat('x', 400) as payload from (select 0 n union select 1 union select 2 union select 3 union select 4 union select 5 union select 6 union select 7 union select 8 union select 9) a cross join (select 0 n union select 1 union select 2 union select 3 union select 4 union select 5 union select 6 union select 7 union select 8 union select 9) b cross join (select 0 n union select 1 union select 2 union select 3 union select 4 union select 5 union select 6 union select 7 union select 8 union select 9) c cross join (select 0 n union select 1 union select 2 union select 3 union select 4 union select 5 union select 6 union select 7 union select 8 union select 9) d cross join (select 0 n union select 1 union select 2 union select 3 union select 4 union select 5 union select 6 union select 7 union select 8 union select 9) e").await.map(|_| ())
            }
        }
    }

    /// Read the row and the blob back, as `42` and its hex.
    async fn read_back(&self, env: &Env) -> Result<(String, String), String> {
        if self.kind == DatabaseKind::Mongo {
            let row =
                self.query(env, "const r = d.keeps.findOne(); print(r ? r.x : 'none')").await?;
            let blob = self
                .query(env, "const r = d.blobs.findOne(); print(r ? r.b.toString('hex') : 'none')")
                .await?;
            Ok((row, blob))
        } else {
            let row = self.query(env, "select x from keeps").await?;
            let blob = self.query(env, "select hex(b) from blobs").await?;
            Ok((row, blob))
        }
    }

    /// Drop the written data, so only a restore can bring it back.
    async fn drop_data(&self, env: &Env) {
        if self.kind == DatabaseKind::Mongo {
            let _ = self.query(env, "d.keeps.drop(); d.blobs.drop()").await;
        } else {
            let _ = self.query(env, "drop table if exists keeps; drop table if exists blobs").await;
        }
    }
}

/// The status of one task.
async fn task_status(api: &ApiClient, job_id: &str) -> Option<String> {
    api.get(&format!("tasks/{job_id}"))
        .await
        .ok()?
        .decode::<Value>()
        .ok()?
        .get("status")?
        .as_str()
        .map(str::to_owned)
}

/// The error of one task, when it failed.
async fn task_error(api: &ApiClient, job_id: &str) -> Option<String> {
    api.get(&format!("tasks/{job_id}"))
        .await
        .ok()?
        .decode::<Value>()
        .ok()?
        .get("error")?
        .as_str()
        .map(str::to_owned)
}

/// Whether a task reached `status`.
async fn wait_status(
    env: &Env,
    api: &ApiClient,
    job_id: &str,
    status: &str,
    rounds: usize,
) -> bool {
    env.wait_for(rounds, Duration::from_secs(2), || async {
        task_status(api, job_id).await.as_deref() == Some(status)
    })
    .await
}

/// Watch process lists while a job runs: on this host, and in the engine's
/// container. Returns whether a password was ever seen on a command line.
async fn leak_seen(env: &Env, api: &ApiClient, job_id: &str, engine: &Engine) -> Option<String> {
    for _ in 0..900 {
        if matches!(
            task_status(api, job_id).await.as_deref(),
            Some("done" | "failed" | "cancelled")
        ) {
            break;
        }
        for password in [PW, ROOT_PW, "MYSQL_PWD"] {
            if let Some(line) = env.host_ps_line(password) {
                return Some(format!("host ps: {line}"));
            }
        }
        if let Ok(result) = env.exec_in(engine.name, &[], &["ps", "-eo", "args"]).await {
            let out = result.output();
            for password in [PW, ROOT_PW, "MYSQL_PWD"] {
                if let Some(line) = out.lines().find(|l| l.contains(password)) {
                    return Some(format!(
                        "container ps: {}",
                        line.replace(password, "***").chars().take(300).collect::<String>()
                    ));
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    None
}

/// Whether a MongoDB password config file is left in the container.
async fn mongo_config_left(env: &Env, engine: &Engine) -> bool {
    if engine.kind != DatabaseKind::Mongo {
        return false;
    }
    env.exec_in(engine.name, &[], &["ls", "/tmp"])
        .await
        .is_ok_and(|result| result.output().contains("oxploy-mongo"))
}

/// One engine, end to end. A failure is recorded and the next engine still
/// runs, as in db_lifecycle.
async fn run_engine(
    env: &mut Env,
    api: &ApiClient,
    engine: &Engine,
    environment: &str,
    destination: &str,
) -> Result<(), Failure> {
    let slug = engine.slug;
    env.section(&format!("{slug}: deploy with a quoted password"));
    let id = deploy_database(env, api, engine.kind, &engine.request(environment)).await?;
    let ready = env.wait_for(100, Duration::from_secs(3), || engine.ready(env)).await;
    env.is(&format!("{slug}: answers as its non-default user"), ready, || {
        String::from("the client never answered")
    });
    let written = engine.write_data(env).await;
    env.is(&format!("{slug}: a row and a blob are written"), written.is_ok(), || {
        written.err().unwrap_or_default()
    });
    let (row, blob) = engine.read_back(env).await.unwrap_or_default();
    env.eq(&format!("{slug}: the row is there before the backup"), row.as_str(), "42");
    env.is(
        &format!("{slug}: the blob is there before the backup"),
        blob.eq_ignore_ascii_case("DEADBEEF00FF"),
        || format!("it read {blob:?}"),
    );

    let backup = env.need_id(
        &format!("{slug} backup id"),
        api.create_backup(&CreateBackup {
            service_type: slug.to_owned(),
            service_id: id.clone(),
            database: Some(engine.database().to_owned()),
            schedule: Some(if engine.scheduled { "* * * * *" } else { "0 3 * * *" }.to_owned()),
            retention: Some(3),
            destination_id: Some(destination.to_owned()),

            wal_archiving: None,
            replica_destination_id: None,
            service_name: None,
            compression_cpu_percentage: None,
            include_encryption_key: None,
        })
        .await
        .map(|a| a.id),
    )?;

    env.section(&format!("{slug}: a backup by hand"));
    let manual = api.post(&format!("backups/{backup}/manual/{slug}"), json!({})).await?;
    env.eq(&format!("{slug}: the manual backup is asked for"), &manual.code(), &200);
    let job_id = env.need(
        "the manual backup job id",
        manual
            .decode::<Value>()
            .ok()
            .and_then(|b| b.get("job_id").and_then(Value::as_str).map(str::to_owned)),
    )?;
    let leaked = leak_seen(env, api, &job_id, engine).await;
    let ended = task_status(api, &job_id).await;
    let ended_error = task_error(api, &job_id).await;
    env.is(
        &format!("{slug}: the manual backup ends done"),
        ended.as_deref() == Some("done"),
        || format!("it is {ended:?}: {ended_error:?}"),
    );
    env.is(
        &format!("{slug}: no password on a host command line during the dump"),
        leaked.is_none(),
        || leaked.clone().unwrap_or_default(),
    );
    let leftover = mongo_config_left(env, engine).await;
    env.is(&format!("{slug}: no password config file is left after the dump"), !leftover, || {
        String::from("/tmp still holds one")
    });
    let files = api.backup_files(&backup).await;
    let total = files.map_or(0, |f| f.total);
    env.is(&format!("{slug}: the dump reached S3"), total >= 1, || {
        format!("S3 holds {total} files")
    });

    if engine.scheduled {
        env.section(&format!("{slug}: a backup by its schedule"));
        let fired = env
            .wait_for(75, Duration::from_secs(2), || async {
                let all = api
                    .get(&format!("tasks?kind=backup&actor_id={backup}&per_page=50"))
                    .await
                    .ok()
                    .and_then(|a| a.decode::<Value>().ok());
                all.and_then(|b| b.get("data")?.as_array().cloned()).unwrap_or_default().iter().any(
                    |one| {
                        one.get("actor").and_then(|a| a.get("type")).and_then(Value::as_str)
                            == Some("schedule")
                            && one.get("status").and_then(Value::as_str) == Some("done")
                    },
                )
            })
            .await;
        env.is(&format!("{slug}: the scheduled backup ends done"), fired, || {
            String::from("no schedule-actor backup ended done")
        });
        let files = api.backup_files(&backup).await;
        let total = files.map_or(0, |f| f.total);
        env.is(&format!("{slug}: the scheduled dump reached S3 too"), total >= 2, || {
            format!("S3 holds {total} files")
        });
    }

    env.section(&format!("{slug}: drop the data, restore"));
    engine.drop_data(env).await;
    let dropped = engine.read_back(env).await;
    let gone = match &dropped {
        Err(_) => true,
        Ok((row, blob)) => row == "none" && blob == "none",
    };
    env.is(&format!("{slug}: the data is gone after the drop"), gone, || {
        format!("it read {dropped:?}")
    });
    let restore = api.restore_backup(&backup, DATABASE_DEPLOY).await?;
    env.is(
        &format!("{slug}: the restore is asked for"),
        (200..300).contains(&restore.code()),
        || restore.problem(),
    );
    let restore_job = restore
        .decode::<Value>()
        .ok()
        .and_then(|b| b.get("job_id").and_then(Value::as_str).map(str::to_owned));
    let job_id = env.need("the restore job id", restore_job)?;
    let leaked = leak_seen(env, api, &job_id, engine).await;
    let ended = task_status(api, &job_id).await;
    env.is(
        &format!("{slug}: the restore ends done on its own"),
        ended.as_deref() == Some("done"),
        || format!("it is {ended:?}"),
    );
    env.is(
        &format!("{slug}: no password on a host command line during the restore"),
        leaked.is_none(),
        || leaked.clone().unwrap_or_default(),
    );
    let leftover = mongo_config_left(env, engine).await;
    env.is(
        &format!("{slug}: no password config file is left after the restore"),
        !leftover,
        || String::from("/tmp still holds one"),
    );
    let back = env
        .wait_for(30, Duration::from_secs(3), || async {
            engine
                .read_back(env)
                .await
                .is_ok_and(|(row, blob)| row == "42" && blob.eq_ignore_ascii_case("DEADBEEF00FF"))
        })
        .await;
    let after = engine.read_back(env).await;
    env.is(&format!("{slug}: the row and the blob are back after the restore"), back, || {
        format!("they read {after:?}")
    });

    if engine.kind == DatabaseKind::Mongo {
        // Corrupt the newest archive: the restore that reads it fails, and
        // the password config file must still be removed (P02.S21).
        let files = api.backup_files(&backup).await;
        let key = files.ok().and_then(|f| f.files.into_iter().next()).and_then(|one| {
            ["key", "path", "name", "s3_key"]
                .iter()
                .find_map(|field| one.get(*field).and_then(Value::as_str).map(str::to_owned))
        });
        let http = env.http();
        let s3 = env.s3_url();
        let corrupted = match &key {
            Some(key) => http
                .put(format!("{s3}/{BUCKET}/{key}"))
                .body("not an archive")
                .timeout(Duration::from_secs(10))
                .send()
                .await
                .is_ok(),
            None => false,
        };
        env.is("mongo: the newest archive is corrupted for the failing restore", corrupted, || {
            format!("no key was listed: {key:?}")
        });
        let restore = api.restore_backup(&backup, DATABASE_DEPLOY).await?;
        let failed_job = restore
            .decode::<Value>()
            .ok()
            .and_then(|b| b.get("job_id").and_then(Value::as_str).map(str::to_owned));
        let job_id = env.need("the failing restore job id", failed_job)?;
        let failed = wait_status(env, api, &job_id, "failed", 60).await;
        let ended = task_status(api, &job_id).await;
        env.is("mongo: the restore of a corrupt archive fails", failed, || {
            format!("it is {ended:?}")
        });
        let leftover = mongo_config_left(env, engine).await;
        env.is(
            "mongo: no password config file is left after the failing restore",
            !leftover,
            || String::from("/tmp still holds one"),
        );
    }
    Ok(())
}

/// The scenario (P02.S16, P02.S19, P02.S20, P02.S21, P02.S22).
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "backup-engines").await?;
        let environment = env.need_id(
            "environment id",
            async {
                Ok::<_, crate::E2eError>(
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
        let s3 = env.s3_url();
        let http = env.http();
        let up = env.wait_for(20, Duration::from_secs(2), || s3_answers(&http, &s3)).await;
        env.is("the S3 server answers", up, || format!("nothing answered on {s3}"));
        let _ = http.put(format!("{s3}/{BUCKET}")).timeout(Duration::from_secs(5)).send().await;
        let organization = api
            .list_projects()
            .await
            .map_or_default(|list| list.data.first().map_or_default(|p| p.organization_id.clone()));
        let destination = env.need_id(
            "destination id",
            api.create_destination(&CreateDestination {
                name: "s3".to_owned(),
                access_key: "any".to_owned(),
                secret_access_key: "any".to_owned(),
                bucket: BUCKET.to_owned(),
                region: "us-east-1".to_owned(),
                endpoint: s3.clone(),
                organization_id: organization,

                provider: None,
            })
            .await
            .map(|a| a.id),
        )?;
        for engine in &ENGINES {
            if let Err(failure) = run_engine(env, &api, engine, &environment, &destination).await {
                env.fail(&format!("{}: the engine run", engine.slug), &failure.message);
            }
        }

        Ok(())
    })
}
