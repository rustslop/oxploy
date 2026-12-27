//! Common types for database service management.

use oxploy_domain::transfer::TransferResourceKind;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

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
    /// Valkey, which speaks the Redis protocol (P07.S06).
    Valkey,
    /// PostgreSQL with the PostGIS extensions installed, which the image makes in its database.
    Postgis,
    /// PostgreSQL with the TimescaleDB extension, which its server preloads.
    Timescaledb,
    /// RustFS, S3-compatible object storage: an access key and a secret key, and no database.
    Rustfs,
    /// Cassandra: a wide-column store whose first superuser (`cassandra`) is made by the image
    /// with the password `cassandra`, changed by the deploy once the node is up (DBS-028).
    Cassandra,
    /// ScyllaDB: Cassandra's protocol and CQL, with the same first superuser (DBS-028).
    Scylladb,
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

/// The file inside a database's container that holds the password its health probe reads after
/// a password change wrote it there (P07.S08).
///
/// A change cannot reach the environment of a running container, which is where every probe reads
/// the password until then. The file is in the container's own writable layer, so it is gone with
/// the container: a container made again reads the row's password, which the change updated.
pub const PROBE_PASSWORD_FILE: &str = "/var/run/oxploy-password";

/// The `sh -c` line that writes a password into [`PROBE_PASSWORD_FILE`].
///
/// It is builtins alone, so it wants no program of the image. The password comes in the
/// environment of the exec as `OXPLOY_PASSWORD`, so it is on no command line.
pub fn probe_password_line() -> String {
    format!("umask 077; printf '%s' \"$OXPLOY_PASSWORD\" > {PROBE_PASSWORD_FILE}")
}

/// `text` as a string literal of MySQL and MariaDB, quotes included (DBS-038). They read a
/// backslash as the start of an escape, so it is doubled; `'` is doubled, as PostgreSQL reads it.
pub fn sql_literal(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "''"))
}

/// The user `name` as MySQL and MariaDB name one, from any host, as the image makes the
/// application user.
pub fn sql_account(name: &str) -> String {
    format!("'{}'@'%'", name.replace('\'', "''"))
}

/// The health check of an engine's container: the arguments of Docker's
/// `test`, which the container runs against itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthCheck {
    /// `CMD-SHELL` and a shell line, or `CMD` and a program.
    pub test: Vec<String>,
}

/// The custom config of an engine's database: where the deploy mounts the file, how the server
/// is made to read it, and the check the engine offers for it (P07.S04).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineConfig {
    /// The file inside the container that the config is mounted as, read-only.
    pub path: &'static str,
    /// What the server needs on its command line to read the file, where `$config` is its path.
    /// Empty where the image reads the directory the file is in by itself.
    pub args: &'static [&'static str],
    /// The check the engine offers for its config file: the program and the arguments of a
    /// one-off container of the image with the file mounted at `path`, which ends with 0 when
    /// the file is good. `None` where the engine offers no check command.
    pub check: Option<&'static [&'static str]>,
    /// The user of the image the check runs as: neither server starts as root.
    pub check_user: &'static str,
}

/// The directory an engine's image runs init scripts from, and the file ends it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InitDirectory {
    /// The directory inside the container, which the deploy mounts read-only.
    pub path: &'static str,
    /// The file ends the image runs, without the dot and in the order it tries them.
    pub extensions: &'static [&'static str],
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

/// What a client is told to ask of the connection to a database that speaks TLS (P07.S03).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SslMode {
    /// The connection is encrypted, and the server is not checked.
    Require,
    /// The connection is encrypted, and the server's certificate is signed by the CA of its
    /// server; the name it answers to is not checked.
    VerifyCa,
    /// The connection is encrypted, the certificate is signed by the CA, and it names the host
    /// the client asked for.
    VerifyFull,
}

impl SslMode {
    /// The three modes, in the order the product lists them.
    pub const ALL: [Self; 3] = [Self::Require, Self::VerifyCa, Self::VerifyFull];

    /// The mode as a row and a request write it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Require => "require",
            Self::VerifyCa => "verify-ca",
            Self::VerifyFull => "verify-full",
        }
    }

    /// The mode `raw` names, or why it names none.
    pub fn parse(raw: &str) -> Result<Self, String> {
        Self::ALL.into_iter().find(|mode| mode.as_str() == raw).ok_or_else(|| {
            format!("unknown ssl_mode {raw:?} (expected require, verify-ca or verify-full)")
        })
    }

    /// Whether the client checks the server's certificate against the CA.
    pub const fn checks_certificate(self) -> bool {
        !matches!(self, Self::Require)
    }
}

/// Where a client is told to keep the CA of a server, which `GET /{engine}/{id}/ca` gives it:
/// the connection string names this file (P07.S03).
pub const CA_FILE: &str = "/etc/ssl/certs/oxploy-ca.crt";

/// A file the deploy writes beside the certificate files and mounts read-only, from which the
/// server reads its TLS (P07.S21): ClickHouse reads a file in `config.d`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TlsConfigFile {
    /// Where inside the container the file is mounted, read-only.
    pub path: &'static str,
    /// What the file holds, with `$dir` standing for the directory of the certificate files.
    pub content: &'static str,
}

/// A TLS listener of Oxploy's own (P07.S22).
///
/// A container of [`Self::image`] run beside the engine's, on its network, which speaks TLS on
/// [`Self::port`] with the certificate files of [`EngineTls::dir`] mounted read-only at
/// [`Self::dir`], and hands every request to the engine's server over plaintext. It stands
/// where the engine's server takes no certificate for a port of its own: `sqld` for its HTTP
/// API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TlsListener {
    /// The image of the listener.
    pub image: &'static str,
    /// The port the listener speaks TLS on, in its own container.
    pub port: u16,
    /// Where the certificate files are mounted, read-only, in the listener's container. It holds
    /// the file of [`Self::config`] as `Caddyfile` beside them.
    pub dir: &'static str,
    /// The command the listener runs after its image's entrypoint; `$dir` is that directory.
    pub args: &'static [&'static str],
    /// What the listener is told, a Caddyfile: `$port` is its port, `$dir` the directory, and
    /// `$upstream` the address of the engine's server, host and port.
    pub config: &'static str,
}

/// The file the listener reads, in the directory of the certificate files.
pub const TLS_LISTENER_CONFIG_FILE: &str = "Caddyfile";

/// The end of the name of a listener's container, after the name of the database's own.
const TLS_LISTENER_SUFFIX: &str = "-tls";

/// What Caddy is told as the listener of a database (P07.S22). It is given the certificate and
/// the key and no CA, so no client is asked for a certificate, and it names no host, so automatic
/// HTTPS has nothing to do. The response is flushed as it comes, as the stream of hrana over HTTP
/// is one long response.
const TLS_LISTENER_CONFIG: &str = "\
{
	admin off
	persist_config off
}

https://:$port {
	tls $dir/server.crt $dir/server.key
	reverse_proxy http://$upstream {
		flush_interval -1
	}
}
";

/// The name of the container of the TLS listener of the database `app_name` (P07.S22).
pub fn tls_listener_name(app_name: &str) -> String {
    format!("{app_name}{TLS_LISTENER_SUFFIX}")
}

/// What an engine needs of its TLS besides the two certificate files on its command line
/// (P07.S21). An engine that needs none has [`TlsExtra::NONE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TlsExtra {
    /// What a replica node needs on its command line in place of [`EngineTls::args`], to speak
    /// TLS to its primary: `sqld`, which presents then the certificate it was issued. Empty
    /// where no node of the engine is a replica.
    pub replica_args: &'static [&'static str],
    /// The names the server reads its certificate and its key by in the directory, where they
    /// are not the common two, as a second pair written beside them: RustFS reads
    /// `rustfs_cert.pem` and `rustfs_key.pem` from the directory it is given.
    pub pair_names: Option<(&'static str, &'static str)>,
    /// A file the server reads its TLS from, mounted where its image reads its configuration.
    pub config_file: Option<TlsConfigFile>,
    /// A listener of Oxploy's own that speaks TLS for a port the engine's server speaks
    /// plaintext, which is then [`EngineTls::port`] (P07.S22).
    pub listener: Option<TlsListener>,
}

impl TlsExtra {
    /// Nothing of it.
    pub const NONE: Self =
        Self { replica_args: &[], pair_names: None, config_file: None, listener: None };
}

/// How an engine's server is made to speak TLS (P07.S03, P07.S21): the certificate the internal
/// CA of its server issued, mounted read-only, and what the server needs to read it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineTls {
    /// The directory inside the container that holds the files, mounted read-only. They are
    /// `server.crt`, `server.key`, `ca.crt`, and `server.pem` where [`Self::one_pem`] is set.
    pub dir: &'static str,
    /// What the server needs on its command line to speak TLS and read the files; `$dir` is
    /// that directory.
    pub args: &'static [&'static str],
    /// The server reads its certificate and its key from one PEM file, the certificate first:
    /// MongoDB.
    pub one_pem: bool,
    /// The port a client that speaks TLS connects to: the port of its own where the engine has
    /// one, and else the engine's own. Where the engine has a listener ([`TlsExtra::listener`]),
    /// the port is inside the listener's container.
    pub port: Option<u16>,
    /// The id of the user the image runs its server as, which the key is made over to.
    pub files_uid: u32,
    /// What the engine needs besides the two files on its command line.
    pub extra: TlsExtra,
}

/// The file names of the certificate files, in the directory [`EngineTls::dir`] names and under
/// `tls/` of the database's directory on the server.
pub mod tls_files {
    /// The server's certificate, in PEM.
    pub const CERTIFICATE: &str = "server.crt";
    /// The server's key, in PEM.
    pub const KEY: &str = "server.key";
    /// The certificate and the key in one file, the certificate first.
    pub const PAIR: &str = "server.pem";
    /// The certificate of the CA, in PEM.
    pub const CA: &str = "ca.crt";
    /// The server's certificate under the name RustFS reads in the directory it is given, the
    /// same file as [`CERTIFICATE`].
    pub const RUSTFS_CERTIFICATE: &str = "rustfs_cert.pem";
    /// The server's key under the name RustFS reads in that directory, the same file as
    /// [`KEY`].
    pub const RUSTFS_KEY: &str = "rustfs_key.pem";
}

/// Where a connection string goes, and with what.
#[derive(Debug, Clone, Copy)]
pub struct ConnectionTarget<'a> {
    /// The host the client connects to.
    pub host: &'a str,
    /// The port there.
    pub port: u16,
    /// The user, where the engine has one.
    pub user: Option<&'a str>,
    /// The password.
    pub password: &'a str,
    /// The database, where the engine has one.
    pub database: Option<&'a str>,
    /// The mode to ask of the connection, where the server speaks TLS.
    pub tls: Option<SslMode>,
}

impl Engine {
    /// Every engine, in the order the product lists them.
    pub const ALL: [Self; 16] = [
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
        Self::Valkey,
        Self::Postgis,
        Self::Timescaledb,
        Self::Rustfs,
        Self::Cassandra,
        Self::Scylladb,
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
            Self::Valkey => "valkey",
            Self::Postgis => "postgis",
            Self::Timescaledb => "timescaledb",
            Self::Rustfs => "rustfs",
            Self::Cassandra => "cassandra",
            Self::Scylladb => "scylla",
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
            Self::Valkey => "Valkey",
            Self::Postgis => "PostGIS",
            Self::Timescaledb => "TimescaleDB",
            Self::Rustfs => "RustFS",
            Self::Cassandra => "Cassandra",
            Self::Scylladb => "ScyllaDB",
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
            Self::Clickhouse => "clickhouse/clickhouse-server:latest-alpine",
            Self::Sqlite => "peakimages/sqlite:3.54.1-v0.2.0",
            Self::Valkey => "valkey/valkey:8-alpine",
            Self::Postgis => "postgis/postgis:16-3.4",
            Self::Timescaledb => "timescale/timescaledb:latest-pg16",
            Self::Rustfs => "rustfs/rustfs:1.0.0",
            Self::Cassandra => "cassandra:5.0",
            // Pinned: ScyllaDB 6.x creates no `cassandra` superuser with the password
            // `cassandra`, which the deploy's password step relies on; 5.4 does (probed).
            Self::Scylladb => "scylladb/scylla:5.4.1",
        }
    }

    /// The port the engine listens on inside its container, which a published
    /// external port is forwarded to. SQLite is a file, so it has none.
    pub const fn internal_port(self) -> Option<u16> {
        match self {
            Self::Postgres | Self::Postgis | Self::Timescaledb => Some(5432),
            Self::Mysql | Self::Mariadb => Some(3306),
            Self::Mongo => Some(27017),
            Self::Redis | Self::Keydb | Self::Dragonfly | Self::Valkey => Some(6379),
            Self::Libsql => Some(8080),
            // The native protocol, which `clickhouse-client` speaks; HTTP is on 8123. RustFS
            // speaks S3 on the same port, and its console listens on 9001.
            Self::Clickhouse | Self::Rustfs => Some(9000),
            // The CQL native binary protocol of Cassandra and ScyllaDB.
            Self::Cassandra | Self::Scylladb => Some(9042),
            Self::Sqlite => None,
        }
    }

    /// The directory inside the container where the engine keeps its data,
    /// which the database's volume is bound to.
    pub const fn volume_path(self) -> &'static str {
        match self {
            Self::Postgres | Self::Postgis | Self::Timescaledb => "/var/lib/postgresql/data",
            Self::Mysql | Self::Mariadb => "/var/lib/mysql",
            Self::Mongo => "/data/db",
            Self::Redis | Self::Keydb | Self::Dragonfly | Self::Valkey | Self::Rustfs => "/data",
            Self::Libsql => "/var/lib/sqld",
            Self::Clickhouse => "/var/lib/clickhouse",
            Self::Cassandra => "/var/lib/cassandra/data",
            Self::Scylladb => "/var/lib/scylla/data",
            Self::Sqlite => "/var/lib/sqlite",
        }
    }

    /// Whether a database of this engine has a database of its own. MongoDB
    /// authenticates its user on `admin`, Redis keeps no databases, and
    /// LibSQL's database is its own row. An object store holds buckets, which
    /// nothing here makes.
    pub const fn has_database_name(self) -> bool {
        matches!(
            self,
            Self::Postgres
                | Self::Mysql
                | Self::Mariadb
                | Self::Clickhouse
                | Self::Sqlite
                | Self::Postgis
                | Self::Timescaledb
        )
    }

    /// Whether a database of this engine has an application user. For RustFS
    /// it is the access key.
    pub const fn has_database_user(self) -> bool {
        !matches!(
            self,
            Self::Redis
                | Self::Keydb
                | Self::Dragonfly
                | Self::Sqlite
                | Self::Cassandra
                | Self::Scylladb
        )
    }

    /// Whether the image makes a superuser beside the application user.
    pub const fn has_root_password(self) -> bool {
        matches!(self, Self::Mysql | Self::Mariadb)
    }

    /// Whether the image keeps `password` as it is when it makes the users at its first start
    /// (DBS-042).
    ///
    /// The entrypoint of `mysql` puts `MYSQL_PASSWORD` and `MYSQL_ROOT_PASSWORD` into its own
    /// statements and into the option file of its client with nothing escaped: a backslash starts
    /// an escape, a single quote ends the literal, `$` and a backtick are expanded by the shell
    /// that reads the entrypoint's unquoted heredocs, and a double quote ends the value of the
    /// option file. A password with any of those in it, or with anything but printable ASCII in
    /// it, is one the image does not keep. Only that entrypoint was read for this; every other
    /// engine is taken to keep what it is given.
    pub fn first_start_keeps(self, password: &str) -> bool {
        self != Self::Mysql
            || password
                .bytes()
                .all(|byte| (0x21..=0x7e).contains(&byte) && !b"\\'\"$`".contains(&byte))
    }

    /// What the container is given in place of a password the image would not keep at its first
    /// start (DBS-042): the bytes of the password as lowercase hex, which the image keeps as it
    /// is. It follows from the password alone, so every deploy of the database finds the same
    /// one, after a first start that got no further as well as on the first.
    pub fn first_start_stand_in(self, password: &str) -> String {
        use std::fmt::Write as _;

        password.bytes().fold(String::new(), |mut out, byte| {
            let _ = write!(out, "{byte:02x}");
            out
        })
    }

    /// Whether the engine stores extra arguments for its container.
    pub const fn has_args(self) -> bool {
        !matches!(self, Self::Libsql)
    }

    /// Whether the image takes its password on the command line: the official
    /// Redis image and the images like it ignore `REDIS_PASSWORD`.
    pub const fn requires_pass_on_command_line(self) -> bool {
        matches!(self, Self::Redis | Self::Keydb | Self::Dragonfly | Self::Valkey)
    }

    /// The kind a clone, a move between servers, a mount or a dependency edge names a database of
    /// this engine by (P07.S08, P07.S11), or `None` where nothing of those can name it.
    pub const fn transfer_kind(self) -> Option<TransferResourceKind> {
        match self {
            Self::Keydb => Some(TransferResourceKind::Keydb),
            Self::Dragonfly => Some(TransferResourceKind::Dragonfly),
            Self::Clickhouse => Some(TransferResourceKind::Clickhouse),
            Self::Sqlite => Some(TransferResourceKind::Sqlite),
            Self::Valkey => Some(TransferResourceKind::Valkey),
            Self::Postgis => Some(TransferResourceKind::Postgis),
            Self::Timescaledb => Some(TransferResourceKind::Timescaledb),
            Self::Rustfs => Some(TransferResourceKind::Rustfs),
            _ => None,
        }
    }

    /// The engine whose rows are in `engine_database` that a kind names, or `None` for every other
    /// kind.
    pub const fn of_transfer_kind(kind: TransferResourceKind) -> Option<Self> {
        match kind {
            TransferResourceKind::Keydb => Some(Self::Keydb),
            TransferResourceKind::Dragonfly => Some(Self::Dragonfly),
            TransferResourceKind::Clickhouse => Some(Self::Clickhouse),
            TransferResourceKind::Sqlite => Some(Self::Sqlite),
            TransferResourceKind::Valkey => Some(Self::Valkey),
            TransferResourceKind::Postgis => Some(Self::Postgis),
            TransferResourceKind::Timescaledb => Some(Self::Timescaledb),
            TransferResourceKind::Rustfs => Some(Self::Rustfs),
            _ => None,
        }
    }

    /// Whether the engine is PostgreSQL, which its three images carry: the one of PostgreSQL itself,
    /// PostGIS and TimescaleDB.
    pub const fn is_postgres(self) -> bool {
        matches!(self, Self::Postgres | Self::Postgis | Self::Timescaledb)
    }

    /// The custom config a database of this engine takes, or `None` where the engine has no
    /// configuration file to mount.
    pub const fn config(self) -> Option<EngineConfig> {
        Some(match self {
            // PostGIS and TimescaleDB are the image of PostgreSQL with an extension added, so they
            // read the same file in the same way.
            Self::Postgres | Self::Postgis | Self::Timescaledb => EngineConfig {
                path: "/etc/postgresql/postgresql.conf",
                // The file stands in for the one in the data directory, so the server has to be
                // told where it is.
                args: &["-c", "config_file=$config"],
                // `postgres` reads its configuration with a data directory alone, so there is
                // no check to run in a container without one.
                check: None,
                check_user: "postgres",
            },
            // Both images read every `.cnf` in this directory, but the file is also named to
            // the server directly: an image build that does not include that directory
            // (the Debian build includes `mysql.conf.d` instead) would never read it there,
            // and neither its check nor its start would refuse a bad file.
            Self::Mysql => EngineConfig {
                path: "/etc/mysql/conf.d/oxploy.cnf",
                args: &["--defaults-extra-file=$config"],
                check: Some(&["mysqld", "--validate-config", "--defaults-extra-file=$config"]),
                check_user: "mysql",
            },
            Self::Mariadb => EngineConfig {
                path: "/etc/mysql/conf.d/oxploy.cnf",
                args: &["--defaults-extra-file=$config"],
                // MariaDB 11 has no `--validate-config`; it is new in 13.1.
                check: None,
                check_user: "mysql",
            },
            Self::Mongo => EngineConfig {
                path: "/etc/mongo/mongod.conf",
                args: &["--config", "$config"],
                check: Some(&["mongod", "--config", "$config", "--outputConfig"]),
                check_user: "mongodb",
            },
            // The server takes its file as its first argument; what follows on the command line
            // overrides the file.
            Self::Redis => EngineConfig {
                path: "/usr/local/etc/redis/redis.conf",
                args: &["$config"],
                // The server has no check command: it says what is wrong in its log and stops.
                check: None,
                check_user: "redis",
            },
            Self::Keydb => EngineConfig {
                path: "/etc/keydb/keydb.conf",
                args: &["$config"],
                check: None,
                check_user: "redis",
            },
            // The server merges every file in this directory into its own configuration.
            Self::Clickhouse => EngineConfig {
                path: "/etc/clickhouse-server/config.d/oxploy.xml",
                args: &[],
                check: None,
                check_user: "clickhouse",
            },
            Self::Valkey => EngineConfig {
                path: "/usr/local/etc/valkey/valkey.conf",
                args: &["$config"],
                check: None,
                check_user: "valkey",
            },
            // Dragonfly, `sqld`, SQLite and RustFS read their settings from the environment and
            // the command line alone.
            // The deploy mounts a generated copy of the image's own file with password
            // authentication on (DBS-028); a stored config replaces it wholesale.
            Self::Cassandra => EngineConfig {
                path: "/etc/cassandra/cassandra.yaml",
                args: &[],
                check: None,
                check_user: "cassandra",
            },
            Self::Dragonfly | Self::Libsql | Self::Sqlite | Self::Rustfs | Self::Scylladb => {
                return None;
            }
        })
    }

    /// The directory an image of this engine runs init scripts from, or `None` where it runs
    /// none. An image runs them on the first start alone, while its data directory is empty.
    pub const fn init_directory(self) -> Option<InitDirectory> {
        Some(match self {
            // PostGIS and TimescaleDB run their scripts from the directory of PostgreSQL, and the
            // image of PostGIS makes its extensions from there first.
            Self::Postgres | Self::Postgis | Self::Timescaledb => InitDirectory {
                path: "/docker-entrypoint-initdb.d",
                extensions: &["sh", "sql", "sql.gz", "sql.zst"],
            },
            Self::Mysql | Self::Mariadb | Self::Clickhouse => InitDirectory {
                path: "/docker-entrypoint-initdb.d",
                extensions: &["sh", "sql", "sql.gz"],
            },
            Self::Mongo => {
                InitDirectory { path: "/docker-entrypoint-initdb.d", extensions: &["sh", "js"] }
            }
            Self::Redis
            | Self::Keydb
            | Self::Dragonfly
            | Self::Valkey
            | Self::Libsql
            | Self::Sqlite
            | Self::Rustfs
            | Self::Cassandra
            | Self::Scylladb => return None,
        })
    }

    /// How a database of this engine is made to speak TLS (P07.S03, P07.S21), or `None` where
    /// it is not: SQLite, which is a file.
    ///
    /// The servers of PostgreSQL, MySQL, MariaDB and MongoDB speak TLS on the port they always
    /// did, beside plaintext, and the ports ClickHouse always had, 9000 and 8123, stay as they
    /// were; the Redis family speaks it on port 6380, beside its own port, and the native
    /// protocol of ClickHouse on port 9440. Dragonfly and RustFS have no second port: with TLS
    /// on, the port each always had speaks TLS alone and closes a client without it (P07.S21).
    /// What was read for each of the four, and not run:
    ///
    /// - Dragonfly takes `--tls` with the two files. Its CA is left out: given one, it asks
    ///   every client for a certificate (`CreateSslCntx` in `facade/tls_helpers.cc` of v2.1),
    ///   and it refuses to start with TLS and neither a password nor a CA
    ///   (`ValidateServerTlsFlags`). On the port it always had it then reads five bytes of every
    ///   connection and answers a client without TLS `-ERR Bad TLS header` and closes
    ///   (`ConnectionFlow` in `facade/dragonfly_connection.cc`), so its probe speaks TLS.
    /// - ClickHouse reads `openSSL.server` from a file in `config.d`, and speaks TLS on
    ///   `tcp_port_secure` and `https_port` alone, which the file names as 9440 and 8443; its
    ///   ports 9000 and 8123 stay as they were.
    /// - `sqld` has TLS for its inter-node gRPC alone (`--grpc-tls`), with the CA to ask every
    ///   client for a certificate (`AllowAnyAuthenticatedClient` in `rpc/mod.rs`): its HTTP API
    ///   on 8080 is bound with no TLS at all (`make_user_api_config` in `main.rs`). A listener
    ///   of Oxploy's own ([`TlsExtra::listener`]) speaks TLS on 8443 for it, from the
    ///   certificate files, and hands each request to port 8080 over plaintext (P07.S22); the
    ///   probe of the container asks that port as before.
    /// - RustFS takes `--tls-path`, a directory, and reads `rustfs_cert.pem` and `rustfs_key.pem`
    ///   from it; its port 9000 then speaks HTTPS alone (`server/http.rs`).
    ///
    /// The key is made over to the user the image runs its server as: 999 for nine engines, 101
    /// for ClickHouse, 666 for `sqld` and 10001 for RustFS. The listener reads the files as the
    /// user of its image, root.
    pub const fn tls(self) -> Option<EngineTls> {
        Some(match self {
            Self::Postgres | Self::Postgis | Self::Timescaledb => EngineTls {
                dir: "/etc/postgresql/certs",
                args: &[
                    "-c",
                    "ssl=on",
                    "-c",
                    "ssl_cert_file=$dir/server.crt",
                    "-c",
                    "ssl_key_file=$dir/server.key",
                ],
                one_pem: false,
                port: None,
                files_uid: 999,
                extra: TlsExtra::NONE,
            },
            Self::Mysql | Self::Mariadb => EngineTls {
                dir: "/etc/mysql/certs",
                args: &[
                    "--ssl-cert=$dir/server.crt",
                    "--ssl-key=$dir/server.key",
                    "--ssl-ca=$dir/ca.crt",
                ],
                one_pem: false,
                port: None,
                files_uid: 999,
                extra: TlsExtra::NONE,
            },
            Self::Mongo => EngineTls {
                dir: "/etc/mongo/certs",
                args: &[
                    "--tlsMode=preferTLS",
                    "--tlsAllowConnectionsWithoutCertificates",
                    "--tlsCAFile=$dir/ca.crt",
                    "--tlsCertificateKeyFile=$dir/server.pem",
                ],
                one_pem: true,
                port: None,
                files_uid: 999,
                extra: TlsExtra::NONE,
            },
            Self::Redis => EngineTls {
                dir: "/usr/local/etc/redis/certs",
                args: REDIS_TLS_ARGS,
                one_pem: false,
                port: Some(TLS_PORT),
                files_uid: 999,
                extra: TlsExtra::NONE,
            },
            Self::Keydb => EngineTls {
                dir: "/etc/keydb/certs",
                args: REDIS_TLS_ARGS,
                one_pem: false,
                port: Some(TLS_PORT),
                files_uid: 999,
                extra: TlsExtra::NONE,
            },
            Self::Valkey => EngineTls {
                dir: "/usr/local/etc/valkey/certs",
                args: REDIS_TLS_ARGS,
                one_pem: false,
                port: Some(TLS_PORT),
                files_uid: 999,
                extra: TlsExtra::NONE,
            },
            // One port for TLS and plaintext alike, and no CA: the image runs `dragonfly` as
            // `dfly`, 999.
            Self::Dragonfly => EngineTls {
                dir: "/etc/dragonfly/certs",
                args: &[
                    "--tls",
                    "--tls_cert_file",
                    "$dir/server.crt",
                    "--tls_key_file",
                    "$dir/server.key",
                ],
                one_pem: false,
                port: None,
                files_uid: 999,
                extra: TlsExtra::NONE,
            },
            // The server reads its TLS from the file and nothing from the command line. The image
            // runs it as `clickhouse`, 101.
            Self::Clickhouse => EngineTls {
                dir: "/etc/clickhouse-server/certs",
                args: &[],
                one_pem: false,
                port: Some(CLICKHOUSE_SECURE_PORT),
                files_uid: 101,
                extra: TlsExtra {
                    replica_args: &[],
                    pair_names: None,
                    config_file: Some(TlsConfigFile {
                        path: "/etc/clickhouse-server/config.d/oxploy-tls.xml",
                        content: CLICKHOUSE_TLS_XML,
                    }),
                    listener: None,
                },
            },
            // `sqld` takes TLS for its inter-node gRPC alone; the HTTP API on 8080 gets it from
            // a listener of Oxploy's own on 8443 (P07.S22), the image being the one of the
            // proxy of a server (D-08). The image runs `sqld` as `sqld`, 666.
            Self::Libsql => EngineTls {
                dir: "/etc/sqld/certs",
                args: &[
                    "--grpc-tls",
                    "--grpc-cert-file",
                    "$dir/server.crt",
                    "--grpc-key-file",
                    "$dir/server.key",
                    "--grpc-ca-cert-file",
                    "$dir/ca.crt",
                ],
                one_pem: false,
                port: Some(8443),
                files_uid: 666,
                extra: TlsExtra {
                    replica_args: &[
                        "--primary-grpc-tls",
                        "--primary-grpc-cert-file",
                        "$dir/server.crt",
                        "--primary-grpc-key-file",
                        "$dir/server.key",
                        "--primary-grpc-ca-cert-file",
                        "$dir/ca.crt",
                    ],
                    pair_names: None,
                    config_file: None,
                    listener: Some(TlsListener {
                        image: "caddy:2-alpine",
                        port: 8443,
                        dir: "/etc/oxploy-tls",
                        // The image declares no entrypoint: its command is the whole argv, so
                        // ours must name the program itself.
                        args: &[
                            "caddy",
                            "run",
                            "--config",
                            // [`TLS_LISTENER_CONFIG_FILE`], which a `const fn` cannot spell by name.
                            "$dir/Caddyfile",
                            "--adapter",
                            "caddyfile",
                        ],
                        config: TLS_LISTENER_CONFIG,
                    }),
                },
            },
            // The image runs `rustfs` as `rustfs`, 10001.
            Self::Rustfs => EngineTls {
                dir: "/etc/rustfs/certs",
                args: &["--tls-path", "$dir"],
                one_pem: false,
                port: None,
                files_uid: 10001,
                extra: TlsExtra {
                    replica_args: &[],
                    pair_names: Some((tls_files::RUSTFS_CERTIFICATE, tls_files::RUSTFS_KEY)),
                    config_file: None,
                    listener: None,
                },
            },
            Self::Sqlite | Self::Cassandra | Self::Scylladb => return None,
        })
    }

    /// The user the engine's image runs its server as, by the name the image gives it.
    ///
    /// The uid behind the name is the image's business, not the engine's: the Alpine build
    /// of PostgreSQL runs its server as uid 70 where the Debian build runs it as 999, so a
    /// TLS key made over to a fixed uid is refused by one of them ("must be owned by the
    /// database user"). The deploy asks the image (`id -u`) and falls back to
    /// [`EngineTls::files_uid`] where the image cannot say.
    pub const fn server_user(self) -> Option<&'static str> {
        Some(match self {
            Self::Postgres | Self::Postgis | Self::Timescaledb => "postgres",
            Self::Mysql | Self::Mariadb => "mysql",
            Self::Mongo => "mongodb",
            Self::Redis => "redis",
            Self::Keydb => "keydb",
            Self::Valkey => "valkey",
            Self::Dragonfly => "dfly",
            Self::Clickhouse => "clickhouse",
            Self::Libsql => "sqld",
            Self::Rustfs => "rustfs",
            Self::Sqlite | Self::Cassandra | Self::Scylladb => return None,
        })
    }

    /// The listener of Oxploy's own that speaks TLS for a port of this engine (P07.S22), or
    /// `None` where its server speaks TLS itself.
    pub const fn tls_listener(self) -> Option<TlsListener> {
        match self.tls() {
            Some(EngineTls { extra: TlsExtra { listener: Some(listener), .. }, .. }) => {
                Some(listener)
            }
            _ => None,
        }
    }

    /// The port a client that speaks TLS connects to inside the container: the port of its own
    /// where the engine has one, and else the engine's own.
    pub fn tls_port(self) -> u16 {
        self.tls().and_then(|tls| tls.port).or_else(|| self.internal_port()).unwrap_or_default()
    }

    /// The connection string of a database of this engine to `target`, as its clients write
    /// it, or `None` where the engine has no address of that kind: SQLite is a file and RustFS
    /// is spoken to as S3 (P07.S03).
    ///
    /// Where the server speaks TLS the string says which mode to ask for, and for the two modes
    /// that check the certificate where the CA is kept ([`CA_FILE`]).
    pub fn connection_url(self, target: &ConnectionTarget<'_>) -> Option<String> {
        let redis_family =
            matches!(self, Self::Redis | Self::Keydb | Self::Dragonfly | Self::Valkey);
        let (scheme, database) = match self {
            Self::Postgres | Self::Postgis | Self::Timescaledb => ("postgresql", target.database),
            Self::Mysql | Self::Mariadb => ("mysql", target.database),
            Self::Mongo => ("mongodb", None),
            Self::Clickhouse => ("clickhouse", target.database),
            // The HTTP API of `sqld` is spoken to over TLS through the listener of the database
            // (P07.S22).
            Self::Libsql => (if target.tls.is_some() { "https" } else { "http" }, None),
            Self::Redis | Self::Keydb | Self::Dragonfly | Self::Valkey => {
                (if target.tls.is_some() { "rediss" } else { "redis" }, Some(""))
            }
            Self::Sqlite | Self::Rustfs | Self::Cassandra | Self::Scylladb => return None,
        };
        // The Redis family has no user: the password stands alone after the colon.
        let user = match target.user {
            Some(user) => format!("{}:", urlencode(user)),
            None if redis_family => ":".to_owned(),
            None => String::new(),
        };
        let database = database.map_or_default(|database| format!("/{}", urlencode(database)));
        let mut query = Vec::new();
        if let Some(tls) = target.tls {
            self.push_tls_query(tls, &mut query);
        }
        let query = if query.is_empty() { String::new() } else { format!("?{}", query.join("&")) };
        // An address of IPv6 is written in brackets, which a URL needs to tell its colons from
        // the port's.
        let host = if target.host.contains(':') && !target.host.starts_with('[') {
            format!("[{}]", target.host)
        } else {
            target.host.to_owned()
        };
        Some(format!(
            "{scheme}://{user}{}@{host}:{}{database}{query}",
            urlencode(target.password),
            target.port
        ))
    }

    /// What the connection string says of a connection that speaks TLS: the mode to ask for,
    /// and, for the two modes that check the certificate, where the CA is kept ([`CA_FILE`]).
    ///
    /// The address of a LibSQL database is its HTTP API, which the listener of the database
    /// speaks TLS for (P07.S22): its clients read no mode from the string, which says one as
    /// the SQL engines do, for a client that does.
    fn push_tls_query(self, tls: SslMode, query: &mut Vec<String>) {
        match self {
            Self::Postgres
            | Self::Postgis
            | Self::Timescaledb
            | Self::Mysql
            | Self::Mariadb
            | Self::Libsql => {
                query.push(format!("sslmode={}", tls.as_str()));
            }
            Self::Mongo => {
                query.push("tls=true".to_owned());
                // The driver of MongoDB checks the certificate and the host by default, so each
                // mode under `verify-full` says what it leaves out.
                match tls {
                    SslMode::Require => query.push("tlsAllowInvalidCertificates=true".to_owned()),
                    SslMode::VerifyCa => query.push("tlsAllowInvalidHostnames=true".to_owned()),
                    SslMode::VerifyFull => {}
                }
            }
            _ => {}
        }
        if tls.checks_certificate() {
            let name = match self {
                Self::Mongo => "tlsCAFile",
                Self::Redis | Self::Keydb | Self::Dragonfly | Self::Valkey => "cacert",
                _ => "sslrootcert",
            };
            query.push(format!("{name}={CA_FILE}"));
        }
    }

    /// The config of a database of this engine as it is written to the file that is mounted,
    /// with what the server needs to keep answering on the network.
    ///
    /// The file stands in for the one PostgreSQL would read from its data directory, which says
    /// to listen on every interface. Without that line a server would listen on loopback alone,
    /// which its health check passes and no application can reach.
    ///
    /// The file also stands in for the one TimescaleDB's image would read, which preloads its
    /// extension. Without that line the server starts and refuses `CREATE EXTENSION timescaledb`.
    pub fn config_file(self, config: &str) -> String {
        let adds_listen = self.is_postgres()
            && !config.lines().any(|line| sets_setting(line, "listen_addresses"));
        let adds_preload = self == Self::Timescaledb
            && !config.lines().any(|line| sets_setting(line, "shared_preload_libraries"));
        if !adds_listen && !adds_preload {
            // A file that does not end in a newline can lose its last line where a server
            // stops reading there: the stored config is trimmed on its way in, so the
            // newline is put back here for every engine alike.
            let mut file = config.to_owned();
            if !file.ends_with('\n') {
                file.push('\n');
            }
            return file;
        }
        let mut file = config.trim_end().to_owned();
        if adds_listen {
            file.push_str("\nlisten_addresses = '*'");
        }
        if adds_preload {
            file.push_str("\nshared_preload_libraries = 'timescaledb'");
        }
        file.push('\n');
        file
    }

    /// The environment of the engine's container: what the image reads when
    /// it first starts to make the database and its users.
    pub fn env(self, secrets: &EngineSecrets<'_>) -> Vec<(String, String)> {
        let mut vars = Vec::new();
        let pair = |key: &str, value: &str| (key.to_owned(), value.to_owned());
        match self {
            // PostGIS and TimescaleDB are the image of PostgreSQL with an extension added, so
            // they make the same database and the same user from the same variables.
            Self::Postgres | Self::Postgis | Self::Timescaledb => {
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
            Self::Valkey => {
                vars.push(pair("VALKEY_PASSWORD", secrets.password));
            }
            // Neither image reads a password from its environment: the first superuser is
            // made with the password `cassandra` and the deploy changes it (DBS-028).
            Self::Cassandra | Self::Scylladb => {}
            Self::Rustfs => {
                // The image refuses to start without both, so the store answers no one who has
                // not the stored credentials.
                if let Some(user) = secrets.database_user {
                    vars.push(pair("RUSTFS_ACCESS_KEY", user));
                }
                vars.push(pair("RUSTFS_SECRET_KEY", secrets.password));
            }
        }
        vars
    }

    /// The names of every variable [`Self::env`] can give the container of a database of this
    /// engine, whatever its row holds (DBS-045).
    ///
    /// A deploy applies the database's extra environment after those, so no line of it may name
    /// one: it would put another password or user in place of the row's. They are read from
    /// [`Self::env`] itself, with every optional secret set, so the two cannot disagree.
    pub fn own_env_names(self) -> Vec<String> {
        self.env(&EngineSecrets {
            database_name: Some(""),
            database_user: Some(""),
            password: "",
            root_password: Some(""),
            sqld: Some(SqldSecrets { replica: false, primary_url: Some(""), admin_api: true }),
        })
        .into_iter()
        .map(|(name, _)| name)
        .collect()
    }

    /// The variables the entrypoint of the engine's image reads to make the database and its
    /// users on a first start, or to let a client in, which [`Self::env`] does not give (DBS-048).
    ///
    /// A deploy applies the database's extra environment after those, so a line naming one would
    /// set the password a client is asked for from elsewhere, let one in without it, or stop the
    /// entrypoint before the users are made. They are the settings of that making, the `_FILE`
    /// and `_HASH` forms the entrypoint reads beside the variables it is given, and the few it
    /// consults for its own client and its temporary server: `PGPASSWORD`, `PGPORT` and `PGUSER`
    /// for PostgreSQL and `TMPDIR` for MongoDB, while `VALKEY_EXTRA_FLAGS` and `KEYDB_PASSWORD`
    /// come after the command line that gives the server its password. All were read in the
    /// repositories of the images on 2026-12-05, and for KeyDB and SQLite in the layers of the
    /// images, not by a run. What the server itself reads on every start is not here: `PGDATA`,
    /// the `CLICKHOUSE_RUN_AS_ROOT` of ClickHouse, the `TS_TUNE_*` of TimescaleDB and the
    /// addresses `sqld` listens on.
    pub fn first_start_env_names(self) -> &'static [&'static str] {
        match self {
            // PostGIS and TimescaleDB are the image of PostgreSQL with an extension added, so
            // their entrypoint is its. The script of TimescaleDB that makes its extension in the
            // new database also reads `POSTGRESQL_PASSWORD`, the password its own `psql` logs in
            // with.
            Self::Postgres | Self::Postgis => &[
                "PGPASSWORD",
                "PGPORT",
                "PGUSER",
                "POSTGRES_DB_FILE",
                "POSTGRES_HOST_AUTH_METHOD",
                "POSTGRES_INITDB_ARGS",
                "POSTGRES_INITDB_ARGS_FILE",
                "POSTGRES_INITDB_WALDIR",
                "POSTGRES_PASSWORD_FILE",
                "POSTGRES_USER_FILE",
            ],
            Self::Timescaledb => &[
                "PGPASSWORD",
                "PGPORT",
                "PGUSER",
                "POSTGRES_DB_FILE",
                "POSTGRES_HOST_AUTH_METHOD",
                "POSTGRES_INITDB_ARGS",
                "POSTGRES_INITDB_ARGS_FILE",
                "POSTGRES_INITDB_WALDIR",
                "POSTGRES_PASSWORD_FILE",
                "POSTGRES_USER_FILE",
                "POSTGRESQL_PASSWORD",
            ],
            Self::Mysql => &[
                "MYSQL_ALLOW_EMPTY_PASSWORD",
                "MYSQL_DATABASE_FILE",
                "MYSQL_INITDB_SKIP_TZINFO",
                "MYSQL_ONETIME_PASSWORD",
                "MYSQL_PASSWORD_FILE",
                "MYSQL_RANDOM_ROOT_PASSWORD",
                "MYSQL_ROOT_HOST",
                "MYSQL_ROOT_HOST_FILE",
                "MYSQL_ROOT_PASSWORD_FILE",
                "MYSQL_USER_FILE",
            ],
            // The entrypoint of MariaDB fills an unset `MARIADB_*` variable from the `MYSQL_*`
            // one of the same name, so the row's database, user or passwords would come from
            // there when it holds none.
            Self::Mariadb => &[
                "MARIADB_ALLOW_EMPTY_ROOT_PASSWORD",
                "MARIADB_DATABASE_FILE",
                "MARIADB_HEALTHCHECK_GRANTS",
                "MARIADB_INITDB_SKIP_TZINFO",
                "MARIADB_MASTER_HOST",
                "MARIADB_MASTER_HOST_FILE",
                "MARIADB_MASTER_PORT",
                "MARIADB_MASTER_PORT_FILE",
                "MARIADB_MYSQL_LOCALHOST_GRANTS",
                "MARIADB_MYSQL_LOCALHOST_USER",
                "MARIADB_PASSWORD_FILE",
                "MARIADB_PASSWORD_HASH",
                "MARIADB_PASSWORD_HASH_FILE",
                "MARIADB_RANDOM_ROOT_PASSWORD",
                "MARIADB_REPLICATION_PASSWORD",
                "MARIADB_REPLICATION_PASSWORD_FILE",
                "MARIADB_REPLICATION_PASSWORD_HASH",
                "MARIADB_REPLICATION_PASSWORD_HASH_FILE",
                "MARIADB_REPLICATION_USER",
                "MARIADB_REPLICATION_USER_FILE",
                "MARIADB_ROOT_HOST",
                "MARIADB_ROOT_HOST_FILE",
                "MARIADB_ROOT_PASSWORD_FILE",
                "MARIADB_ROOT_PASSWORD_HASH",
                "MARIADB_ROOT_PASSWORD_HASH_FILE",
                "MARIADB_USER_FILE",
                "MARIADB_USER_HOST",
                "MARIADB_USER_HOST_FILE",
                "MYSQL_ALLOW_EMPTY_PASSWORD",
                "MYSQL_DATABASE",
                "MYSQL_DATABASE_FILE",
                "MYSQL_INITDB_SKIP_TZINFO",
                "MYSQL_PASSWORD",
                "MYSQL_PASSWORD_FILE",
                "MYSQL_RANDOM_ROOT_PASSWORD",
                "MYSQL_ROOT_HOST",
                "MYSQL_ROOT_HOST_FILE",
                "MYSQL_ROOT_PASSWORD",
                "MYSQL_ROOT_PASSWORD_FILE",
                "MYSQL_USER",
                "MYSQL_USER_FILE",
            ],
            Self::Mongo => &[
                "MONGO_INITDB_DATABASE",
                "MONGO_INITDB_ROOT_PASSWORD_FILE",
                "MONGO_INITDB_ROOT_USERNAME_FILE",
                "TMPDIR",
            ],
            // KeyDB reads its password from the command line, to which its entrypoint adds
            // `KEYDB_PASSWORD` last, and Valkey adds the whole of `VALKEY_EXTRA_FLAGS` last.
            Self::Keydb => &["KEYDB_PASSWORD"],
            Self::Clickhouse => &[
                "CLICKHOUSE_ALWAYS_RUN_INITDB_SCRIPTS",
                "CLICKHOUSE_CONFIG",
                "CLICKHOUSE_DEFAULT_ACCESS_MANAGEMENT",
                "CLICKHOUSE_INIT_TIMEOUT",
                "CLICKHOUSE_PASSWORD_FILE",
                "CLICKHOUSE_SKIP_USER_SETUP",
            ],
            Self::Sqlite => &["SQLITE_AUTO_VACUUM", "SQLITE_JOURNAL_MODE", "SQLITE_PAGE_SIZE"],
            Self::Valkey => &["VALKEY_EXTRA_FLAGS"],
            // The entrypoint of Redis reads no variable, and those of Dragonfly and RustFS and
            // the two of libSQL give the server its arguments alone: none makes a database or
            // a user.
            Self::Redis
            | Self::Libsql
            | Self::Dragonfly
            | Self::Rustfs
            | Self::Cassandra
            | Self::Scylladb => &[],
        }
    }

    /// The command the container runs when the database stored none: the
    /// server with its password, for the engines that take it there, followed
    /// by the stored extra arguments.
    pub fn server_command(self, password: &str, extra_args: Vec<String>) -> Vec<String> {
        self.server_command_with_file(password, None, extra_args)
    }

    /// [`Self::server_command`] with a configuration file, which these servers take as their
    /// first argument. What follows it on the command line overrides the file.
    pub fn server_command_with_file(
        self,
        password: &str,
        config_path: Option<&str>,
        extra_args: Vec<String>,
    ) -> Vec<String> {
        let mut cmd = vec![
            match self {
                Self::Redis => "redis-server",
                Self::Keydb => "keydb-server",
                Self::Dragonfly => "dragonfly",
                Self::Valkey => "valkey-server",
                _ => return extra_args,
            }
            .to_owned(),
        ];
        if let Some(path) = config_path {
            cmd.push(path.to_owned());
        }
        if !password.is_empty() {
            cmd.push("--requirepass".to_owned());
            cmd.push(password.to_owned());
        }
        if self == Self::Keydb {
            // KeyDB keeps its data better with append-only files, as Coolify starts it.
            // One IO thread: a managed single node needs no pool, and its thread creation
            // is where a nested-Docker start was seen to stall (P07.S02 verification).
            cmd.push("--io-threads".to_owned());
            cmd.push("1".to_owned());
            cmd.push("--appendonly".to_owned());
            cmd.push("yes".to_owned());
        }
        cmd.extend(extra_args);
        cmd
    }

    /// Whether the health check of a container of this engine logs in with the application user's
    /// password, which a password change therefore has to keep current for it (P07.S08).
    pub const fn probe_reads_password(self) -> bool {
        matches!(
            self,
            Self::Postgres
                | Self::Mysql
                | Self::Mariadb
                | Self::Mongo
                | Self::Redis
                | Self::Keydb
                | Self::Dragonfly
                | Self::Valkey
                | Self::Postgis
                | Self::Timescaledb
                | Self::Clickhouse
                | Self::Cassandra
                | Self::Scylladb
        )
    }

    /// The health check of a container of this engine.
    ///
    /// The official images of PostgreSQL, MySQL and MariaDB first start a
    /// temporary server for their setup that listens on the Unix socket alone,
    /// and MongoDB a temporary `mongod` on loopback without authentication. So
    /// every probe goes over TCP, as a client with the engine's own
    /// credentials, which it reads from the container's environment.
    ///
    /// Where a probe logs in, the password is [`PROBE_PASSWORD_FILE`] when a
    /// password change wrote it there, and the environment's until then (P07.S08).
    ///
    /// `tls` says whether the server speaks TLS (P07.S21). The probe of an engine whose port
    /// then speaks TLS alone speaks it too, on loopback, and checks no name against the
    /// certificate: Dragonfly and RustFS. The probe of every other engine is the same with TLS
    /// on, as its port goes on answering a client without TLS: the server of ClickHouse keeps
    /// its ports 9000 and 8123, and the HTTP API of `sqld` port 8080, for which a listener of
    /// the database alone speaks TLS (P07.S22).
    pub fn health_check(self, tls: bool) -> HealthCheck {
        let shell = |line: String| vec!["CMD-SHELL".to_owned(), line];
        // `variable` in a double quote, with the password of the file ahead of the environment's.
        let quoted = |variable: &str| {
            format!("\"$(cat {PROBE_PASSWORD_FILE} 2>/dev/null || echo \"${variable}\")\"")
        };
        // The image's `redis-cli` speaks TLS and verifies the server against the CA mounted
        // beside its certificate: `--insecure` is not a flag this binary knows.
        let dragonfly_tls = if tls { "--tls --cacert /etc/dragonfly/certs/ca.crt " } else { "" };
        // The image ships `curl`; the certificate names the container and its server, not loopback.
        let rustfs_scheme = if tls { "https" } else { "http" };
        let rustfs_insecure = if tls { "k" } else { "" };
        HealthCheck {
            test: match self {
                Self::Postgres | Self::Postgis | Self::Timescaledb => shell(format!(
                    "PGPASSWORD={} psql -X -h 127.0.0.1 -U \"$POSTGRES_USER\" -d postgres -Atc 'select 1' >/dev/null 2>&1",
                    quoted("POSTGRES_PASSWORD")
                )),
                Self::Mysql => shell(format!(
                    "PW={}; mysql -h 127.0.0.1 -u \"$MYSQL_USER\" -p\"$PW\" \"$MYSQL_DATABASE\" -N -B -e 'select 1' >/dev/null 2>&1",
                    quoted("MYSQL_PASSWORD")
                )),
                Self::Mariadb => shell(format!(
                    "PW={}; mariadb -h 127.0.0.1 -u \"$MARIADB_USER\" -p\"$PW\" \"$MARIADB_DATABASE\" -N -B -e 'select 1' >/dev/null 2>&1",
                    quoted("MARIADB_PASSWORD")
                )),
                // The `mongod` that stays listens on every interface; the temporary one on loopback alone.
                Self::Mongo => shell(format!(
                    "PW={}; mongosh --quiet --host \"$(hostname)\" -u \"$MONGO_INITDB_ROOT_USERNAME\" -p \"$PW\" --authenticationDatabase admin --eval 'db.adminCommand({{ ping: 1 }}).ok || quit(1)' >/dev/null 2>&1",
                    quoted("MONGO_INITDB_ROOT_PASSWORD")
                )),
                Self::Redis => shell(format!(
                    "REDISCLI_AUTH={} redis-cli ping 2>/dev/null | grep -q PONG",
                    quoted("REDIS_PASSWORD")
                )),
                Self::Dragonfly => shell(format!(
                    "REDISCLI_AUTH={} redis-cli {dragonfly_tls}ping 2>/dev/null | grep -q PONG",
                    quoted("REDIS_PASSWORD")
                )),
                Self::Keydb => shell(format!(
                    "REDISCLI_AUTH={} keydb-cli ping 2>/dev/null | grep -q PONG",
                    quoted("REDIS_PASSWORD")
                )),
                Self::Valkey => shell(format!(
                    "REDISCLI_AUTH={} valkey-cli ping 2>/dev/null | grep -q PONG",
                    quoted("VALKEY_PASSWORD")
                )),
                // The image ships `curl`, and its health route answers without credentials: it
                // says the server is up, and the stored keys say who may use it.
                Self::Rustfs => shell(format!(
                    "curl -sf{rustfs_insecure} {rustfs_scheme}://127.0.0.1:9000/health >/dev/null 2>&1"
                )),
                // The image has no HTTP client: bash asks the one route that needs no credentials.
                Self::Libsql => shell(
                    r#"bash -c 'exec 3<>/dev/tcp/127.0.0.1/8080 && printf "GET /health HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n" >&3 && head -n 1 <&3 | grep -q " 200 "'"#
                        .to_owned(),
                ),
                // why: clickhouse/clickhouse-server:latest has no shell; its client reads the user and password from the environment and /etc/clickhouse-client.
                Self::Clickhouse => ["CMD", "/usr/bin/clickhouse", "client", "--query", "SELECT 1"]
                    .map(str::to_owned)
                    .to_vec(),
                // CQL over the network address: ScyllaDB listens on its container address
                // alone, and Cassandra's native port answers there too. The probe reads the
                // password the deploy wrote, and the image's first password until then.
                Self::Cassandra | Self::Scylladb => shell(format!(
                    "PW=$(cat {PROBE_PASSWORD_FILE} 2>/dev/null || echo cassandra); cqlsh -u cassandra -p \"$PW\" \"$(hostname -i | cut -d' ' -f1)\" -e 'DESCRIBE KEYSPACES' >/dev/null 2>&1",
                )),
                // The image ships this script, which runs `SELECT 1` against each database.
                Self::Sqlite => vec!["CMD".to_owned(), "healthcheck.sh".to_owned()],
            },
        }
    }

    /// The health check of a container of this engine started from `image`.
    pub fn health_check_for(self, image: &str, tls: bool) -> HealthCheck {
        // why: the client of ClickHouse 21.8 reads no user or password from the environment, that of 22.8 does.
        const LAST_GIVEN_ITS_PASSWORD: u32 = 22;
        let major = image
            .split('@')
            .next()
            .and_then(|name| name.rsplit('/').next())
            .and_then(|name| name.split_once(':'))
            .and_then(|(_, tag)| tag.split(['.', '-']).next())
            .and_then(|major| major.parse::<u32>().ok());
        if self == Self::Clickhouse && major.is_some_and(|major| major <= LAST_GIVEN_ITS_PASSWORD) {
            return HealthCheck {
                test: vec![
                    "CMD-SHELL".to_owned(),
                    format!(
                        "clickhouse-client --user \"$CLICKHOUSE_USER\" --password \"$(cat {PROBE_PASSWORD_FILE} 2>/dev/null || echo \"$CLICKHOUSE_PASSWORD\")\" --query 'SELECT 1' >/dev/null 2>&1"
                    ),
                ],
            };
        }
        self.health_check(tls)
    }

    /// How the engine dumps a database, or `None` where it has no dump tool.
    pub const fn dump(self) -> Option<Dump> {
        Some(match self {
            Self::Postgres | Self::Postgis | Self::Timescaledb => Dump::ToStdout {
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
            Self::Redis
            | Self::Keydb
            | Self::Dragonfly
            | Self::Valkey
            | Self::Rustfs
            | Self::Cassandra
            | Self::Scylladb => {
                return None;
            }
        })
    }
    /// The arguments every container of this engine is given before any the database stored:
    /// ScyllaDB's entrypoint takes its flags without the binary's name, and password
    /// authentication is a flag there, where Cassandra's is a line of its config file
    /// (DBS-028). A stored argument comes after these and wins where a flag repeats.
    pub const fn default_args(self) -> &'static [&'static str] {
        match self {
            Self::Scylladb => {
                &["--authenticator", "PasswordAuthenticator", "--smp", "1", "--memory", "512M"]
            }
            _ => &[],
        }
    }

    /// Whether a deploy has to give this engine its row's password once its image has made
    /// the first superuser: Cassandra and ScyllaDB read no password from their environment,
    /// and the superuser they make is `cassandra` with the password `cassandra` (DBS-028).
    pub const fn sets_first_superuser_password(self) -> bool {
        matches!(self, Self::Cassandra | Self::Scylladb)
    }
}

/// `text` as a string literal of CQL, quotes included: a single quote is doubled and a
/// backslash is read as it is, where MySQL would read an escape (DBS-028).
pub fn cql_literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// Whether a line of a configuration file sets `name`, as `name = ...`: a line that is empty or
/// a comment does not.
fn sets_setting(line: &str, name: &str) -> bool {
    let line = line.trim_start();
    if line.is_empty() || line.starts_with('#') {
        return false;
    }
    line.split('=').next().is_some_and(|key| key.trim() == name)
}

/// The pairs a database's extra environment gives its container: each line that holds a `=`
/// names the text before it, trimmed, and the text after it, trimmed (DBS-045).
///
/// A deploy applies them after [`Engine::env`], so the API refuses an extra environment from
/// these same pairs: a line it does not read here is not one the deploy applies.
pub fn extra_env_pairs(extra_env: &str) -> impl Iterator<Item = (String, String)> {
    extra_env.lines().filter_map(|line| {
        let (name, value) = line.split_once('=')?;
        Some((name.trim().to_owned(), value.trim().to_owned()))
    })
}

/// One init script of a database, as a request and its row hold it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InitScript {
    /// The name of the file in the engine's init directory: a plain name with an end the image
    /// runs, such as `01-schema.sql`.
    pub filename: String,
    /// What the file holds.
    pub content: String,
}

/// The most init scripts a database has.
pub const INIT_SCRIPT_MAX_COUNT: usize = 32;

/// The most bytes one init script holds, and the most the config file holds.
pub const FILE_MAX_BYTES: usize = 262_144;

/// The largest dump an import takes, as an upload or as an S3 object (P07.S05).
///
/// Ten gibibytes, the limit Coolify keeps. An upload is refused as it arrives past it, and a job
/// stops reading a dump that turns out larger.
pub const IMPORT_MAX_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// The init scripts a request or a row holds, or why the value is not a list of them.
pub fn parse_init_scripts(value: &serde_json::Value) -> Result<Vec<InitScript>, String> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    serde_json::from_value::<Vec<InitScript>>(value.clone())
        .map_err(|e| format!("init_scripts must be a list of {{ \"filename\", \"content\" }}: {e}"))
}

/// Whether `engine`'s image runs every one of these scripts: each name is plain, with an end the
/// image runs, and no limit is passed.
pub fn check_init_scripts(engine: Engine, scripts: &[InitScript]) -> Result<(), String> {
    let Some(init) = engine.init_directory() else {
        if scripts.is_empty() {
            return Ok(());
        }
        return Err(format!(
            "a {} database runs no init scripts: its image has no init directory",
            engine.label()
        ));
    };
    if scripts.len() > INIT_SCRIPT_MAX_COUNT {
        return Err(format!(
            "a database has at most {INIT_SCRIPT_MAX_COUNT} init scripts, not {}",
            scripts.len()
        ));
    }
    let plain = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    };
    for script in scripts {
        if script.content.len() > FILE_MAX_BYTES {
            return Err(format!(
                "the init script {} holds more than {FILE_MAX_BYTES} bytes",
                script.filename
            ));
        }
        // The name is a plain stem and an end, or two: `schema.sql.gz` is one script compressed.
        let (stem, end) = script.filename.rsplit_once('.').ok_or_else(|| {
            format!("the init script {:?} needs an end the image runs", script.filename)
        })?;
        let (stem, end) = match stem.rsplit_once('.') {
            Some((stem, first))
                if plain(stem) && init.extensions.contains(&format!("{first}.{end}").as_str()) =>
            {
                (stem, format!("{first}.{end}"))
            }
            _ => (stem, end.to_owned()),
        };
        if !plain(stem) || !init.extensions.contains(&end.as_str()) {
            return Err(format!(
                "the init script {:?} is not one this image runs: a plain name of letters, digits, \
                 '-' and '_' ending in {}",
                script.filename,
                init.extensions.join(", ")
            ));
        }
    }
    Ok(())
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

/// The port the servers of the Redis family speak TLS on, beside port 6379 (P07.S03).
pub const TLS_PORT: u16 = 6380;

/// What a server of the Redis family needs to speak TLS on [`TLS_PORT`]: its certificate, its
/// key and the CA, and no certificate asked of the client.
const REDIS_TLS_ARGS: &[&str] = &[
    "--tls-port",
    "6380",
    "--tls-cert-file",
    "$dir/server.crt",
    "--tls-key-file",
    "$dir/server.key",
    "--tls-ca-cert-file",
    "$dir/ca.crt",
    "--tls-auth-clients",
    "no",
];

/// The port the native protocol of ClickHouse speaks TLS on, beside port 9000 (P07.S21).
pub const CLICKHOUSE_SECURE_PORT: u16 = 9440;

/// The file ClickHouse reads its TLS from, in `config.d` (P07.S21). It names the two ports the
/// server then speaks TLS on, which the image leaves out, and the two files; no client is asked
/// for a certificate, as the image's own configuration has it too.
const CLICKHOUSE_TLS_XML: &str = "<clickhouse>\n\
     <tcp_port_secure>9440</tcp_port_secure>\n\
     <https_port>8443</https_port>\n\
     <openSSL>\n\
         <server>\n\
             <certificateFile>$dir/server.crt</certificateFile>\n\
             <privateKeyFile>$dir/server.key</privateKeyFile>\n\
             <verificationMode>none</verificationMode>\n\
         </server>\n\
     </openSSL>\n\
     </clickhouse>\n";

/// `text` as a URL keeps its bytes: everything but the unreserved characters of RFC 3986 is
/// written as `%XX`.
fn urlencode(text: &str) -> String {
    use std::fmt::Write as _;

    text.bytes().fold(String::with_capacity(text.len()), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
        out
    })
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
    fn cassandra_and_scylla_are_the_cql_engines() {
        for engine in [Engine::Cassandra, Engine::Scylladb] {
            assert!(!engine.has_database_name(), "{engine:?}");
            assert!(!engine.has_database_user(), "{engine:?}");
            assert!(!engine.has_root_password(), "{engine:?}");
            assert_eq!(engine.internal_port(), Some(9042), "{engine:?}");
            assert!(engine.dump().is_none(), "{engine:?}");
            assert!(engine.tls().is_none(), "{engine:?}");
            assert!(engine.sets_first_superuser_password(), "{engine:?}");
            assert!(engine.probe_reads_password(), "{engine:?}");
            assert!(engine.env(&EngineSecrets::default()).is_empty(), "{engine:?}");
            let probe = engine.health_check(false).test.join(" ");
            assert!(probe.contains("cqlsh -u cassandra"), "{engine:?}: {probe}");
        }
        assert_eq!(Engine::Cassandra.slug(), "cassandra");
        assert_eq!(Engine::Scylladb.slug(), "scylla");
        assert_eq!(Engine::Cassandra.volume_path(), "/var/lib/cassandra/data");
        assert_eq!(Engine::Scylladb.volume_path(), "/var/lib/scylla/data");
        // ScyllaDB's entrypoint takes its flags without the binary's name, and password
        // authentication is one of them (DBS-028).
        let scylla_args = Engine::Scylladb.default_args().join(" ");
        assert!(scylla_args.contains("--authenticator PasswordAuthenticator"), "{scylla_args}");
        assert_eq!(Engine::Cassandra.default_args().len(), 0);
        // A CQL literal doubles a quote and leaves a backslash as it is.
        assert_eq!(cql_literal("a'b"), "'a''b'");
        assert_eq!(cql_literal("a\\b"), "'a\\b'");
    }

    #[test]
    fn clickhouse_is_probed_without_a_shell_or_a_password_on_the_command_line() {
        for tls in [false, true] {
            assert_eq!(
                Engine::Clickhouse.health_check(tls).test,
                ["CMD", "/usr/bin/clickhouse", "client", "--query", "SELECT 1"]
            );
        }
    }

    #[test]
    fn an_old_clickhouse_is_given_its_password_by_the_probe() {
        let probe = |image: &str| Engine::Clickhouse.health_check_for(image, false).test;
        for old in ["clickhouse/clickhouse-server:21.8-alpine", "yandex/clickhouse-server:19"] {
            assert_eq!(probe(old)[0], "CMD-SHELL", "{old}");
            assert!(probe(old)[1].contains("--user \"$CLICKHOUSE_USER\""), "{old}");
        }
        for new in [
            "clickhouse/clickhouse-server:23.8",
            "clickhouse/clickhouse-server:latest-alpine",
            "registry:5000/clickhouse",
            "clickhouse/clickhouse-server@sha256:00",
        ] {
            assert_eq!(probe(new)[0], "CMD", "{new}");
        }
        assert_eq!(
            Engine::Postgres.health_check_for("postgres:16", false).test,
            Engine::Postgres.health_check(false).test
        );
    }

    #[test]
    fn a_clickhouse_container_of_an_earlier_version_is_told_its_new_password() {
        assert!(Engine::Clickhouse.probe_reads_password());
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
