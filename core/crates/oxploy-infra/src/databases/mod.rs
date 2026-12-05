//! Database adapter layer: the engines the product manages, and the shape their rows share.
//!
//! [`Engine`] says how each engine is run, and [`EngineStore`] where its rows are stored.
//! [`DatabaseType`] is the older description, kept for what still reads it.
//!
//! Maps to: dokploy/packages/common/src/database.ts

pub mod store;
pub mod types;

pub use store::{
    ClickhouseStore, DatabaseRecord, DragonflyStore, EngineActive, EngineStore, KeydbStore,
    LibsqlStore, MariadbStore, MongoStore, MysqlStore, NewDatabase, PostgisStore, PostgresStore,
    RedisStore, RustfsStore, SqliteStore, TimescaledbStore, TransferableStore, ValkeyStore,
    find_database, find_database_of_kind, find_engine_database, find_engine_database_of_kind,
    set_database_status,
};
pub use types::{
    ConnectionInfo, DatabaseConfig, Dump, Engine, EngineConfig, EngineSecrets, FILE_MAX_BYTES,
    HealthCheck, IMPORT_MAX_BYTES, InitDirectory, InitScript, PROBE_PASSWORD_FILE, SqldSecrets,
    check_init_scripts, engine_internal_port, engine_volume_path, extra_env_pairs,
    parse_init_scripts, probe_password_line, sql_account, sql_literal,
};
