//! Database adapter layer: the engines the product manages, and the shape their rows share.
//!
//! [`Engine`] says how each engine is run, and [`EngineStore`] where its rows are stored.
//! [`DatabaseType`] is the older description, kept for what still reads it.
//!
//! Maps to: dokploy/packages/common/src/database.ts

pub mod store;
pub mod types;

pub use store::{
    CassandraStore, ClickhouseStore, DatabaseRecord, DragonflyStore, EngineActive, EngineStore,
    KeydbStore, LibsqlStore, MariadbStore, MongoStore, MysqlStore, NewDatabase, PostgisStore,
    PostgresStore, RedisStore, RustfsStore, ScylladbStore, SqliteStore, TimescaledbStore,
    TransferableStore, ValkeyStore, all_databases, find_database, find_database_of_kind,
    find_engine_database, find_engine_database_of_kind, set_database_image, set_database_status,
};
pub use store::{DatabaseTls, find_databases_with_tls, set_database_tls, tls_certificate_names};
pub use types::{
    CA_FILE, ConnectionInfo, ConnectionTarget, DatabaseConfig, Dump, Engine, EngineConfig,
    EngineSecrets, EngineTls, FILE_MAX_BYTES, HealthCheck, IMPORT_MAX_BYTES, InitDirectory,
    InitScript, PROBE_PASSWORD_FILE, SqldSecrets, SslMode, TLS_LISTENER_CONFIG_FILE, TLS_PORT,
    TlsListener, check_init_scripts, cql_literal, engine_internal_port, engine_volume_path,
    extra_env_pairs, parse_init_scripts, probe_password_line, sql_account, sql_literal, tls_files,
    tls_listener_name,
};
