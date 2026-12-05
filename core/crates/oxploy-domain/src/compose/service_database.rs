//! The database services of a compose file (P06.S05, TPL-008).
//!
//! A service template names its databases by their image: `postgres:16`,
//! `mariadb:11`, `mongo:7`, `mysql:8.0`. What tells a database from an
//! application that merely uses one is the image's own name, read without its
//! registry and its tag: `ghcr.io/umami-software/umami:postgresql-latest` and
//! `registry.supertokens.io/supertokens/supertokens-postgresql` are
//! applications, and `supabase/postgres` and `twentycrm/twenty-postgres` are
//! databases.

use std::collections::HashMap;

use crate::compose::ComposeSpecification;

/// The engine of a database service, as the dumps and the restores of the
/// platform know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ServiceDatabaseEngine {
    /// PostgreSQL, and the images built on it: PostGIS, pgvector and TimescaleDB.
    Postgres,
    /// MySQL.
    Mysql,
    /// MariaDB.
    Mariadb,
    /// MongoDB.
    Mongo,
}

impl ServiceDatabaseEngine {
    /// The name the `backup` rows and the jobs give the engine.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
            Self::Mongo => "mongo",
        }
    }
}

/// A database service of a compose file, with the credentials its environment
/// names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceDatabase {
    /// The key of the service in the compose file, as written. A randomized
    /// compose deploys it with its suffix.
    pub service: String,
    /// What dumps the service.
    pub engine: ServiceDatabaseEngine,
    /// The image as the file names it, tag and registry included.
    pub image: String,
    /// The database a dump reads. `None` when the file names none and the
    /// image chooses none itself: a MySQL image with no `MYSQL_DATABASE`, or a
    /// MongoDB image with no `MONGO_INITDB_DATABASE`.
    pub database: Option<String>,
    /// The user a dump runs as. `None` when the image asks for none, as
    /// MongoDB does without `MONGO_INITDB_ROOT_USERNAME`.
    pub user: Option<String>,
    /// The password of that user, or `None` when the file gives none that can
    /// be read: it names a variable with no value, or it comes from a file.
    pub password: Option<String>,
}

/// The engine of the database image `image`, or `None` for an image that is not
/// a common database.
///
/// The image is read by the name of its repository alone, so `postgres:16-alpine`,
/// `docker.io/library/postgres` and `ghcr.io/immich-app/postgres` are the same
/// database, and so is anything whose repository ends in `-postgres`, as
/// `twentycrm/twenty-postgres` does. The PostgreSQL family is PostGIS, pgvector
/// and TimescaleDB beside PostgreSQL itself, whose images all carry `pg_dump`.
#[must_use]
pub fn service_database_engine(image: &str) -> Option<ServiceDatabaseEngine> {
    let reference = image.split_once('@').map_or(image, |(name, _digest)| name);
    let without_tag = match reference.rfind(':') {
        Some(at) if !reference[at..].contains('/') => &reference[..at],
        _ => reference,
    };
    let repository = without_tag.rsplit('/').next().unwrap_or_default();
    let postgres =
        matches!(repository, "postgres" | "postgresql" | "postgis" | "pgvector" | "timescale")
            || repository.starts_with("timescaledb")
            || repository.ends_with("-postgres");
    if postgres {
        Some(ServiceDatabaseEngine::Postgres)
    } else if matches!(repository, "mysql" | "mysql-server") {
        Some(ServiceDatabaseEngine::Mysql)
    } else if repository == "mariadb" {
        Some(ServiceDatabaseEngine::Mariadb)
    } else if repository == "mongo" {
        Some(ServiceDatabaseEngine::Mongo)
    } else {
        None
    }
}

/// Read `value` as compose reads the value of an environment variable: `$$`
/// is a dollar sign, and `$NAME`, `${NAME}`, `${NAME:-default}`, `${NAME-default}`,
/// `${NAME:+other}` and `${NAME+other}` are read through `resolve`.
///
/// Answer `None` when the value depends on a variable that `resolve` does not
/// hold, one named without a default or one that `${NAME:?...}` or `${NAME?...}`
/// makes mandatory, and for a reference compose would refuse: a lone `$`, or a
/// name that is not a variable's.
#[must_use]
pub fn interpolate(value: &str, resolve: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find('$') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        if let Some(dollar) = after.strip_prefix('$') {
            out.push('$');
            rest = dollar;
            continue;
        }
        let (name, modifier, tail) = if let Some(body) = after.strip_prefix('{') {
            let close = body.find('}')?;
            let inner = &body[..close];
            let (name, modifier) = inner
                .find([':', '-', '+', '?'])
                .map_or((inner, None), |at| (&inner[..at], Some(&inner[at..])));
            (name, modifier, &body[close + 1..])
        } else {
            let end = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            (&after[..end], None, &after[end..])
        };
        if !is_variable_name(name) {
            return None;
        }
        let found = resolve(name);
        let replaced = match modifier {
            None => found?,
            Some(modifier) => {
                let (when_empty, modifier) =
                    modifier.strip_prefix(':').map_or((false, modifier), |rest| (true, rest));
                let set = found.as_deref().filter(|value| !when_empty || !value.is_empty());
                let mut chars = modifier.chars();
                let operation = chars.next()?;
                let other = chars.as_str();
                match operation {
                    '-' => Some(set.unwrap_or(other).to_owned()),
                    '+' => set.map(|_| other.to_owned()),
                    _ => set.map(str::to_owned),
                }?
            }
        };
        out.push_str(&replaced);
        rest = tail;
    }
    out.push_str(rest);
    Some(out)
}

/// Whether `name` is a name compose gives a variable: a letter or an
/// underscore, then letters, digits and underscores.
fn is_variable_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The environment of a service as compose hands it to the container: each
/// variable's value with its references read through `resolve`. A variable
/// the file passes through by name (`- KEY`, or `KEY:` with no value) takes
/// the value `resolve` holds under that name. `None` is a variable that is
/// left unset, and one whose value cannot be read.
fn environment(
    service: &crate::compose::ServiceDefinition,
    resolve: &dyn Fn(&str) -> Option<String>,
) -> HashMap<String, Option<String>> {
    let mut env = HashMap::new();
    match service.environment.as_ref() {
        Some(serde_yaml::Value::Sequence(entries)) => {
            for entry in entries {
                let Some(text) = entry.as_str() else { continue };
                if let Some((key, value)) = text.split_once('=') {
                    env.insert(key.trim().to_owned(), interpolate(value, resolve));
                } else {
                    let key = text.trim();
                    env.insert(key.to_owned(), resolve(key));
                }
            }
        }
        Some(serde_yaml::Value::Mapping(map)) => {
            for (key, value) in map {
                let Some(key) = key.as_str() else { continue };
                let value = match value {
                    serde_yaml::Value::Null => resolve(key),
                    serde_yaml::Value::String(text) => interpolate(text, resolve),
                    serde_yaml::Value::Bool(flag) => Some(flag.to_string()),
                    serde_yaml::Value::Number(number) => Some(number.to_string()),
                    _ => None,
                };
                env.insert(key.trim().to_owned(), value);
            }
        }
        _ => {}
    }
    env
}

/// The first of `names` the environment holds a value for.
fn value(env: &HashMap<String, Option<String>>, names: &[&str]) -> Option<String> {
    names
        .iter()
        .find_map(|name| env.get(*name).cloned().flatten())
        .filter(|value| !value.is_empty())
}

/// What the image of `engine` reads its user, its password and its database
/// from, as the entrypoint of each image documents them.
///
/// MySQL and MariaDB are dumped as `root` when its password is known, as a
/// managed MySQL is, since a user an image makes for one database cannot dump
/// the routines of the server. The PostgreSQL image names no database of its
/// own beyond that of its user, and asks for no password when its host
/// authentication is set to `trust`.
fn credentials(
    engine: ServiceDatabaseEngine,
    env: &HashMap<String, Option<String>>,
) -> (Option<String>, Option<String>, Option<String>) {
    match engine {
        ServiceDatabaseEngine::Postgres => {
            let user = value(env, &["POSTGRES_USER"]).unwrap_or_else(|| "postgres".to_owned());
            let database = value(env, &["POSTGRES_DB"]).unwrap_or_else(|| user.clone());
            (Some(user), value(env, &["POSTGRES_PASSWORD"]), Some(database))
        }
        ServiceDatabaseEngine::Mysql => {
            let database = value(env, &["MYSQL_DATABASE"]);
            match value(env, &["MYSQL_ROOT_PASSWORD"]) {
                Some(root) => (Some("root".to_owned()), Some(root), database),
                None => (
                    value(env, &["MYSQL_USER"]).or_else(|| Some("root".to_owned())),
                    value(env, &["MYSQL_PASSWORD"]),
                    database,
                ),
            }
        }
        ServiceDatabaseEngine::Mariadb => {
            let database = value(env, &["MARIADB_DATABASE", "MYSQL_DATABASE"]);
            match value(env, &["MARIADB_ROOT_PASSWORD", "MYSQL_ROOT_PASSWORD"]) {
                Some(root) => (Some("root".to_owned()), Some(root), database),
                None => (
                    value(env, &["MARIADB_USER", "MYSQL_USER"]).or_else(|| Some("root".to_owned())),
                    value(env, &["MARIADB_PASSWORD", "MYSQL_PASSWORD"]),
                    database,
                ),
            }
        }
        ServiceDatabaseEngine::Mongo => (
            value(env, &["MONGO_INITDB_ROOT_USERNAME"]),
            value(env, &["MONGO_INITDB_ROOT_PASSWORD"]),
            value(env, &["MONGO_INITDB_DATABASE"]),
        ),
    }
}

/// The database services of `spec`, by service name, with their credentials
/// read through `resolve`: the values of the variables the compose holds,
/// which is its stored environment.
///
/// A service without an image, or with an image that is no common database, is
/// not among them.
#[must_use]
pub fn detect_service_databases(
    spec: &ComposeSpecification,
    resolve: &dyn Fn(&str) -> Option<String>,
) -> Vec<ServiceDatabase> {
    let mut found: Vec<ServiceDatabase> = spec
        .services
        .iter()
        .flatten()
        .filter_map(|(service, definition)| {
            let image = definition.image.as_deref()?;
            let engine = service_database_engine(image)?;
            let (user, password, database) = credentials(engine, &environment(definition, resolve));
            Some(ServiceDatabase {
                service: service.clone(),
                engine,
                image: image.to_owned(),
                database,
                user,
                password,
            })
        })
        .collect();
    found.sort_by(|left, right| left.service.cmp(&right.service));
    found
}
