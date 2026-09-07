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
                format!("mongodb://{user}:{pass}@{host}:{port}", host = info.host, port = info.port,)
            }
            Self::Redis => {
                let pass = info.password.as_deref().unwrap_or("");
                if pass.is_empty() {
                    format!("redis://{host}:{port}", host = info.host, port = info.port)
                } else {
                    format!("redis://:{pass}@{host}:{port}", host = info.host, port = info.port,)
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
#[allow(clippy::unwrap_used)]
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
}
