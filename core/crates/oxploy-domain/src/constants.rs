//! Maps to: dokploy/packages/server/src/constants/index.ts
//!
//! Global platform constants: paths, cron schedules, defaults.

/// Cron expression for the daily cleanup job (23:50 every day).
pub const CLEANUP_CRON: &str    =    "50 23 * * *";

// J-56 (run 6): the dead `DEFAULT_SERVER_PORT`/`DEFAULT_BIND_ADDR` consts
// were removed — the server's port/bind come from CLI args + config in
// oxploy-cli (`--port`, `--bind` with their own defaults), so these carried
// no real value and nothing referenced them.

/// Default data directory in production.
pub const DEFAULT_BASE_PATH: &str = "/etc/oxploy";

/// Default data directory in development.
pub const DEV_BASE_PATH: &str = ".oxploy";

/// Main Traefik config directory (relative to base).
pub const MAIN_TRAEFIK_PATH: &str = "traefik";

/// Dynamic Traefik config directory (relative to traefik).
pub const DYNAMIC_TRAEFIK_PATH: &str = "dynamic";

/// Application data directory (relative to base).
pub const APPLICATIONS_PATH: &str = "applications";

/// Compose data directory (relative to base).
pub const COMPOSE_PATH: &str = "compose";

/// SSH keys directory (relative to base).
pub const SSH_PATH: &str = "ssh";

/// Certificates directory (relative to base).
pub const CERTIFICATES_PATH: &str = "certificates";

/// Logs directory (relative to base).
pub const LOGS_PATH: &str = "logs";

/// Monitoring data directory (relative to base).
pub const MONITORING_PATH: &str = "monitoring";

/// Registry data directory (relative to base).
pub const REGISTRY_PATH: &str = "registry";

/// Cron schedules directory (relative to base).
pub const SCHEDULES_PATH: &str = "schedules";

/// Volume backups directory (relative to base).
pub const VOLUME_BACKUPS_PATH: &str = "volume-backups";

/// Volume backup lock directory (relative to base).
pub const VOLUME_BACKUP_LOCK_PATH: &str = "volume-backup-lock";

/// Patch repos directory (relative to base).
pub const PATCH_REPOS_PATH: &str = "patch-repos";

/// Monitoring rolling file max data points (24h at 5 min cadence).
pub const MONITORING_MAX_POINTS: usize = 288;

/// Monitoring sample interval in seconds.
pub const MONITORING_INTERVAL_SECS: u64 = 300;

/// Session token length in bytes before base64 encoding.
pub const SESSION_TOKEN_BYTES: usize = 32;

/// Session duration in seconds (3 days).
pub const SESSION_DURATION_SECS: u64 = 3 * 24 * 60 * 60;

/// Session rolling refresh window in seconds (24 hours).
pub const SESSION_REFRESH_WINDOW_SECS: u64 = 24 * 60 * 60;

/// Compose randomization suffix length (hex characters).
pub const COMPOSE_SUFFIX_LENGTH: usize = 8;

/// Docker Swarm default replicas.
pub const SWARM_DEFAULT_REPLICAS: u64 = 1;

/// Docker Swarm update parallelism.
pub const SWARM_UPDATE_PARALLELISM: u64 = 1;

/// Docker Swarm update delay in seconds.
pub const SWARM_UPDATE_DELAY_SECS: u64 = 0;

/// Docker Swarm update monitor period in seconds.
pub const SWARM_UPDATE_MONITOR_SECS: u64 = 5;

/// Docker Swarm max failure ratio (0.0 = any failure triggers pause).
pub const SWARM_MAX_FAILURE_RATIO: f64 = 0.0;

/// WebSocket keep-alive ping interval in seconds.
pub const WS_PING_INTERVAL_SECS: u64 = 45;

/// Default database port for Postgres.
pub const DEFAULT_POSTGRES_PORT: u16 = 5432;

/// Default database port for MySQL.
pub const DEFAULT_MYSQL_PORT: u16 = 3306;

/// Default database port for MongoDB.
pub const DEFAULT_MONGO_PORT: u16 = 27017;

/// Default database port for Redis.
pub const DEFAULT_REDIS_PORT: u16 = 6379;

/// Default database port for MariaDB.
pub const DEFAULT_MARIADB_PORT: u16 = 3306;

/// Argon2id memory cost in KiB (OWASP recommendation).
pub const ARGON2_MEMORY_KIB: u32 = 19_456;

/// Argon2id iterations (OWASP recommendation).
pub const ARGON2_ITERATIONS: u32 = 2;

/// Argon2id parallelism (OWASP recommendation).
pub const ARGON2_PARALLELISM: u32 = 1;

/// The proxy a server routes through until an admin picks another one
/// (D-08, P09.S01): the stored value of `server.proxy_type` and of the local
/// host's `web_server_settings.proxy_type`.
pub const DEFAULT_PROXY_TYPE: &str = "traefik";

/// The domain default URLs are generated under on a server that has no
/// wildcard domain of its own (DOM-013, P09.S05). Every name under it
/// resolves, so it needs no DNS record.
pub const DEFAULT_WILDCARD_DOMAIN: &str = "traefik.me";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_constants_are_sane() {
        assert_eq!(COMPOSE_SUFFIX_LENGTH, 8);
    }
}
