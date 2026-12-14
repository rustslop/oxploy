//! What a restore would do, found out before anything changes (P08.S05,
//! BAK-023).
//!
//! [`plan_restore`] reads the file the restore would read, asks the container
//! it would write into which version it runs, how much room it has and what it
//! holds, and checks that it has the tools the restore runs. It changes
//! nothing. The route that shows a plan and the job that runs the restore
//! both call it: the job refuses, before it touches anything, what the plan
//! refuses.
//!
//! A dump made by a newer major of PostgreSQL is not restored into an older
//! one: `pg_restore` of the older server reads what the newer one wrote
//! differently, and the restore fails halfway through a database it has
//! already dropped objects of. A dump of an older major goes into a newer one,
//! which is how an upgrade is done, and is said to be one.

use chrono::{DateTime, SecondsFormat, Utc};
use oxploy_infra::db::entities::backup;
use oxploy_infra::docker::DockerClient;
use oxploy_infra::s3::{ObjectStore, S3Service};
use oxploy_infra::server::ServerContext;
use sea_orm::DatabaseConnection;
use serde::Serialize;

use crate::JobResult;
use crate::job::DatabaseRestoreType;
use crate::wal_archive::{self, Moment};

/// Where a restore writes: the database of a backup, with the user and the
/// password the restore connects with.
#[derive(Debug, Clone)]
pub struct RestoreTarget {
    /// The engine of the database.
    pub database_type: DatabaseRestoreType,
    /// The container the restore writes into, by the name of its service.
    pub service_name: String,
    /// The database the restore writes into.
    pub database: String,
    /// The user the restore connects as.
    pub database_user: String,
    /// That user's password.
    pub database_password: String,
    /// The server the database runs on, or `None` for this one.
    pub server_id: Option<String>,
}

/// What a restore reads: one file of the destination, or the continuous
/// archive up to a moment.
#[derive(Debug, Clone, Default)]
pub struct RestoreRequest {
    /// The file a restore of a dump reads.
    pub s3_key: Option<String>,
    /// The moment a restore of the archive ends at, as RFC 3339 writes it.
    pub restore_to: Option<String>,
    /// Whether the restore replaces what the database holds already, which a
    /// ClickHouse or a SQLite restore is refused without while the database is
    /// not empty (P08.S07).
    pub overwrite: bool,
}

/// How one check of the plan came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// The check found nothing in the way.
    Ok,
    /// The restore can run, and should be looked at twice.
    Warning,
    /// The restore is refused until this changes.
    Error,
    /// The check could not find out.
    Unknown,
}

/// One check of the plan, and what it found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    /// The name of the check.
    pub name: &'static str,
    /// How it came out.
    pub verdict: Verdict,
    /// What it found, in a sentence.
    pub detail: String,
}

/// Whether the server that made the backup and the one it is restored into
/// run the same major version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionMatch {
    /// The same major version.
    SameMajor,
    /// The target runs a newer major version.
    NewerTarget,
    /// The target runs an older major version.
    OlderTarget,
    /// The version of the backup could not be read.
    Unknown,
}

/// The versions the plan compared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Versions {
    /// The version of the server that made the backup, as it tells it.
    pub of_backup: Option<String>,
    /// Its major version.
    pub backup_major: Option<u32>,
    /// The version of the server the backup is restored into.
    pub of_target: Option<String>,
    /// Its major version.
    pub target_major: Option<u32>,
    /// How they compare.
    pub verdict: VersionMatch,
}

/// The room the restore has, and the least it needs.
///
/// A dump streams into the database's container and is not written anywhere;
/// its size is the least its rows can take. A restore of the archive writes
/// the base backup and the WAL into the data directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Disk {
    /// Where the room was measured: the data directory of the database.
    pub path: String,
    /// How many bytes are free there.
    pub free_bytes: Option<u64>,
    /// How many bytes the restore writes, at the least.
    pub required_bytes: u64,
}

/// What the target holds that the restore replaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WhatIsLost {
    /// The database the restore writes into.
    pub database: String,
    /// Whether everything in the cluster goes, not only one database: a
    /// restore of the archive replaces the whole data directory.
    pub the_whole_cluster: bool,
    /// The databases of the cluster, when the whole cluster goes.
    pub databases: Option<String>,
    /// How many bytes they take, as the server counts them.
    pub size_bytes: Option<u64>,
    /// How many tables they hold; collections for MongoDB, keys for Redis.
    pub tables: Option<u64>,
    /// How many rows they hold, as the server estimates them.
    pub rows: Option<u64>,
}

/// What the plan found about the restore and where it writes.
#[derive(Debug, Clone, Serialize)]
pub struct RestorePlan {
    /// The backup the restore is of.
    pub backup_id: String,
    /// `dump` for the restore of a file, `pitr` for the restore of the archive
    /// up to a moment.
    pub mode: &'static str,
    /// The engine of the database.
    pub database_type: String,
    /// The file the restore reads.
    pub s3_key: Option<String>,
    /// The moment the restore ends at.
    pub restore_to: Option<String>,
    /// Where the restore writes.
    pub target: Target,
    /// What the restore reads.
    pub backup: BackupFacts,
    /// The versions the plan compared.
    pub version: Versions,
    /// The room the restore has.
    pub disk: Disk,
    /// What the target holds that the restore replaces.
    pub data_lost: WhatIsLost,
    /// Every check, and how it came out.
    pub checks: Vec<Check>,
    /// What the restore does, in order.
    pub steps: Vec<String>,
    /// What should be looked at before the restore starts.
    pub warnings: Vec<String>,
    /// Why the restore is refused. Nothing changes while there is one.
    pub errors: Vec<String>,
    /// Whether the restore replaces what the target holds.
    pub destructive: bool,
    /// Whether the restore can start: no check refused it.
    pub can_restore: bool,
    /// What a restore of the archive reads.
    #[serde(skip)]
    pub moment: Option<Moment>,
}

/// Where the restore writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Target {
    /// The server the database runs on.
    pub server_id: Option<String>,
    /// The container the restore writes into.
    pub container_id: Option<String>,
    /// The name of its service.
    pub container_name: String,
    /// The database the restore writes into.
    pub database: String,
}

/// What the restore reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupFacts {
    /// How many bytes the file has.
    pub size_bytes: Option<u64>,
    /// When the file was written to the destination, as RFC 3339.
    pub taken_at: Option<String>,
    /// The base backup a restore of the archive starts from.
    pub base_backup: Option<String>,
    /// How many archived WAL segments follow it.
    pub wal_segments: Option<usize>,
}

/// What a target told about itself.
#[derive(Debug, Default)]
struct Facts {
    version: Option<String>,
    major: Option<u32>,
    size_bytes: Option<u64>,
    tables: Option<u64>,
    rows: Option<u64>,
    names: Option<String>,
}

impl RestorePlan {
    fn note(&mut self, name: &'static str, verdict: Verdict, detail: impl AsRef<str>) {
        self.checks.push(Check { name, verdict, detail: detail.as_ref().to_owned() });
    }

    fn warn(&mut self, line: impl AsRef<str>) {
        self.warnings.push(line.as_ref().to_owned());
    }

    fn refuse(&mut self, line: impl AsRef<str>) {
        self.errors.push(line.as_ref().to_owned());
    }

    fn take_facts(&mut self, facts: &Facts) {
        self.version.of_target.clone_from(&facts.version);
        self.version.target_major = facts.major;
        self.data_lost.size_bytes = facts.size_bytes;
        self.data_lost.tables = facts.tables;
        self.data_lost.rows = facts.rows;
        self.data_lost.databases.clone_from(&facts.names);
    }

    /// Compare the versions, and say what the restore makes of them. A
    /// restore of the archive has to start the data directory of the backup
    /// as it is, so it needs the same major; a dump of an older major goes
    /// into a newer one.
    fn compare_versions(&mut self, physical: bool) {
        self.version.verdict = match (self.version.backup_major, self.version.target_major) {
            (Some(backup), Some(target)) if backup == target => VersionMatch::SameMajor,
            (Some(backup), Some(target)) if backup > target => VersionMatch::OlderTarget,
            (Some(_), Some(_)) => VersionMatch::NewerTarget,
            _ => VersionMatch::Unknown,
        };
        let of_backup = self.version.of_backup.clone().unwrap_or_default();
        let of_target = self.version.of_target.clone().unwrap_or_default();
        match self.version.verdict {
            VersionMatch::SameMajor => self.note(
                "version",
                Verdict::Ok,
                format!("the backup was made on {of_backup} and the target runs {of_target}"),
            ),
            VersionMatch::OlderTarget => {
                let line = format!(
                    "the backup was made on {of_backup} and the target runs {of_target}: a backup \
                     of a newer major version is not restored into an older one. Restore it into \
                     a database of major version {} or newer",
                    self.version.backup_major.unwrap_or_default()
                );
                self.note("version", Verdict::Error, &line);
                self.refuse(line);
            }
            VersionMatch::NewerTarget if physical => {
                let line = format!(
                    "the backup was made on {of_backup} and the target runs {of_target}: the data \
                     directory of one major version does not start on another. Restore it into a \
                     database of major version {}",
                    self.version.backup_major.unwrap_or_default()
                );
                self.note("version", Verdict::Error, &line);
                self.refuse(line);
            }
            VersionMatch::NewerTarget => self.note(
                "version",
                Verdict::Warning,
                format!(
                    "the backup was made on {of_backup} and the target runs {of_target}: restoring \
                     into a newer major version is how an upgrade is done, and what the newer \
                     version reads differently fails on the way"
                ),
            ),
            VersionMatch::Unknown => self.note(
                "version",
                Verdict::Warning,
                "the version of the server that made the backup could not be read, so it was not \
                 compared with the target",
            ),
        }
    }
}

/// Run one command in `container` and return what it printed when it ended
/// well, or what it said when it did not.
async fn asked(
    docker: &DockerClient,
    container: &str,
    cmd: &[&str],
    env: &[(&str, &str)],
) -> Result<String, String> {
    match docker.exec_output(container, cmd, env).await {
        Ok(out) if out.exit_code == 0 => Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned()),
        Ok(out) => Err(format!("exit code {}: {}", out.exit_code, out.stderr.trim())),
        Err(e) => Err(e.to_string()),
    }
}

/// The major version a version string starts with: `16` of `16.4`.
fn major_of(version: &str) -> Option<u32> {
    let digits: String = version.trim().chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// What a `pg_dump` wrote at the start of a dump in its custom format: the
/// version of the server it dumped and its own.
///
/// The start is not compressed: the magic `PGDMP`, three version bytes, the
/// sizes the file uses, a run of numbers, and three strings: the database
/// name, the version of the server and pg_dump's own. Each string is a
/// little-endian length without its terminator, its bytes, and a NUL, as a
/// real dump begins (verified against pg_dump 16.16 output). The numbers
/// before the strings are not read: the three strings back to back are
/// unique enough to find, and their count does not depend on them.
#[must_use]
pub fn pg_dump_header(bytes: &[u8]) -> Option<(String, String)> {
    fn read_string(bytes: &[u8], at: usize) -> Option<(String, usize)> {
        let length_bytes = bytes.get(at..at.checked_add(4)?)?;
        let length = u32::from_le_bytes(length_bytes.try_into().ok()?) as usize;
        if length == 0 || length > 256 {
            return None;
        }
        let start = at.checked_add(4)?;
        let text = bytes.get(start..start.checked_add(length)?)?;
        if bytes.get(start.checked_add(length)?) != Some(&0) {
            return None;
        }
        if !text.iter().all(|byte| (0x20..0x7f).contains(byte)) {
            return None;
        }
        Some((
            String::from_utf8_lossy(text).into_owned(),
            start.checked_add(length)?.checked_add(1)?,
        ))
    }

    if bytes.len() < 18 || &bytes[..5] != b"PGDMP" {
        return None;
    }
    let mut at: usize = 11;
    while at.checked_add(4).is_some_and(|end| end <= bytes.len()) {
        if let Some((_database, next)) = read_string(bytes, at)
            && let Some((server, next)) = read_string(bytes, next)
            && let Some((dump, _)) = read_string(bytes, next)
        {
            return Some((server, dump));
        }
        at += 1;
    }
    None
}

/// Where an engine keeps its data in its container, as its image does.
fn data_path(database_type: &DatabaseRestoreType) -> &'static str {
    match database_type {
        DatabaseRestoreType::Postgres => "/var/lib/postgresql/data",
        DatabaseRestoreType::Mysql | DatabaseRestoreType::Mariadb => "/var/lib/mysql",
        DatabaseRestoreType::Mongo => "/data/db",
        DatabaseRestoreType::Libsql => "/var/lib/sqld",
        DatabaseRestoreType::Redis => "/data",
        DatabaseRestoreType::Clickhouse => crate::backup::CLICKHOUSE_BACKUP_DIR,
        DatabaseRestoreType::Sqlite => "/var/lib/sqlite",
    }
}

/// How many bytes are free on the file system of `path` in `container`.
async fn free_on(
    docker: &DockerClient,
    container: &str,
    path: &str,
) -> Result<(String, u64), String> {
    let output = match asked(docker, container, &["df", "-Pk", path], &[]).await {
        Ok(output) => (path.to_owned(), output),
        Err(_) => ("/".to_owned(), asked(docker, container, &["df", "-Pk", "/"], &[]).await?),
    };
    let line = output.1.lines().nth(1).ok_or_else(|| "df printed no file system".to_owned())?;
    let fields: Vec<&str> = line.split_whitespace().collect();
    let blocks: u64 = fields
        .get(3)
        .copied()
        .ok_or_else(|| "df printed no free space".to_owned())?
        .parse()
        .map_err(|_| "df printed a free space that is not a number".to_owned())?;
    Ok((output.0, blocks.saturating_mul(1024)))
}

/// Whether `container` has every program of `programs`, and which it lacks.
async fn missing_programs(
    docker: &DockerClient,
    container: &str,
    programs: &[&str],
) -> Result<Vec<String>, String> {
    let script = format!(
        "for p in {}; do command -v \"$p\" >/dev/null 2>&1 || echo \"$p\"; done",
        programs.join(" ")
    );
    let printed = asked(docker, container, &["sh", "-c", &script], &[]).await?;
    Ok(printed.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect())
}

fn database_or_postgres(database: &str) -> &str {
    if database.is_empty() { "postgres" } else { database }
}

/// Ask a PostgreSQL server its version, and what it holds.
async fn postgres_facts(
    docker: &DockerClient,
    container: &str,
    target: &RestoreTarget,
    whole_cluster: bool,
) -> Result<Facts, String> {
    let user = database_or_postgres(&target.database_user);
    let loss = if whole_cluster {
        "SELECT count(*)::bigint, 0::bigint, coalesce(sum(pg_database_size(datname)), \
         0)::bigint, string_agg(datname, ', ') FROM pg_database WHERE NOT datistemplate"
    } else {
        "SELECT count(*)::bigint, coalesce(sum(greatest(c.reltuples, 0)), 0)::bigint, \
         pg_database_size(current_database()), '' FROM pg_class c JOIN pg_namespace n ON n.oid \
         = c.relnamespace WHERE c.relkind = 'r' AND n.nspname NOT IN \
         ('pg_catalog', 'information_schema')"
    };
    let sql = format!(
        "SELECT current_setting('server_version_num')::bigint / 10000; SHOW server_version; {loss}"
    );
    let output = asked(
        docker,
        container,
        &[
            "psql",
            "-U",
            user,
            "-d",
            database_or_postgres(&target.database),
            "-v",
            "ON_ERROR_STOP=1",
            "-At",
            "-c",
            &sql,
        ],
        &wal_archive::pg_env(&target.database_password),
    )
    .await?;
    let mut lines = output.lines();
    let major = lines.next().and_then(|line| line.trim().parse().ok());
    let version = lines.next().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned);
    let fields: Vec<&str> = lines.next().unwrap_or_default().split('|').collect();
    let number = |index: usize| fields.get(index).and_then(|field| field.trim().parse().ok());
    Ok(Facts {
        version,
        major,
        tables: number(0),
        rows: number(1),
        size_bytes: number(2),
        names: whole_cluster.then(|| fields.get(3).copied().unwrap_or_default().trim().to_owned()),
    })
}

/// Ask a MySQL or MariaDB server its version, and what the database holds.
async fn mysql_facts(
    docker: &DockerClient,
    container: &str,
    target: &RestoreTarget,
    client: &str,
) -> Result<Facts, String> {
    let user = if target.database_user.is_empty() { "root" } else { &target.database_user };
    let sql = "SELECT VERSION(), (SELECT COUNT(*) FROM information_schema.TABLES WHERE \
               TABLE_SCHEMA = DATABASE()), (SELECT IFNULL(SUM(TABLE_ROWS), 0) FROM \
               information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE()), (SELECT \
               IFNULL(SUM(DATA_LENGTH + INDEX_LENGTH), 0) FROM information_schema.TABLES WHERE \
               TABLE_SCHEMA = DATABASE())";
    let output = asked(
        docker,
        container,
        &[client, "-u", user, "-N", "-e", sql, "-D", database_or_postgres(&target.database)],
        &crate::restore::password_env(&target.database_password),
    )
    .await?;
    let fields: Vec<&str> = output.split_whitespace().collect();
    let number = |index: usize| fields.get(index).and_then(|field| field.trim().parse().ok());
    Ok(Facts {
        version: fields.first().map(|field| field.trim().to_owned()),
        major: fields.first().and_then(|field| major_of(field)),
        tables: number(1),
        rows: number(2),
        size_bytes: number(3),
        names: None,
    })
}

/// Ask a MongoDB server its version, and what the database holds. The user and
/// the password are written to a private file in the container, which is
/// removed again, as the dump of MongoDB has its password.
async fn mongo_facts(
    docker: &DockerClient,
    container: &str,
    target: &RestoreTarget,
) -> Result<Facts, String> {
    let literal = |text: &str| serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned());
    let script = format!(
        "var shell = new Mongo();\nvar admin = shell.getDB(\"admin\");\nif ({user} !== \"\") {{ if \
         (admin.auth({user}, {password}).ok !== 1) {{ throw new Error(\"MongoDB refused the user of \
         the backup\"); }} }}\nvar facts = shell.getDB({database}).stats();\nprint([shell.version(), \
         facts.collections, facts.objects, facts.dataSize + facts.indexSize].join(\"|\"));\n",
        user = literal(&target.database_user),
        password = literal(&target.database_password),
        database = literal(&target.database),
    );
    let file_name = format!("oxploy-mongo-{}.js", uuid::Uuid::new_v4().simple());
    let path = format!("/tmp/{file_name}");
    docker
        .upload_file_to_container(container, "/tmp", &file_name, script.as_bytes(), 0o600)
        .await
        .map_err(|e| e.to_string())?;
    let output =
        asked(docker, container, &["mongosh", "--quiet", "--nodb", "--file", &path], &[]).await;
    crate::restore::remove_mongo_password_config(docker, container, &path).await;
    let output = output?;
    let fields: Vec<&str> = output.split('|').collect();
    let number = |index: usize| fields.get(index).and_then(|field| field.trim().parse().ok());
    Ok(Facts {
        version: fields.first().map(|field| field.trim().to_owned()),
        major: fields.first().and_then(|field| major_of(field)),
        tables: number(1),
        rows: number(2),
        size_bytes: number(3),
        names: None,
    })
}

/// Ask a Redis server its version, and how many keys it holds.
async fn redis_facts(
    docker: &DockerClient,
    container: &str,
    target: &RestoreTarget,
) -> Result<Facts, String> {
    let output =
        asked(docker, container, &["redis-cli", "INFO"], &redis_env(&target.database_password))
            .await?;
    let mut facts = Facts::default();
    for line in output.lines() {
        let line = line.trim_end();
        if let Some(rest) = line.strip_prefix("db") {
            for part in rest.split(',').skip(1) {
                if let Some(keys) = part.strip_prefix("keys=") {
                    facts.rows = Some(
                        facts.rows.unwrap_or(0).saturating_add(keys.trim().parse().unwrap_or(0)),
                    );
                }
            }
        } else if let Some(version) = line.strip_prefix("redis_version:") {
            facts.version = Some(version.trim().to_owned());
            facts.major = major_of(version);
        } else if let Some(bytes) = line.strip_prefix("used_memory:") {
            facts.size_bytes = bytes.trim().parse().ok();
        }
    }
    Ok(facts)
}

fn redis_env(password: &str) -> Vec<(&'static str, &str)> {
    if password.is_empty() { Vec::new() } else { vec![("REDISCLI_AUTH", password)] }
}

/// Ask a LibSQL database how many tables it holds, and how large its file is.
async fn libsql_facts(
    docker: &DockerClient,
    container: &str,
    target: &RestoreTarget,
) -> Result<Facts, String> {
    let path = format!("/var/lib/libsql/{}", target.database);
    let output = asked(
        docker,
        container,
        &[
            "sqlite3",
            &path,
            "SELECT count(*) FROM sqlite_master WHERE type = 'table'; SELECT (SELECT page_count \
             FROM pragma_page_count) * (SELECT page_size FROM pragma_page_size);",
        ],
        &[],
    )
    .await?;
    let mut lines = output.lines();
    Ok(Facts {
        version: None,
        major: None,
        tables: lines.next().and_then(|line| line.trim().parse().ok()),
        rows: None,
        size_bytes: lines.next().and_then(|line| line.trim().parse().ok()),
        names: None,
    })
}

/// The environment that gives the ClickHouse client the user and the password
/// of the database's row, so that no command line carries the password.
pub(crate) fn clickhouse_env<'a>(user: &'a str, password: &'a str) -> Vec<(&'static str, &'a str)> {
    let mut env = Vec::new();
    if !user.is_empty() {
        env.push(("CLICKHOUSE_USER", user));
    }
    if !password.is_empty() {
        env.push(("CLICKHOUSE_PASSWORD", password));
    }
    env
}

/// Ask a ClickHouse server its version, and what the database holds. The name
/// of the database goes into the query unquoted: it was checked to be plain.
async fn clickhouse_facts(
    docker: &DockerClient,
    container: &str,
    target: &RestoreTarget,
) -> Result<Facts, String> {
    let output = asked(
        docker,
        container,
        &[
            "clickhouse-client",
            "--multiquery",
            "--query",
            &format!(
                "SELECT version(); SELECT count(), sum(total_rows), sum(total_bytes) FROM \
                 system.tables WHERE database = '{}'",
                target.database
            ),
        ],
        &clickhouse_env(&target.database_user, &target.database_password),
    )
    .await?;
    let mut lines = output.lines();
    let version = lines.next().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned);
    let held = lines.next().unwrap_or_default();
    let fields: Vec<&str> = held.split('\t').collect();
    let number = |index: usize| fields.get(index).and_then(|field| field.trim().parse().ok());
    let tables = number(0).ok_or_else(|| {
        format!("ClickHouse answered {held:?} to the question what the database holds")
    })?;
    Ok(Facts {
        major: version.as_deref().and_then(major_of),
        version,
        tables: Some(tables),
        rows: number(1),
        size_bytes: number(2),
        names: None,
    })
}

/// Ask an SQLite database how many tables its file holds, and how large the
/// file is. A file that is not there holds nothing: the restore makes it.
async fn sqlite_facts(
    docker: &DockerClient,
    container: &str,
    target: &RestoreTarget,
) -> Result<Facts, String> {
    let path = format!("/var/lib/sqlite/{}", target.database);
    // The path is the script's first parameter, so no quoting stands between it and the shell.
    let there = docker
        .exec_output(container, &["sh", "-c", "[ -f \"$1\" ]", "sh", &path], &[])
        .await
        .map_err(|e| e.to_string())?;
    if there.exit_code != 0 {
        return Ok(Facts::default());
    }
    let output = asked(
        docker,
        container,
        &[
            "sqlite3",
            "-readonly",
            &path,
            "SELECT count(*) FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'; SELECT \
             (SELECT page_count FROM pragma_page_count) * (SELECT page_size FROM pragma_page_size);",
        ],
        &[],
    )
    .await?;
    let mut lines = output.lines();
    let held = lines.next().unwrap_or_default();
    let tables = held.trim().parse().map_err(|_| {
        format!("sqlite3 answered {held:?} to the question what the database holds")
    })?;
    Ok(Facts {
        version: None,
        major: None,
        tables: Some(tables),
        rows: None,
        size_bytes: lines.next().and_then(|line| line.trim().parse().ok()),
        names: None,
    })
}

/// The base backup a restore to `restore_to` starts from, and the WAL it is
/// replayed with: the newest base backup that had ended before the moment.
async fn choose_moment(
    s3: &S3Service,
    backup: &backup::Model,
    restore_to: &str,
) -> Result<(Moment, DateTime<Utc>), String> {
    let time = DateTime::parse_from_rfc3339(restore_to)
        .map_err(|_| {
            format!(
                "restore_to must be a moment as RFC 3339 writes it, with its offset, such as \
                 2026-12-05T10:00:00Z: '{restore_to}' is not"
            )
        })?
        .to_utc();
    if time > Utc::now() {
        return Err(format!(
            "restore_to is {}, which is in the future: the archive does not reach it",
            time.to_rfc3339_opts(SecondsFormat::Secs, true)
        ));
    }
    let records = wal_archive::base_backups(s3, &backup.app_name, &backup.prefix)
        .await
        .map_err(|e| format!("the base backups of {} could not be read: {e}", backup.app_name))?;
    let ended_before = |record: &wal_archive::BaseBackupRecord| {
        DateTime::parse_from_rfc3339(&record.manifest.finished_at)
            .is_ok_and(|ended| ended.to_utc() <= time)
    };
    let base =
        records.iter().rev().find(|record| ended_before(record)).cloned().ok_or_else(|| {
            let newest = records.last().map_or_else(
                || "the destination holds no base backup of it".to_owned(),
                |record| format!("the newest one ended at {}", record.manifest.finished_at),
            );
            format!(
                "no base backup of {} had ended before {}: {newest}. A backup of it that keeps \
                 the archive takes one",
                backup.app_name,
                time.to_rfc3339_opts(SecondsFormat::Secs, true)
            )
        })?;
    let wal = wal_archive::wal_from(s3, &backup.app_name, &backup.prefix, &base.manifest.wal_from)
        .await
        .map_err(|e| format!("the archived WAL of {} could not be listed: {e}", backup.app_name))?;
    if wal.is_empty() {
        return Err(format!(
            "the destination holds no WAL archived after the base backup {}: point-in-time \
             recovery has nothing to replay",
            base.tar_key
        ));
    }
    // The fractional seconds stay: truncating the moment to whole seconds
    // puts the recovery target before a row committed inside that second.
    let restore_to = time.format("%Y-%m-%d %H:%M:%S%.f%:z").to_string();
    Ok((Moment { base, restore_to, wal }, time))
}

/// Find out what the restore of `request` into the database of `backup` would
/// do. Nothing is changed on the way.
///
/// # Errors
///
/// Returns an error only when the plan cannot be built at all, such as when
/// the backup's container cannot be looked for. Everything found on the way
/// is in the plan: [`RestorePlan::errors`] says why the restore is refused.
pub async fn plan_restore(
    db: &DatabaseConnection,
    s3: &ObjectStore,
    backup: &backup::Model,
    target: &RestoreTarget,
    request: &RestoreRequest,
) -> JobResult<RestorePlan> {
    let pitr = request.restore_to.is_some();
    let mut plan = RestorePlan {
        backup_id: backup.backup_id.clone(),
        mode: if pitr { "pitr" } else { "dump" },
        database_type: format!("{:?}", target.database_type).to_lowercase(),
        s3_key: (!pitr).then(|| request.s3_key.clone().unwrap_or_default()),
        restore_to: request.restore_to.clone(),
        target: Target {
            server_id: target.server_id.clone(),
            container_id: None,
            container_name: target.service_name.clone(),
            database: target.database.clone(),
        },
        backup: BackupFacts {
            size_bytes: None,
            taken_at: None,
            base_backup: None,
            wal_segments: None,
        },
        version: Versions {
            of_backup: None,
            backup_major: None,
            of_target: None,
            target_major: None,
            verdict: VersionMatch::Unknown,
        },
        disk: Disk { path: String::new(), free_bytes: None, required_bytes: 0 },
        data_lost: WhatIsLost {
            database: target.database.clone(),
            the_whole_cluster: pitr,
            databases: None,
            size_bytes: None,
            tables: None,
            rows: None,
        },
        checks: Vec::new(),
        steps: Vec::new(),
        warnings: Vec::new(),
        errors: Vec::new(),
        destructive: true,
        can_restore: false,
        moment: None,
    };
    if pitr && !matches!(target.database_type, DatabaseRestoreType::Postgres) {
        plan.refuse(format!(
            "a restore to a moment is for PostgreSQL, and this backup is of a {} database",
            plan.database_type
        ));
        return Ok(plan);
    }
    // A continuous archive is kept of a PostgreSQL database alone. A PostGIS or a TimescaleDB
    // database is restored from its dump as a PostgreSQL one is (P08.S11), but its backup keeps
    // no archive to replay.
    if pitr && backup.database_type != oxploy_infra::db::entities::enums::DatabaseType::Postgres {
        plan.refuse(format!(
            "a restore to a moment replays the continuous archive of a PostgreSQL backup, and \
             this backup is of a {} database, which keeps none: restore its dump instead",
            format!("{:?}", backup.database_type).to_lowercase()
        ));
        return Ok(plan);
    }
    if pitr && s3.is_local() {
        plan.refuse(
            "a local backup keeps no continuous archive in a destination to replay: restore its dump instead",
        );
        return Ok(plan);
    }
    if pitr && !backup.wal_archiving {
        plan.refuse(format!(
            "WAL archiving is off for the backup {}: turn it on, and run the backup once, before \
             restoring it to a moment",
            backup.backup_id
        ));
        return Ok(plan);
    }
    if !pitr && plan.s3_key.as_deref().unwrap_or_default().is_empty() {
        plan.refuse("the restore names no file of the backup");
        return Ok(plan);
    }
    // The name of a ClickHouse or a SQLite database goes into a statement and
    // into the path of a file in the container, so nothing that makes either
    // may be in it (P08.S07).
    let into_a_file = !pitr
        && matches!(
            target.database_type,
            DatabaseRestoreType::Clickhouse | DatabaseRestoreType::Sqlite
        );
    if into_a_file && !crate::db_import::is_plain(&target.database) {
        plan.refuse(format!(
            "'{}' is not a name a {} restore can address: a letter or a digit, then letters, \
             digits, '.', '_' or '-'",
            target.database, plan.database_type
        ));
        return Ok(plan);
    }

    let moment = if pitr {
        let ObjectStore::S3(s3_service) = s3 else {
            plan.refuse("a local backup keeps no continuous archive in a destination to replay");
            return Ok(plan);
        };
        match choose_moment(s3_service, backup, request.restore_to.as_deref().unwrap_or_default())
            .await
        {
            Ok((moment, time)) => {
                plan.backup.base_backup = Some(moment.base.tar_key.clone());
                plan.backup.size_bytes = Some(moment.base.manifest.size_bytes);
                plan.backup.taken_at = Some(moment.base.manifest.finished_at.clone());
                plan.backup.wal_segments = Some(moment.wal.len());
                plan.version.of_backup = Some(moment.base.manifest.server_version.clone());
                plan.version.backup_major = Some(moment.base.manifest.server_version_num / 10_000);
                plan.restore_to = Some(time.to_rfc3339_opts(SecondsFormat::Secs, true));
                Some(moment)
            }
            Err(line) => {
                plan.refuse(line);
                return Ok(plan);
            }
        }
    } else {
        None
    };

    let server_ctx = match ServerContext::resolve(db, target.server_id.as_deref()).await {
        Ok(ctx) => ctx,
        Err(e) => {
            plan.refuse(format!(
                "the server of {} cannot be reached, so nothing was checked: {e}",
                target.service_name
            ));
            return Ok(plan);
        }
    };
    let docker = server_ctx.docker();
    let container =
        match crate::restore::lookup_container(db, docker, backup, &target.service_name).await {
            Ok(id) => id,
            Err(e) => {
                plan.refuse(format!(
                    "the container of {} is not running, so nothing was checked: {e}",
                    target.service_name
                ));
                return Ok(plan);
            }
        };
    plan.target.container_id = Some(container);
    let container = plan.target.container_id.clone().unwrap_or_default();
    let container = container.as_str();

    if !pitr {
        let key = plan.s3_key.clone().unwrap_or_default();
        match s3.object_summary(&key).await {
            Ok(Some(summary)) => {
                plan.backup.size_bytes = Some(summary.size_bytes);
                plan.backup.taken_at = summary
                    .last_modified_secs
                    .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
                    .map(|at| at.to_rfc3339_opts(SecondsFormat::Secs, true));
            }
            Ok(None) => plan.refuse(format!("{key} is not in the bucket {}", s3.bucket())),
            Err(e) => plan.refuse(format!("{key} could not be looked up: {e}")),
        }
    }

    let facts = match target.database_type {
        DatabaseRestoreType::Postgres => postgres_facts(docker, container, target, pitr).await,
        DatabaseRestoreType::Mysql => mysql_facts(docker, container, target, "mysql").await,
        DatabaseRestoreType::Mariadb => mysql_facts(docker, container, target, "mariadb").await,
        DatabaseRestoreType::Mongo => mongo_facts(docker, container, target).await,
        DatabaseRestoreType::Libsql => libsql_facts(docker, container, target).await,
        DatabaseRestoreType::Redis => redis_facts(docker, container, target).await,
        DatabaseRestoreType::Clickhouse => clickhouse_facts(docker, container, target).await,
        DatabaseRestoreType::Sqlite => sqlite_facts(docker, container, target).await,
    };
    match facts {
        Ok(facts) => {
            plan.take_facts(&facts);
            let lost = &plan.data_lost;
            let detail = if lost.the_whole_cluster {
                format!(
                    "the cluster of the target holds {}, in {}",
                    lost.databases.as_deref().unwrap_or("no databases"),
                    crate::backup::size(lost.size_bytes.unwrap_or(0))
                )
            } else {
                format!(
                    "the database of the target holds {} tables, about {} rows, in {}",
                    lost.tables.unwrap_or(0),
                    lost.rows.unwrap_or(0),
                    crate::backup::size(lost.size_bytes.unwrap_or(0))
                )
            };
            plan.note("data_in_the_target", Verdict::Ok, detail);
        }
        Err(e) => {
            let line = format!(
                "the target could not be asked which version it runs and what it holds: {e}"
            );
            // A ClickHouse or a SQLite restore writes nothing into a database that holds
            // something unless it was asked to overwrite, so it has to be told what the
            // database holds before it starts (P08.S07).
            if matches!(
                target.database_type,
                DatabaseRestoreType::Postgres
                    | DatabaseRestoreType::Clickhouse
                    | DatabaseRestoreType::Sqlite
            ) {
                plan.note("data_in_the_target", Verdict::Error, &line);
                plan.refuse(line);
            } else {
                plan.note("data_in_the_target", Verdict::Unknown, &line);
                plan.warn(line);
            }
        }
    }

    // Nothing the target holds is replaced without `overwrite` (P08.S07).
    if into_a_file {
        let held = plan.data_lost.tables.unwrap_or(0);
        plan.destructive = held > 0;
        let database = &target.database;
        if held > 0 && !request.overwrite {
            let line = format!(
                "{database} holds {held} {} already: a restore into it replaces them only when \
                 the request says overwrite",
                if held == 1 { "table" } else { "tables" }
            );
            plan.note("overwrite", Verdict::Error, &line);
            plan.refuse(line);
        } else if held > 0 {
            plan.note(
                "overwrite",
                Verdict::Warning,
                format!(
                    "{database} holds {held} {}, which the restore drops first, as overwrite asked",
                    if held == 1 { "table" } else { "tables" }
                ),
            );
        } else {
            plan.note(
                "overwrite",
                Verdict::Ok,
                format!("{database} holds nothing, so the restore replaces nothing"),
            );
        }
    }

    if !pitr && matches!(target.database_type, DatabaseRestoreType::Postgres) {
        let key = plan.s3_key.clone().unwrap_or_default();
        match s3.object_head(&key, 4096).await {
            Ok(Some(head)) => match pg_dump_header(&head) {
                Some((server, _)) => {
                    plan.version.of_backup = Some(server.clone());
                    plan.version.backup_major = major_of(&server);
                }
                None => plan.warn(format!(
                    "{key} does not start like a dump pg_dump wrote in its custom format, so the \
                     version of the server that made it was not read"
                )),
            },
            Ok(None) => {}
            Err(e) => plan.warn(format!("the start of {key} could not be read: {e}")),
        }
    }
    if plan.version.backup_major.is_none()
        && !pitr
        && !matches!(target.database_type, DatabaseRestoreType::Postgres)
    {
        plan.warn(
            "the file does not say which version of the server made it, so the versions were not \
             compared",
        );
    }
    plan.compare_versions(pitr);

    let mount = if pitr {
        match wal_archive::data_mount(docker, container).await {
            Ok(mount) => {
                if mount.swarm {
                    plan.refuse(
                        "the database is a task of a Swarm service: replacing its data directory \
                         would move it under the service's feet, so it is not restored to a moment",
                    );
                }
                Some(mount)
            }
            Err(e) => {
                plan.refuse(e.to_string());
                None
            }
        }
    } else {
        None
    };
    let path = mount
        .as_ref()
        .map_or_else(|| data_path(&target.database_type), |mount| mount.data.as_str());
    plan.disk.required_bytes = if pitr {
        moment.as_ref().map_or(0, |moment| {
            moment.wal.iter().fold(plan.backup.size_bytes.unwrap_or(0), |sum, wal| {
                sum.saturating_add(wal.size_bytes)
            })
        })
    } else {
        plan.backup.size_bytes.unwrap_or(0)
    };
    plan.disk.path = path.to_owned();
    // A restore to a moment writes the data directory again, and a ClickHouse
    // restore writes the archive into the container before the server reads
    // it: both need the room, where a dump only streams through.
    let written_to_disk = pitr || matches!(target.database_type, DatabaseRestoreType::Clickhouse);
    match free_on(docker, container, path).await {
        Ok((measured, free)) => {
            plan.disk.path = measured;
            plan.disk.free_bytes = Some(free);
            let enough = free >= plan.disk.required_bytes;
            plan.note(
                "free_disk",
                if enough {
                    Verdict::Ok
                } else if written_to_disk {
                    Verdict::Error
                } else {
                    Verdict::Warning
                },
                format!(
                    "{} is free on {}, and the restore writes at least {}",
                    crate::backup::size(free),
                    plan.disk.path,
                    crate::backup::size(plan.disk.required_bytes)
                ),
            );
            if !enough {
                if pitr {
                    plan.refuse(format!(
                        "the restore writes at least {} into the data directory, and {} is free",
                        crate::backup::size(plan.disk.required_bytes),
                        crate::backup::size(free)
                    ));
                } else if written_to_disk {
                    plan.refuse(format!(
                        "the archive is written under {} before ClickHouse reads it, and it takes \
                         at least {}, of which {} is free",
                        plan.disk.path,
                        crate::backup::size(plan.disk.required_bytes),
                        crate::backup::size(free)
                    ));
                } else {
                    plan.warn(
                        "the dump streams into the database and is not written to the disk, but its \
                         rows take more room than the file does",
                    );
                }
            }
        }
        Err(e) => {
            plan.note(
                "free_disk",
                Verdict::Unknown,
                format!("the free space could not be read: {e}"),
            );
            plan.warn(format!("the free space on {} could not be read: {e}", plan.disk.path));
        }
    }

    let programs: &[&str] = match (&target.database_type, pitr) {
        (_, true) => &["psql", "tar", "gunzip", "stat", "sed"],
        (DatabaseRestoreType::Postgres, _) => &["pg_restore"],
        (DatabaseRestoreType::Mysql, _) => &["mysql"],
        (DatabaseRestoreType::Mariadb, _) => &["mariadb"],
        (DatabaseRestoreType::Mongo, _) => &["mongorestore"],
        (DatabaseRestoreType::Libsql, _) => &["sqlite3"],
        (DatabaseRestoreType::Redis, _) => &["redis-cli"],
        (DatabaseRestoreType::Clickhouse, _) => &["clickhouse-client", "sh", "cat", "rm"],
        (DatabaseRestoreType::Sqlite, _) => &["sqlite3", "sh"],
    };
    match missing_programs(docker, container, programs).await {
        Ok(missing) if missing.is_empty() => {
            plan.note("tools", Verdict::Ok, format!("the container has {}", programs.join(", ")));
        }
        Ok(missing) => {
            let line =
                format!("the container has no {}, which the restore runs", missing.join(", "));
            plan.note("tools", Verdict::Error, &line);
            plan.refuse(line);
        }
        Err(e) => {
            plan.note("tools", Verdict::Unknown, format!("the tools could not be looked for: {e}"));
            plan.warn(format!("the tools of the container could not be looked for: {e}"));
        }
    }

    if let (Some(moment), true) = (moment.as_ref(), pitr) {
        plan.moment = Some(moment.clone());
        plan.steps.extend([
            format!("Ship the WAL the server archived until now to the destination, and stop the container {container}"),
            format!(
                "Replace everything in {} with the base backup {}, which ended at {}",
                path,
                moment.base.tar_key,
                moment.base.manifest.finished_at
            ),
            format!(
                "Write {} archived WAL segment(s), {} in all, into the data directory",
                moment.wal.len(),
                crate::backup::size(plan.disk.required_bytes)
            ),
            format!(
                "Start the container: PostgreSQL replays the WAL up to {} and makes the data \
                 directory a cluster again",
                moment.restore_to
            ),
            "Take the recovery settings out again, and remove the written WAL".to_owned(),
        ]);
        plan.warn(format!(
            "everything committed after {} is gone afterwards, in every database of the cluster: \
             {}",
            moment.restore_to,
            plan.data_lost.databases.as_deref().unwrap_or("the databases could not be listed")
        ));
    } else if matches!(target.database_type, DatabaseRestoreType::Clickhouse) {
        // The server reads the archive from a file of its own container, so
        // this restore is the one that writes what it reads (P08.S07).
        let key = plan.s3_key.clone().unwrap_or_default();
        let room = crate::backup::size(plan.disk.required_bytes);
        plan.steps.extend([
            format!(
                "Stream {key} from the bucket {} into the container {container}, under {}: the \
                 archive takes {room} there until the restore has ended",
                s3.bucket(),
                crate::backup::CLICKHOUSE_BACKUP_DIR
            ),
            format!(
                "RESTORE DATABASE {database} FROM File(...): the server makes every table of the \
                 archive in the database",
                database = target.database
            ),
            "Remove the archive from the container again, however the restore ended".to_owned(),
        ]);
        plan.warn(match plan.data_lost.tables.unwrap_or(0) {
            0 => "the target holds nothing, so nothing is lost".to_owned(),
            held => format!(
                "the {held} {} the target holds are gone afterwards, dropped before the restore as \
                 overwrite asked",
                if held == 1 { "table" } else { "tables" }
            ),
        });
    } else {
        let key = plan.s3_key.clone().unwrap_or_default();
        let (tool, into) = match target.database_type {
            DatabaseRestoreType::Postgres => (
                "pg_restore --clean --if-exists",
                "drops and recreates every object of the dump, and fails on the first error",
            ),
            DatabaseRestoreType::Mysql => (
                "mysql",
                "runs the dump's statements, which drop and recreate every table of the dump",
            ),
            DatabaseRestoreType::Mariadb => (
                "mariadb",
                "runs the dump's statements, which drop and recreate every table of the dump",
            ),
            DatabaseRestoreType::Mongo => {
                ("mongorestore --drop", "drops and recreates every collection of the dump")
            }
            DatabaseRestoreType::Libsql => (
                "sqlite3",
                "runs the dump's statements, which drop and recreate every table of the dump",
            ),
            DatabaseRestoreType::Redis => (
                "redis-cli --pipe",
                "runs the dump's statements, which replace the keys of the dump",
            ),
            // Its steps are said above; the pair is here so the list is whole.
            DatabaseRestoreType::Clickhouse => (
                "RESTORE DATABASE ... FROM File(...)",
                "makes every table of the archive in the database",
            ),
            DatabaseRestoreType::Sqlite => (
                "sqlite3 -bail, waiting out a locked file for up to 30 s",
                "runs the dump's statements into the file, and stops at its first error",
            ),
        };
        plan.steps.extend([
            format!("Stream {key} from the bucket {} straight into {tool} in the container {container}: the file is written nowhere", s3.bucket()),
            format!("{tool} {} in the database {}", into, target.database),
        ]);
        if matches!(target.database_type, DatabaseRestoreType::Sqlite) {
            plan.warn(match plan.data_lost.tables.unwrap_or(0) {
                0 => "the target holds nothing, so nothing is lost".to_owned(),
                held => format!(
                    "the {held} {} the target holds are gone afterwards, dropped before the \
                     restore as overwrite asked",
                    if held == 1 { "table" } else { "tables" }
                ),
            });
        } else {
            plan.warn(
                "the rows the target holds in the tables of the dump are gone afterwards; a table the \
                 dump does not hold is left as it is",
            );
        }
    }

    plan.can_restore = plan.errors.is_empty();
    Ok(plan)
}

impl RestorePlan {
    /// The plan as the log of a restore tells it, before the restore starts.
    #[must_use]
    pub fn log_lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "The restore of {} into the container {} was planned before anything changed:",
            self.s3_key.as_deref().unwrap_or(&format!(
                "the archive up to {}",
                self.restore_to.as_deref().unwrap_or("")
            )),
            self.target.container_name
        )];
        lines.extend(self.steps.iter().map(|step| format!("  {step}")));
        lines.extend(self.warnings.iter().map(|line| format!("  Look at this first: {line}")));
        lines.extend(self.errors.iter().map(|line| format!("  Refused: {line}")));
        lines
    }
}

#[cfg(test)]
mod pg_dump_header_tests {
    use super::pg_dump_header;

    /// The first 80 bytes of a real pg_dump 16.16 custom-format dump of a
    /// database named `app`, read with `od -An -tx1` on the test bed.
    const REAL_HEADER_HEX: &str = "\
        50 47 44 4d 50 01 0f 00 04 08 01 01 00 01 00 00         00 00 1b 00 00 00 00 10 00 00 00 00 0e 00 00 00         00 0b 00 00 00 00 7e 00 00 00 00 00 00 00 00 00         03 00 00 00 61 70 70 00 05 00 00 00 31 36 2e 31         36 00 05 00 00 00 31 36 2e 31 36 00 04 00 00 00";

    #[test]
    fn a_real_pg_dump_header_gives_the_server_version() {
        let bytes: Vec<u8> = REAL_HEADER_HEX
            .split_whitespace()
            .map(|pair| u8::from_str_radix(pair, 16).unwrap_or(0))
            .collect();
        assert_eq!(pg_dump_header(&bytes), Some(("16.16".to_owned(), "16.16".to_owned())));
        assert_eq!(pg_dump_header(&bytes[..20]), None);
        assert_eq!(pg_dump_header(b"not a dump at all, really"), None);
    }
}
