//! Common types for database service management.

use serde::{Deserialize, Serialize};

/// Database types supported by Oxploy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatabaseType {
    /// PostgreSQL 16+.
    Postgres,
    /// MySQL 8+.
    Mysql,
    /// MariaDB 11+.
    Mariadb,
    /// MongoDB 7+.
    Mongo,
    /// Redis 7+.
    Redis,
    /// LibSQL (Turso).
    Libsql,
}

/// Configuration for creating/deploying a database service.
#[derive(Debug, Clone)]
pub struct DatabaseConfig {
    /// Swarm service name (e.g. `myapp-postgres`).
    pub app_name: String,
    /// Docker image to deploy (e.g. `postgres:16`).
    pub docker_image: String,
    /// Host port to publish (None = internal-only / DNSRR).
    pub external_port: Option<u32>,
    /// Environment ID this database belongs to.
    pub environment_id: String,
    /// Server ID where the database should be deployed.
    pub server_id: Option<String>,
    /// Environment variables to pass to the container.
    pub env_vars: Vec<(String, String)>,
    /// Container path for the data volume mount.
    pub volume_path: String,
    /// Port the database listens on inside the container.
    pub internal_port: u32,
    /// Number of replicas (should be 1 for stateful databases).
    pub replicas: u64,
}

/// Connection info for a database instance.
#[derive(Debug, Clone, Serialize)]
pub struct ConnectionInfo {
    /// Hostname or IP of the database.
    pub host: String,
    /// Port the database is reachable on.
    pub port: u32,
    /// Internal URL (usable from within the Docker network).
    pub internal_url: String,
    /// External URL (reachable from outside, if an external port is mapped).
    pub external_url: Option<String>,
    /// Database username.
    pub username: Option<String>,
    /// Database password.
    pub password: Option<String>,
    /// Database name.
    pub database: Option<String>,
}

impl DatabaseType {
    /// Default Docker image for each database type.
    pub const fn default_image(self) -> &'static str {
        match self {
            Self::Postgres => "postgres:16",
            Self::Mysql => "mysql:8",
            Self::Mariadb => "mariadb:11",
            Self::Mongo => "mongo:7",
            Self::Redis => "redis:7",
            Self::Libsql => "ghcr.io/tursodatabase/libsql-server:latest",
        }
    }

    /// Default internal port for each database type.
    pub const fn default_port(self) -> u32 {
        match self {
            Self::Postgres => 5432,
            Self::Mysql | Self::Mariadb => 3306,
            Self::Mongo => 27017,
            Self::Redis => 6379,
            Self::Libsql => 8080,
        }
    }

    /// Default volume mount path inside the container.
    pub const fn default_volume_path(self) -> &'static str {
        match self {
            Self::Postgres => "/var/lib/postgresql/data",
            Self::Mysql | Self::Mariadb => "/var/lib/mysql",
            Self::Mongo => "/data/db",
            Self::Redis => "/data",
            Self::Libsql => "/var/lib/sqld",
        }
    }

    /// Generate the standard environment variables for this database type.
    ///
    /// These are the init-time env vars that configure the database on first
    /// boot (e.g. `POSTGRES_PASSWORD`, `MYSQL_ROOT_PASSWORD`).
    pub fn build_env_vars(
        self,
        db_name: Option<&str>,
        username: Option<&str>,
        password: Option<&str>,
        root_password: Option<&str>,
    ) -> Vec<(String, String)> {
        let mut vars = Vec::new();
        match self {
            Self::Postgres => {
                if let Some(name) = db_name {
                    vars.push(("POSTGRES_DB".into(), name.into()));
                }
                if let Some(user) = username {
                    vars.push(("POSTGRES_USER".into(), user.into()));
                }
                if let Some(pass) = password {
                    vars.push(("POSTGRES_PASSWORD".into(), pass.into()));
                }
            }
            Self::Mysql => {
                if let Some(name) = db_name {
                    vars.push(("MYSQL_DATABASE".into(), name.into()));
                }
                if let (Some(user), Some(pass)) = (username, password)
                    && user != "root"
                {
                    vars.push(("MYSQL_USER".into(), user.into()));
                    vars.push(("MYSQL_PASSWORD".into(), pass.into()));
                }
                if let Some(rp) = root_password {
                    vars.push(("MYSQL_ROOT_PASSWORD".into(), rp.into()));
                }
            }
            Self::Mariadb => {
                if let Some(name) = db_name {
                    vars.push(("MARIADB_DATABASE".into(), name.into()));
                }
                if let Some(user) = username {
                    vars.push(("MARIADB_USER".into(), user.into()));
                }
                if let Some(pass) = password {
                    vars.push(("MARIADB_PASSWORD".into(), pass.into()));
                }
                if let Some(rp) = root_password {
                    vars.push(("MARIADB_ROOT_PASSWORD".into(), rp.into()));
                }
            }
            Self::Mongo => {
                if let Some(user) = username {
                    vars.push(("MONGO_INITDB_ROOT_USERNAME".into(), user.into()));
                }
                if let Some(pass) = password {
                    vars.push(("MONGO_INITDB_ROOT_PASSWORD".into(), pass.into()));
                }
            }
            Self::Redis => {
                if let Some(pass) = password {
                    vars.push(("REDIS_PASSWORD".into(), pass.into()));
                }
            }
            Self::Libsql => {
                if let Some(user) = username {
                    vars.push(("SQLD_USER".into(), user.into()));
                }
                if let Some(pass) = password {
                    // Use base64-encoded basic auth as required by libsql-server.
                    use base64::Engine;
                    let credentials = format!("{}:{}", username.unwrap_or("admin"), pass);
                    let encoded = base64::engine::general_purpose::STANDARD.encode(credentials);
                    vars.push(("SQLD_HTTP_AUTH".into(), format!("basic:{encoded}")));
                }
            }
        }
        vars
    }

    /// Build a connection string for this database type.
    pub fn connection_string(self, info: &ConnectionInfo) -> String {
        match self {
            Self::Postgres => {
                let user = info.username.as_deref().unwrap_or("postgres");
                let pass = info.password.as_deref().unwrap_or("");
                let db = info.database.as_deref().unwrap_or("postgres");
                format!(
                    "postgresql://{user}:{pass}@{host}:{port}/{db}",
                    host = info.host,
                    port = info.port,
                )
            }
            Self::Mysql | Self::Mariadb => {
                let user = info.username.as_deref().unwrap_or("root");
                let pass = info.password.as_deref().unwrap_or("");
                let db = info.database.as_deref().unwrap_or("mysql");
                format!(
                    "mysql://{user}:{pass}@{host}:{port}/{db}",
                    host = info.host,
                    port = info.port,
                )
            }
            Self::Mongo => {
                let user = info.username.as_deref().unwrap_or("admin");
                let pass = info.password.as_deref().unwrap_or("");
                format!("mongodb://{user}:{pass}@{host}:{port}", host = info.host, port = info.port)
            }
            Self::Redis => {
                let pass = info.password.as_deref().unwrap_or("");
                if pass.is_empty() {
                    format!("redis://{host}:{port}", host = info.host, port = info.port)
                } else {
                    format!("redis://:{pass}@{host}:{port}", host = info.host, port = info.port)
                }
            }
            Self::Libsql => {
                format!("http://{host}:{port}", host = info.host, port = info.port)
            }
        }
    }
}

/// Data-volume container path for an engine wire name.
///
/// Used by the engine routers when binding the `{app}-data` named volume
/// (databases-backups task 1). Returns `None` for unknown engines.
#[must_use]
pub fn engine_volume_path(engine: &str) -> Option<&'static str> {
    match engine {
        "postgres" => Some("/var/lib/postgresql/data"),
        "mysql" | "mariadb" => Some("/var/lib/mysql"),
        "mongo" => Some("/data/db"),
        "redis" => Some("/data"),
        "libsql" => Some("/var/lib/sqld"),
        _ => None,
    }
}

/// Container-internal listen port for an engine wire name.
///
/// Used when publishing an external port (databases-backups task 6).
/// Returns `None` for unknown engines.
#[must_use]
pub fn engine_internal_port(engine: &str) -> Option<u32> {
    match engine {
        "postgres" => Some(5432),
        "mysql" | "mariadb" => Some(3306),
        "mongo" => Some(27017),
        "redis" => Some(6379),
        "libsql" => Some(8080),
        _ => None,
    }
}

/// One managed database engine, with everything the shared engine router
/// and the deploy job need to run it (P07.S02).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    /// PostgreSQL 16+.
    Postgres,
    /// MySQL 8+.
    Mysql,
    /// MariaDB 11+.
    Mariadb,
    /// MongoDB 7+.
    Mongo,
    /// Redis 7+.
    Redis,
    /// LibSQL (Turso).
    Libsql,
    /// KeyDB, which speaks the Redis protocol.
    Keydb,
    /// Dragonfly, which speaks the Redis protocol.
    Dragonfly,
    /// ClickHouse.
    Clickhouse,
    /// SQLite as a managed resource: a file in a volume, with no port and no user.
    Sqlite,
}

/// The decrypted credentials and settings of one database, as its engine's
/// environment and command are built from them.
#[derive(Debug, Clone, Copy, Default)]
pub struct EngineSecrets<'a> {
    /// The database the image creates, for the engines that have one.
    pub database_name: Option<&'a str>,
    /// The application user, for the engines that have one.
    pub database_user: Option<&'a str>,
    /// The application user's password.
    pub password: &'a str,
    /// The superuser's password, for the images that make one.
    pub root_password: Option<&'a str>,
    /// The node and ports of `sqld`, which only LibSQL has.
    pub sqld: Option<SqldSecrets<'a>>,
}

/// What `sqld` is told about its node: it reads these at startup alone.
#[derive(Debug, Clone, Copy, Default)]
pub struct SqldSecrets<'a> {
    /// Whether this node is a replica of another.
    pub replica: bool,
    /// The gRPC address of the primary, which a replica cannot start without.
    pub primary_url: Option<&'a str>,
    /// Whether to start the admin API, which listens only when told where.
    pub admin_api: bool,
}

/// The health check of an engine's container: the arguments of Docker's
/// `test`, which the container runs against itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealthCheck {
    /// `CMD-SHELL` and a shell line, or `CMD` and a program.
    pub test: &'static [&'static str],
}

/// How an engine with dump tools dumps one database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dump {
    /// A program in the engine's image that writes the dump to its standard
    /// output. `$database` in an argument is the database's name, and
    /// `password_variable`, when set, is the environment the tool reads the
    /// password from, so that no command line carries it.
    ToStdout {
        /// The program to run.
        program: &'static str,
        /// Its arguments.
        arguments: &'static [&'static str],
        /// The environment variable that holds the password.
        password_variable: Option<&'static str>,
    },
    /// ClickHouse's `BACKUP DATABASE`: the server writes an archive under
    /// `/var/lib/clickhouse/backups`, which is then read out of the container.
    ToFile,
}

impl Engine {
    /// Every engine, in the order the product lists them.
    pub const ALL: [Self; 10] = [
        Self::Postgres,
        Self::Mysql,
        Self::Mariadb,
        Self::Mongo,
        Self::Redis,
        Self::Libsql,
        Self::Keydb,
        Self::Dragonfly,
        Self::Clickhouse,
        Self::Sqlite,
    ];

    /// The name of the engine on the wire: its route, its label on its
    /// container and its kind in a queued deploy.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
            Self::Mongo => "mongo",
            Self::Redis => "redis",
            Self::Libsql => "libsql",
            Self::Keydb => "keydb",
            Self::Dragonfly => "dragonfly",
            Self::Clickhouse => "clickhouse",
            Self::Sqlite => "sqlite",
        }
    }

    /// The engine a wire name names, or `None` when it names none.
    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|engine| engine.slug() == raw)
    }

    /// The engine as its name is written for people.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Postgres => "Postgres",
            Self::Mysql => "MySQL",
            Self::Mariadb => "MariaDB",
            Self::Mongo => "MongoDB",
            Self::Redis => "Redis",
            Self::Libsql => "LibSQL",
            Self::Keydb => "KeyDB",
            Self::Dragonfly => "Dragonfly",
            Self::Clickhouse => "ClickHouse",
            Self::Sqlite => "SQLite",
        }
    }

    /// The image a database of this engine runs when none was chosen.
    pub const fn default_image(self) -> &'static str {
        match self {
            Self::Postgres => "postgres:16-alpine",
            Self::Mysql => "mysql:8",
            Self::Mariadb => "mariadb:11",
            Self::Mongo => "mongo:7",
            Self::Redis => "redis:7-alpine",
            Self::Libsql => "ghcr.io/tursodatabase/libsql-server:latest",
            Self::Keydb => "eqalpha/keydb:latest",
            Self::Dragonfly => "docker.dragonflydb.io/dragonflydb/dragonfly:latest",
            Self::Clickhouse => "clickhouse/clickhouse-server:latest",
            Self::Sqlite => "peakimages/sqlite:3.54.1-v0.2.0",
        }
    }

    /// The port the engine listens on inside its container, which a published
    /// external port is forwarded to. SQLite is a file, so it has none.
    pub const fn internal_port(self) -> Option<u16> {
        match self {
            Self::Postgres => Some(5432),
            Self::Mysql | Self::Mariadb => Some(3306),
            Self::Mongo => Some(27017),
            Self::Redis | Self::Keydb | Self::Dragonfly => Some(6379),
            Self::Libsql => Some(8080),
            // The native protocol, which `clickhouse-client` speaks; HTTP is on 8123.
            Self::Clickhouse => Some(9000),
            Self::Sqlite => None,
        }
    }

    /// The directory inside the container where the engine keeps its data,
    /// which the database's volume is bound to.
    pub const fn volume_path(self) -> &'static str {
        match self {
            Self::Postgres => "/var/lib/postgresql/data",
            Self::Mysql | Self::Mariadb => "/var/lib/mysql",
            Self::Mongo => "/data/db",
            Self::Redis | Self::Keydb | Self::Dragonfly => "/data",
            Self::Libsql => "/var/lib/sqld",
            Self::Clickhouse => "/var/lib/clickhouse",
            Self::Sqlite => "/var/lib/sqlite",
        }
    }

    /// Whether a database of this engine has a database of its own. MongoDB
    /// authenticates its user on `admin`, Redis keeps no databases, and
    /// LibSQL's database is its own row.
    pub const fn has_database_name(self) -> bool {
        matches!(
            self,
            Self::Postgres | Self::Mysql | Self::Mariadb | Self::Clickhouse | Self::Sqlite
        )
    }

    /// Whether a database of this engine has an application user.
    pub const fn has_database_user(self) -> bool {
        !matches!(self, Self::Redis | Self::Keydb | Self::Dragonfly | Self::Sqlite)
    }

    /// Whether the image makes a superuser beside the application user.
    pub const fn has_root_password(self) -> bool {
        matches!(self, Self::Mysql | Self::Mariadb)
    }

    /// Whether the engine stores extra arguments for its container.
    pub const fn has_args(self) -> bool {
        !matches!(self, Self::Libsql)
    }

    /// Whether the image takes its password on the command line: the official
    /// Redis image and the images like it ignore `REDIS_PASSWORD`.
    pub const fn requires_pass_on_command_line(self) -> bool {
        matches!(self, Self::Redis | Self::Keydb | Self::Dragonfly)
    }

    /// The environment of the engine's container: what the image reads when
    /// it first starts to make the database and its users.
    pub fn env(self, secrets: &EngineSecrets<'_>) -> Vec<(String, String)> {
        let mut vars = Vec::new();
        let pair = |key: &str, value: &str| (key.to_owned(), value.to_owned());
        match self {
            Self::Postgres => {
                if let Some(name) = secrets.database_name {
                    vars.push(pair("POSTGRES_DB", name));
                }
                if let Some(user) = secrets.database_user {
                    vars.push(pair("POSTGRES_USER", user));
                }
                vars.push(pair("POSTGRES_PASSWORD", secrets.password));
            }
            Self::Mysql => {
                if let Some(name) = secrets.database_name {
                    vars.push(pair("MYSQL_DATABASE", name));
                }
                if let Some(user) = secrets.database_user {
                    vars.push(pair("MYSQL_USER", user));
                }
                vars.push(pair("MYSQL_PASSWORD", secrets.password));
                if let Some(root) = secrets.root_password {
                    vars.push(pair("MYSQL_ROOT_PASSWORD", root));
                }
            }
            Self::Mariadb => {
                if let Some(name) = secrets.database_name {
                    vars.push(pair("MARIADB_DATABASE", name));
                }
                if let Some(user) = secrets.database_user {
                    vars.push(pair("MARIADB_USER", user));
                }
                vars.push(pair("MARIADB_PASSWORD", secrets.password));
                if let Some(root) = secrets.root_password {
                    vars.push(pair("MARIADB_ROOT_PASSWORD", root));
                }
            }
            Self::Mongo => {
                if let Some(user) = secrets.database_user {
                    vars.push(pair("MONGO_INITDB_ROOT_USERNAME", user));
                }
                vars.push(pair("MONGO_INITDB_ROOT_PASSWORD", secrets.password));
            }
            Self::Redis | Self::Keydb | Self::Dragonfly => {
                vars.push(pair("REDIS_PASSWORD", secrets.password));
            }
            Self::Libsql => {
                let sqld = secrets.sqld.unwrap_or_default();
                vars.push(pair("SQLD_NODE", if sqld.replica { "replica" } else { "primary" }));
                // Only a replica reads the primary's address.
                if let Some(url) = sqld.primary_url {
                    vars.push(pair("SQLD_PRIMARY_URL", url));
                }
                // The admin API takes no password of its own, so it starts only when told where.
                if sqld.admin_api {
                    vars.push(pair("SQLD_ADMIN_LISTEN_ADDR", "0.0.0.0:5000"));
                }
                // `sqld` has no user or password variables: it reads basic auth.
                let user = secrets.database_user.unwrap_or("admin");
                vars.push(pair("SQLD_HTTP_AUTH", &sqld_http_auth(user, secrets.password)));
            }
            Self::Clickhouse => {
                if let Some(user) = secrets.database_user {
                    vars.push(pair("CLICKHOUSE_USER", user));
                }
                vars.push(pair("CLICKHOUSE_PASSWORD", secrets.password));
                if let Some(name) = secrets.database_name {
                    vars.push(pair("CLICKHOUSE_DB", name));
                }
            }
            Self::Sqlite => {
                if let Some(name) = secrets.database_name {
                    vars.push(pair("SQLITE_DATABASES", name));
                }
            }
        }
        vars
    }

    /// The command the container runs when the database stored none: the
    /// server with its password, for the engines that take it there, followed
    /// by the stored extra arguments.
    pub fn server_command(self, password: &str, extra_args: Vec<String>) -> Vec<String> {
        let mut cmd = vec![
            match self {
                Self::Redis => "redis-server",
                Self::Keydb => "keydb-server",
                Self::Dragonfly => "dragonfly",
                _ => return extra_args,
            }
            .to_owned(),
        ];
        if !password.is_empty() {
            cmd.push("--requirepass".to_owned());
            cmd.push(password.to_owned());
        }
        if self == Self::Keydb {
            // KeyDB keeps its data better with append-only files, as Coolify starts it.
            cmd.push("--appendonly".to_owned());
            cmd.push("yes".to_owned());
        }
        cmd.extend(extra_args);
        cmd
    }

    /// The health check of a container of this engine.
    ///
    /// The official images of PostgreSQL, MySQL and MariaDB first start a
    /// temporary server for their setup that listens on the Unix socket alone,
    /// and MongoDB a temporary `mongod` on loopback without authentication. So
    /// every probe goes over TCP, as a client with the engine's own
    /// credentials, which it reads from the container's environment.
    pub const fn health_check(self) -> HealthCheck {
        HealthCheck {
            test: match self {
                Self::Postgres => &[
                    "CMD-SHELL",
                    r#"PGPASSWORD="$POSTGRES_PASSWORD" psql -X -h 127.0.0.1 -U "$POSTGRES_USER" -d postgres -Atc 'select 1' >/dev/null 2>&1"#,
                ],
                Self::Mysql => &[
                    "CMD-SHELL",
                    r#"mysql -h 127.0.0.1 -u "$MYSQL_USER" -p"$MYSQL_PASSWORD" "$MYSQL_DATABASE" -N -B -e 'select 1' >/dev/null 2>&1"#,
                ],
                Self::Mariadb => &[
                    "CMD-SHELL",
                    r#"mariadb -h 127.0.0.1 -u "$MARIADB_USER" -p"$MARIADB_PASSWORD" "$MARIADB_DATABASE" -N -B -e 'select 1' >/dev/null 2>&1"#,
                ],
                // The `mongod` that stays listens on every interface; the temporary one on loopback alone.
                Self::Mongo => &[
                    "CMD-SHELL",
                    r#"mongosh --quiet --host "$(hostname)" -u "$MONGO_INITDB_ROOT_USERNAME" -p "$MONGO_INITDB_ROOT_PASSWORD" --authenticationDatabase admin --eval 'db.adminCommand({ ping: 1 }).ok || quit(1)' >/dev/null 2>&1"#,
                ],
                Self::Redis | Self::Dragonfly => &[
                    "CMD-SHELL",
                    r#"REDISCLI_AUTH="$REDIS_PASSWORD" redis-cli ping 2>/dev/null | grep -q PONG"#,
                ],
                Self::Keydb => &[
                    "CMD-SHELL",
                    r#"REDISCLI_AUTH="$REDIS_PASSWORD" keydb-cli ping 2>/dev/null | grep -q PONG"#,
                ],
                // The image has no HTTP client: bash asks the one route that needs no credentials.
                Self::Libsql => &[
                    "CMD-SHELL",
                    r#"bash -c 'exec 3<>/dev/tcp/127.0.0.1/8080 && printf "GET /health HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n" >&3 && head -n 1 <&3 | grep -q " 200 "'"#,
                ],
                Self::Clickhouse => &[
                    "CMD-SHELL",
                    r#"clickhouse-client --user "$CLICKHOUSE_USER" --password "$CLICKHOUSE_PASSWORD" --query 'SELECT 1' >/dev/null 2>&1"#,
                ],
                // The image ships this script, which runs `SELECT 1` against each database.
                Self::Sqlite => &["CMD", "healthcheck.sh"],
            },
        }
    }

    /// How the engine dumps a database, or `None` where it has no dump tool.
    pub const fn dump(self) -> Option<Dump> {
        Some(match self {
            Self::Postgres => Dump::ToStdout {
                program: "pg_dump",
                arguments: &["-U", "$user", "-d", "$database", "--format=custom"],
                password_variable: Some("PGPASSWORD"),
            },
            Self::Mysql | Self::Mariadb => Dump::ToStdout {
                program: "mysqldump",
                arguments: &[
                    "-u",
                    "$user",
                    "--single-transaction",
                    "--routines",
                    "--triggers",
                    "$database",
                ],
                password_variable: Some("MYSQL_PWD"),
            },
            Self::Mongo => Dump::ToStdout {
                program: "mongodump",
                arguments: &["--db", "$database", "--archive"],
                password_variable: None,
            },
            Self::Libsql => Dump::ToStdout {
                program: "sqlite3",
                arguments: &["/var/lib/libsql/$database", ".dump"],
                password_variable: None,
            },
            Self::Clickhouse => Dump::ToFile,
            Self::Sqlite => Dump::ToStdout {
                program: "sqlite3",
                arguments: &["/var/lib/sqlite/$database", ".dump"],
                password_variable: None,
            },
            Self::Redis | Self::Keydb | Self::Dragonfly => return None,
        })
    }
}

/// The value that makes `sqld` require the stored credentials.
///
/// `sqld` reads basic auth from `SQLD_HTTP_AUTH`, so without this any client
/// could read and write.
fn sqld_http_auth(user: &str, password: &str) -> String {
    use base64::Engine;
    let credentials = format!("{user}:{password}");
    format!("basic:{}", base64::engine::general_purpose::STANDARD.encode(credentials))
}

impl std::fmt::Display for DatabaseType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Postgres => write!(f, "postgres"),
            Self::Mysql => write!(f, "mysql"),
            Self::Mariadb => write!(f, "mariadb"),
            Self::Mongo => write!(f, "mongo"),
            Self::Redis => write!(f, "redis"),
            Self::Libsql => write!(f, "libsql"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> ConnectionInfo {
        ConnectionInfo {
            host: "db.example.com".into(),
            port: 5432,
            internal_url: "postgres://internal".into(),
            external_url: None,
            username: Some("admin".into()),
            password: Some("secret".into()),
            database: Some("mydb".into()),
        }
    }

    #[test]
    fn default_images() {
        assert_eq!(DatabaseType::Postgres.default_image(), "postgres:16");
        assert_eq!(DatabaseType::Mysql.default_image(), "mysql:8");
        assert_eq!(DatabaseType::Mariadb.default_image(), "mariadb:11");
        assert_eq!(DatabaseType::Mongo.default_image(), "mongo:7");
        assert_eq!(DatabaseType::Redis.default_image(), "redis:7");
        assert!(DatabaseType::Libsql.default_image().contains("libsql"));
    }

    #[test]
    fn default_ports() {
        assert_eq!(DatabaseType::Postgres.default_port(), 5432);
        assert_eq!(DatabaseType::Mysql.default_port(), 3306);
        assert_eq!(DatabaseType::Mariadb.default_port(), 3306);
        assert_eq!(DatabaseType::Mongo.default_port(), 27017);
        assert_eq!(DatabaseType::Redis.default_port(), 6379);
        assert_eq!(DatabaseType::Libsql.default_port(), 8080);
    }

    #[test]
    fn default_volume_paths() {
        assert_eq!(DatabaseType::Postgres.default_volume_path(), "/var/lib/postgresql/data");
        assert_eq!(DatabaseType::Mysql.default_volume_path(), "/var/lib/mysql");
        assert_eq!(DatabaseType::Redis.default_volume_path(), "/data");
    }

    #[test]
    fn postgres_connection_string() {
        let s = DatabaseType::Postgres.connection_string(&info());
        assert!(s.starts_with("postgresql://admin:secret@"));
        assert!(s.contains("/mydb"));
    }

    #[test]
    fn mysql_connection_string() {
        let s = DatabaseType::Mysql.connection_string(&info());
        assert!(s.starts_with("mysql://admin:secret@"));
    }

    #[test]
    fn redis_connection_string_with_password() {
        let s = DatabaseType::Redis.connection_string(&info());
        assert!(s.starts_with("redis://:secret@"));
    }

    #[test]
    fn redis_connection_string_without_password() {
        let i = ConnectionInfo { password: None, ..info() };
        let s = DatabaseType::Redis.connection_string(&i);
        assert!(s.starts_with("redis://db.example.com:"));
        assert!(!s.contains(":secret"));
    }

    #[test]
    fn mongo_connection_string() {
        let s = DatabaseType::Mongo.connection_string(&info());
        assert!(s.starts_with("mongodb://admin:secret@"));
    }

    #[test]
    fn libsql_connection_string() {
        let s = DatabaseType::Libsql.connection_string(&info());
        assert!(s.starts_with("http://db.example.com:"));
    }

    #[test]
    fn postgres_env_vars() {
        let vars = DatabaseType::Postgres.build_env_vars(
            Some("mydb"),
            Some("admin"),
            Some("secret"),
            None,
        );
        assert_eq!(
            vars.iter().find(|(k, _)| k == "POSTGRES_DB").map(|(_, v)| v.as_str()),
            Some("mydb")
        );
        assert_eq!(
            vars.iter().find(|(k, _)| k == "POSTGRES_USER").map(|(_, v)| v.as_str()),
            Some("admin")
        );
        assert_eq!(
            vars.iter().find(|(k, _)| k == "POSTGRES_PASSWORD").map(|(_, v)| v.as_str()),
            Some("secret")
        );
    }

    #[test]
    fn mysql_root_user_omits_user_var() {
        let vars = DatabaseType::Mysql.build_env_vars(
            Some("mydb"),
            Some("root"),
            Some("secret"),
            Some("rootpass"),
        );
        assert!(vars.iter().all(|(k, _)| k != "MYSQL_USER"));
        assert_eq!(
            vars.iter().find(|(k, _)| k == "MYSQL_ROOT_PASSWORD").map(|(_, v)| v.as_str()),
            Some("rootpass")
        );
    }

    #[test]
    fn redis_env_vars() {
        let vars = DatabaseType::Redis.build_env_vars(None, None, Some("redispass"), None);
        assert_eq!(vars.len(), 1);
        assert_eq!(vars[0], ("REDIS_PASSWORD".into(), "redispass".into()));
    }

    #[test]
    fn engine_volume_paths() {
        assert_eq!(engine_volume_path("postgres"), Some("/var/lib/postgresql/data"));
        assert_eq!(engine_volume_path("mariadb"), Some("/var/lib/mysql"));
        assert_eq!(engine_volume_path("unknown"), None);
    }

    #[test]
    fn engine_internal_ports() {
        assert_eq!(engine_internal_port("postgres"), Some(5432));
        assert_eq!(engine_internal_port("redis"), Some(6379));
        assert_eq!(engine_internal_port("unknown"), None);
    }

    #[test]
    fn display() {
        assert_eq!(DatabaseType::Postgres.to_string(), "postgres");
        assert_eq!(DatabaseType::Libsql.to_string(), "libsql");
    }

    #[test]
    fn serde_roundtrip() {
        for db in [
            DatabaseType::Postgres,
            DatabaseType::Mysql,
            DatabaseType::Mariadb,
            DatabaseType::Mongo,
            DatabaseType::Redis,
            DatabaseType::Libsql,
        ] {
            let json = serde_json::to_string(&db).unwrap();
            let back: DatabaseType = serde_json::from_str(&json).unwrap();
            assert_eq!(db, back);
        }
    }

    /// Regression (P00.S09): only `REDIS_PASSWORD` was set, and the official
    /// image ignores it. `redis-cli ping` answered `PONG` with no password.
    #[test]
    fn redis_command_enforces_the_password() {
        assert_eq!(
            Engine::Redis.server_command("s3cret", Vec::new()),
            vec!["redis-server", "--requirepass", "s3cret"]
        );
    }

    #[test]
    fn redis_command_keeps_stored_extra_args() {
        let extra = vec!["--appendonly".to_owned(), "yes".to_owned()];
        assert_eq!(
            Engine::Redis.server_command("p", extra),
            vec!["redis-server", "--requirepass", "p", "--appendonly", "yes"]
        );
    }

    /// Regression (P00.S09): `SQLD_DB_USER` and `SQLD_DB_PASS` do not exist in
    /// `sqld`, so stored credentials were never enforced.
    #[test]
    fn sqld_auth_uses_basic_credentials() {
        let secrets = EngineSecrets {
            database_user: Some("app"),
            password: "s3cret",
            ..EngineSecrets::default()
        };
        assert!(
            Engine::Libsql
                .env(&secrets)
                .contains(&("SQLD_HTTP_AUTH".to_owned(), "basic:YXBwOnMzY3JldA==".to_owned()))
        );
    }
}
