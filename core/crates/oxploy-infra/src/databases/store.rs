//! The one shape every engine's database row has for the shared engine handlers and the deploy
//! job (P07.S02).
//!
//! PostgreSQL, MySQL, MariaDB, MongoDB, Redis and LibSQL each keep the table they started with,
//! because backups, transfers and mounts read them there. KeyDB, Dragonfly, ClickHouse and
//! SQLite (P07.S02) and Valkey, PostGIS, TimescaleDB and RustFS (P07.S06) share
//! `engine_database`, where a clone, a move between servers, a mount and a dependency edge read
//! them too (P07.S08, P07.S11). [`EngineStore`] hides which of the two an engine's rows are in,
//! so nothing else needs to know.

use sea_orm::{
    ActiveModelBehavior, ActiveModelTrait, DatabaseConnection, DbErr, EntityTrait, IntoActiveModel,
    Set,
};

use std::future::Future;

use oxploy_domain::transfer::TransferResourceKind;

use crate::db::entities::enums::{ApplicationStatus, SqldNode};
use crate::db::entities::{engine_database, libsql, mariadb, mongo, mysql, postgres, redis};
use crate::db::services::infra::{
    create_engine_database, create_libsql, create_mariadb, create_mongo, create_mysql,
    create_postgres, create_redis, delete_engine_database, delete_libsql, delete_mariadb,
    delete_mongo, delete_mysql, delete_postgres, delete_redis, find_all_libsql, find_all_mariadb,
    find_all_mongo, find_all_mysql, find_all_postgres, find_all_redis, find_engine_database_by_id,
    find_engine_databases, find_libsql_by_id, find_mariadb_by_id, find_mongo_by_id,
    find_mysql_by_id, find_postgres_by_id, find_redis_by_id, page_engine_databases, paginate,
};

use super::{Engine, SslMode};

/// What the shared engine handlers and the deploy job read and write of a database's row.
#[derive(Debug, Clone)]
pub struct DatabaseRecord {
    /// The row's primary key.
    pub id: String,
    /// The service's own name.
    pub name: String,
    /// The container's name, and its name on the shared network.
    pub app_name: String,
    /// The database of its own, for the engines that have one.
    pub database_name: Option<String>,
    /// The application user, for the engines that have one.
    pub database_user: Option<String>,
    /// The application user's password, encrypted.
    pub database_password: String,
    /// The superuser's password, encrypted, for the images that make one.
    pub database_root_password: Option<String>,
    /// A free-form description.
    pub description: Option<String>,
    /// The image the container runs.
    pub docker_image: String,
    /// The container's entrypoint, when the database stored one.
    pub command: Option<String>,
    /// The container's extra arguments, when the database stored some.
    pub args: Option<serde_json::Value>,
    /// Extra environment lines, `KEY=VALUE` each, as they were saved.
    pub env: Option<String>,
    /// The engine's own configuration file, which the deploy mounts into the container.
    pub config: Option<String>,
    /// The init scripts, `[{ "filename": ..., "content": ... }]`, which the engine's image runs
    /// on the first start alone.
    pub init_scripts: Option<serde_json::Value>,
    /// Whether the server speaks TLS, with a certificate the internal CA of its server issues
    /// (P07.S03).
    pub enable_ssl: bool,
    /// What a client is told to ask of the connection: `require`, `verify-ca` or `verify-full`.
    pub ssl_mode: String,
    /// The host port the engine's port is published on.
    pub external_port: Option<i32>,
    /// The container's hard memory limit, in Docker's format.
    pub memory_limit: Option<String>,
    /// The container's soft memory reservation, in Docker's format.
    pub memory_reservation: Option<String>,
    /// The container's hard CPU limit, such as `0.50`.
    pub cpu_limit: Option<String>,
    /// The container's soft CPU reservation, such as `0.25`.
    pub cpu_reservation: Option<String>,
    /// Where the database is in its life: idle, running, done or error.
    pub application_status: ApplicationStatus,
    /// When the row was made, as an RFC 3339 string.
    pub created_at: String,
    /// The environment the database belongs to.
    pub environment_id: String,
    /// The server the database deploys to; `None` is the local one.
    pub server_id: Option<String>,
    /// The managed network the container joins; `None` is the default one.
    pub network_id: Option<String>,
    /// The node and ports of `sqld`, which only LibSQL has.
    pub sqld_node: SqldNode,
    /// The gRPC address of the primary, which only a replica has.
    pub sqld_primary_url: Option<String>,
    /// The host port `sqld`'s gRPC listens on for clients.
    pub external_grpc_port: Option<i32>,
    /// The host port `sqld`'s admin API listens on, when it is started.
    pub external_admin_port: Option<i32>,
}

/// What a new database's row starts with; everything optional is set on it afterwards.
#[derive(Debug, Clone)]
pub struct NewDatabase {
    /// The service's own name.
    pub name: String,
    /// The container's name, and its name on the shared network.
    pub app_name: String,
    /// The database of its own, for the engines that have one.
    pub database_name: Option<String>,
    /// The application user, for the engines that have one.
    pub database_user: Option<String>,
    /// The application user's password, encrypted.
    pub password: String,
    /// The superuser's password, encrypted.
    pub root_password: Option<String>,
    /// The image the container runs.
    pub docker_image: String,
    /// The environment the database belongs to.
    pub environment_id: String,
}

/// What the shared handlers change on a row, whichever table it is in. A setter that names a
/// column its table has no room for does nothing; callers ask [`Engine`] first.
pub trait EngineActive: ActiveModelTrait + ActiveModelBehavior + Send + Sync + 'static {
    /// The row of `model` as it is now.
    fn record(model: &<Self::Entity as EntityTrait>::Model) -> DatabaseRecord;

    /// Write the row back and return it as it is then.
    fn write_back(
        self,
        db: &DatabaseConnection,
    ) -> impl std::future::Future<Output = Result<DatabaseRecord, DbErr>> + Send;

    /// Set `name`, the service's own name.
    fn set_name(&mut self, value: String);
    /// Set the database of its own, where the table has one.
    fn set_database_name(&mut self, _value: String) {}
    /// Set the application user, where the table has one.
    fn set_database_user(&mut self, _value: String) {}
    /// Set the application user's password, encrypted.
    fn set_password(&mut self, value: String);
    /// Set the description.
    fn set_description(&mut self, value: Option<String>);
    /// Set the image the container runs.
    fn set_docker_image(&mut self, value: String);
    /// Set the container's entrypoint.
    fn set_command(&mut self, value: Option<String>);
    /// Set the container's extra arguments, where the table keeps them.
    fn set_args(&mut self, _value: Option<serde_json::Value>) {}
    /// Set the extra environment lines.
    fn set_env(&mut self, value: Option<String>);
    /// Set the engine's own configuration file.
    fn set_config(&mut self, value: Option<String>);
    /// Set the init scripts.
    fn set_init_scripts(&mut self, value: Option<serde_json::Value>);
    /// Set whether the server speaks TLS.
    fn set_enable_ssl(&mut self, value: bool);
    /// Set what a client is told to ask of the connection.
    fn set_ssl_mode(&mut self, value: String);
    /// Set the host port the engine's port is published on.
    fn set_external_port(&mut self, value: Option<i32>);
    /// Set the hard memory limit.
    fn set_memory_limit(&mut self, value: Option<String>);
    /// Set the soft memory reservation.
    fn set_memory_reservation(&mut self, value: Option<String>);
    /// Set the hard CPU limit.
    fn set_cpu_limit(&mut self, value: Option<String>);
    /// Set the soft CPU reservation.
    fn set_cpu_reservation(&mut self, value: Option<String>);
    /// Set where the database is in its life.
    fn set_status(&mut self, value: ApplicationStatus);
    /// Set the environment the database belongs to.
    fn set_environment_id(&mut self, value: String);
    /// Set the server the database deploys to.
    fn set_server_id(&mut self, value: Option<String>);
    /// Set the managed network the container joins.
    fn set_network_id(&mut self, value: Option<String>);
    /// Set whether `sqld` is a primary or a replica.
    fn set_sqld_node(&mut self, _value: SqldNode) {}
    /// Set the gRPC address of the primary a replica follows.
    fn set_sqld_primary_url(&mut self, _value: Option<String>) {}
    /// Set the host port `sqld`'s gRPC is published on.
    fn set_external_grpc_port(&mut self, _value: Option<i32>) {}
    /// Set the host port `sqld`'s admin API is published on.
    fn set_external_admin_port(&mut self, _value: Option<i32>) {}
}

/// [`EngineActive::write_back`] for one table, where the types are known.
macro_rules! write_back {
    () => {
        fn write_back(
            self,
            db: &DatabaseConnection,
        ) -> impl std::future::Future<Output = Result<DatabaseRecord, DbErr>> + Send {
            async move {
                let updated = self.update(db).await?;
                Ok(Self::record(&updated))
            }
        }
    };
}

/// The setters every engine's table has, under the same names.
macro_rules! common_setters {
    () => {
        fn set_name(&mut self, value: String) {
            self.name = Set(value);
        }
        fn set_password(&mut self, value: String) {
            self.database_password = Set(value);
        }
        fn set_description(&mut self, value: Option<String>) {
            self.description = Set(value);
        }
        fn set_docker_image(&mut self, value: String) {
            self.docker_image = Set(value);
        }
        fn set_command(&mut self, value: Option<String>) {
            self.command = Set(value);
        }
        fn set_env(&mut self, value: Option<String>) {
            self.env = Set(value);
        }
        fn set_config(&mut self, value: Option<String>) {
            self.config = Set(value);
        }
        fn set_init_scripts(&mut self, value: Option<serde_json::Value>) {
            self.init_scripts = Set(value);
        }
        fn set_enable_ssl(&mut self, value: bool) {
            self.enable_ssl = Set(value);
        }
        fn set_ssl_mode(&mut self, value: String) {
            self.ssl_mode = Set(value);
        }
        fn set_external_port(&mut self, value: Option<i32>) {
            self.external_port = Set(value);
        }
        fn set_memory_limit(&mut self, value: Option<String>) {
            self.memory_limit = Set(value);
        }
        fn set_memory_reservation(&mut self, value: Option<String>) {
            self.memory_reservation = Set(value);
        }
        fn set_cpu_limit(&mut self, value: Option<String>) {
            self.cpu_limit = Set(value);
        }
        fn set_cpu_reservation(&mut self, value: Option<String>) {
            self.cpu_reservation = Set(value);
        }
        fn set_status(&mut self, value: ApplicationStatus) {
            self.application_status = Set(value);
        }
        fn set_environment_id(&mut self, value: String) {
            self.environment_id = Set(value);
        }
        fn set_server_id(&mut self, value: Option<String>) {
            self.server_id = Set(value);
        }
        fn set_network_id(&mut self, value: Option<String>) {
            self.network_id = Set(value);
        }
    };
}

/// The setters of the three engines with a database of their own and an application user.
macro_rules! database_and_args_setters {
    () => {
        fn set_database_name(&mut self, value: String) {
            self.database_name = Set(value);
        }
        fn set_database_user(&mut self, value: String) {
            self.database_user = Set(value);
        }
        fn set_args(&mut self, value: Option<serde_json::Value>) {
            self.args = Set(value);
        }
    };
}

/// [`DatabaseRecord`] from a model, given the columns the tables differ in.
macro_rules! record {
    ($model:expr, $id:expr, $database_name:expr, $database_user:expr, $root_password:expr, $args:expr, $sqld:expr) => {{
        let model = $model;
        let (sqld_node, sqld_primary_url, external_grpc_port, external_admin_port) = $sqld;
        DatabaseRecord {
            id: $id,
            name: model.name.clone(),
            app_name: model.app_name.clone(),
            database_name: $database_name,
            database_user: $database_user,
            database_password: model.database_password.clone(),
            database_root_password: $root_password,
            description: model.description.clone(),
            docker_image: model.docker_image.clone(),
            command: model.command.clone(),
            args: $args,
            env: model.env.clone(),
            config: model.config.clone(),
            init_scripts: model.init_scripts.clone(),
            enable_ssl: model.enable_ssl,
            ssl_mode: model.ssl_mode.clone(),
            external_port: model.external_port,
            memory_limit: model.memory_limit.clone(),
            memory_reservation: model.memory_reservation.clone(),
            cpu_limit: model.cpu_limit.clone(),
            cpu_reservation: model.cpu_reservation.clone(),
            application_status: model.application_status,
            created_at: model.created_at.clone(),
            environment_id: model.environment_id.clone(),
            server_id: model.server_id.clone(),
            network_id: model.network_id.clone(),
            sqld_node,
            sqld_primary_url,
            external_grpc_port,
            external_admin_port,
        }
    }};
}

/// No `sqld` columns: the row of an engine that is not LibSQL.
const NO_SQLD: (SqldNode, Option<String>, Option<i32>, Option<i32>) =
    (SqldNode::Primary, None, None, None);

/// The table an engine's databases are stored in, as the shared engine handlers and the deploy
/// job see it.
pub trait EngineStore: Copy + Send + Sync + 'static {
    /// The engine whose rows these are.
    const ENGINE: Engine;

    /// What the shared handlers change on a row.
    type Active: EngineActive;

    /// A row as its table returns it.
    type Model: IntoActiveModel<Self::Active> + Send + Sync + 'static;

    /// The row `id`, or `None` when no row of this engine has it.
    fn load(
        db: &DatabaseConnection,
        id: &str,
    ) -> impl Future<Output = Result<Option<Self::Model>, DbErr>> + Send;

    /// Every row of this engine.
    fn load_all(
        db: &DatabaseConnection,
    ) -> impl Future<Output = Result<Vec<Self::Model>, DbErr>> + Send;

    /// One page of the rows of this engine, and how many there are.
    fn load_page(
        db: &DatabaseConnection,
        page: u64,
        per_page: u64,
    ) -> impl Future<Output = Result<(Vec<Self::Model>, u64), DbErr>> + Send;

    /// Insert the row of a new database with every column of its table set.
    fn insert(
        db: &DatabaseConnection,
        new: NewDatabase,
    ) -> impl Future<Output = Result<Self::Model, DbErr>> + Send;

    /// Delete the row `id`.
    fn delete(db: &DatabaseConnection, id: &str) -> impl Future<Output = Result<(), DbErr>> + Send;

    /// [`DatabaseRecord`] of a row as its table returns it.
    fn to_record(model: &Self::Model) -> DatabaseRecord;

    /// The row `id`, or `None` when no row of this engine has it.
    fn find(
        db: &DatabaseConnection,
        id: &str,
    ) -> impl Future<Output = Result<Option<DatabaseRecord>, DbErr>> + Send {
        async move { Ok(Self::load(db, id).await?.as_ref().map(Self::to_record)) }
    }

    /// Load the row `id`, let `edit` change it, and write back what it changed. Every other
    /// column keeps its value, and `None` comes back when no row of this engine has the id.
    fn edit<F>(
        db: &DatabaseConnection,
        id: &str,
        edit: F,
    ) -> impl Future<Output = Result<Option<DatabaseRecord>, DbErr>> + Send
    where
        F: FnOnce(&mut Self::Active) + Send,
    {
        async move {
            let Some(model) = Self::load(db, id).await? else {
                return Ok(None);
            };
            let mut active: Self::Active = model.into_active_model();
            edit(&mut active);
            active.write_back(db).await.map(Some)
        }
    }
}

/// One store: its row type, the setters its table has, and how its rows are loaded, inserted
/// and deleted. The blocks are async expressions over the names they bind.
macro_rules! engine_store {
    (
        $store:ident, $engine:ident, $entity:ident,
        row: |$model:ident| $row:expr,
        extra_setters: { $($setters:tt)* },
        load: $by_id:ident,
        all: |$all_db:ident| $all:expr,
        insert: |$insert_db:ident, $new:ident| $insert:expr,
        delete: $delete:ident $(,)?
    ) => {
        /// The rows of one engine.
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
        pub struct $store;

        impl EngineActive for $entity::ActiveModel {
            fn record(model: &$entity::Model) -> DatabaseRecord {
                let $model = model;
                $row
            }
            write_back!();
            common_setters!();
            $($setters)*
        }

        impl EngineStore for $store {
            const ENGINE: Engine = Engine::$engine;
            type Active = $entity::ActiveModel;
            type Model = $entity::Model;

            fn load(
                db: &DatabaseConnection,
                id: &str,
            ) -> impl Future<Output = Result<Option<Self::Model>, DbErr>> + Send {
                $by_id(db, id)
            }

            fn load_all(
                db: &DatabaseConnection,
            ) -> impl Future<Output = Result<Vec<Self::Model>, DbErr>> + Send {
                let $all_db = db;
                $all
            }

            fn load_page(
                db: &DatabaseConnection,
                page: u64,
                per_page: u64,
            ) -> impl Future<Output = Result<(Vec<Self::Model>, u64), DbErr>> + Send {
                async move {
                    let result = paginate::<$entity::Entity>(db, page, per_page).await?;
                    Ok((result.data, result.total))
                }
            }

            fn insert(
                db: &DatabaseConnection,
                new: NewDatabase,
            ) -> impl Future<Output = Result<Self::Model, DbErr>> + Send {
                let ($insert_db, $new) = (db, new);
                $insert
            }

            fn delete(
                db: &DatabaseConnection,
                id: &str,
            ) -> impl Future<Output = Result<(), DbErr>> + Send {
                async move { $delete(db, id).await.map(|_| ()) }
            }

            fn to_record(model: &Self::Model) -> DatabaseRecord {
                <$entity::ActiveModel as EngineActive>::record(model)
            }
        }
    };
}

engine_store!(PostgresStore, Postgres, postgres,
    row: |m| record!(m, m.postgres_id.clone(), Some(m.database_name.clone()), Some(m.database_user.clone()), None, m.args.clone(), NO_SQLD),
    extra_setters: { database_and_args_setters!(); },
    load: find_postgres_by_id,
    all: |db| find_all_postgres(db),
    insert: |db, new| create_postgres(db, new.name, new.app_name, new.database_name.unwrap_or_default(), new.database_user.unwrap_or_default(), new.password, new.docker_image, new.environment_id),
    delete: delete_postgres,
);

engine_store!(MysqlStore, Mysql, mysql,
    row: |m| record!(m, m.mysql_id.clone(), Some(m.database_name.clone()), Some(m.database_user.clone()), Some(m.database_root_password.clone()), m.args.clone(), NO_SQLD),
    extra_setters: { database_and_args_setters!(); },
    load: find_mysql_by_id,
    all: |db| find_all_mysql(db),
    insert: |db, new| create_mysql(db, new.name, new.app_name, new.database_name.unwrap_or_default(), new.database_user.unwrap_or_default(), new.password, new.root_password.unwrap_or_default(), new.docker_image, new.environment_id),
    delete: delete_mysql,
);

engine_store!(MariadbStore, Mariadb, mariadb,
    row: |m| record!(m, m.mariadb_id.clone(), Some(m.database_name.clone()), Some(m.database_user.clone()), Some(m.database_root_password.clone()), m.args.clone(), NO_SQLD),
    extra_setters: { database_and_args_setters!(); },
    load: find_mariadb_by_id,
    all: |db| find_all_mariadb(db),
    insert: |db, new| create_mariadb(db, new.name, new.app_name, new.database_name.unwrap_or_default(), new.database_user.unwrap_or_default(), new.password, new.root_password.unwrap_or_default(), new.docker_image, new.environment_id),
    delete: delete_mariadb,
);

engine_store!(MongoStore, Mongo, mongo,
    row: |m| record!(m, m.mongo_id.clone(), None, Some(m.database_user.clone()), None, m.args.clone(), NO_SQLD),
    extra_setters: {
        fn set_database_user(&mut self, value: String) {
            self.database_user = Set(value);
        }
        fn set_args(&mut self, value: Option<serde_json::Value>) {
            self.args = Set(value);
        }
    },
    load: find_mongo_by_id,
    all: |db| find_all_mongo(db),
    insert: |db, new| create_mongo(db, new.name, new.app_name, new.database_user.unwrap_or_default(), new.password, new.docker_image, new.environment_id),
    delete: delete_mongo,
);

engine_store!(RedisStore, Redis, redis,
    row: |m| record!(m, m.redis_id.clone(), None, None, None, m.args.clone(), NO_SQLD),
    extra_setters: {
        fn set_args(&mut self, value: Option<serde_json::Value>) {
            self.args = Set(value);
        }
    },
    load: find_redis_by_id,
    all: |db| find_all_redis(db),
    insert: |db, new| create_redis(db, new.name, new.app_name, new.password, new.docker_image, new.environment_id),
    delete: delete_redis,
);

engine_store!(LibsqlStore, Libsql, libsql,
    row: |m| record!(m, m.libsql_id.clone(), None, Some(m.database_user.clone()), None, None, (m.sqld_node, m.sqld_primary_url.clone(), m.external_grpc_port, m.external_admin_port)),
    extra_setters: {
        fn set_database_user(&mut self, value: String) {
            self.database_user = Set(value);
        }
        fn set_sqld_node(&mut self, value: SqldNode) {
            self.sqld_node = Set(value);
        }
        fn set_sqld_primary_url(&mut self, value: Option<String>) {
            self.sqld_primary_url = Set(value);
        }
        fn set_external_grpc_port(&mut self, value: Option<i32>) {
            self.external_grpc_port = Set(value);
        }
        fn set_external_admin_port(&mut self, value: Option<i32>) {
            self.external_admin_port = Set(value);
        }
    },
    load: find_libsql_by_id,
    all: |db| find_all_libsql(db),
    insert: |db, new| create_libsql(db, new.name, new.app_name, new.database_user.unwrap_or_default(), new.password, new.docker_image, new.environment_id),
    delete: delete_libsql,
);

impl EngineActive for engine_database::ActiveModel {
    fn record(model: &engine_database::Model) -> DatabaseRecord {
        record!(
            model,
            model.engine_database_id.clone(),
            model.database_name.clone(),
            model.database_user.clone(),
            None,
            model.args.clone(),
            NO_SQLD
        )
    }
    write_back!();
    common_setters!();
    fn set_database_name(&mut self, value: String) {
        self.database_name = Set(Some(value));
    }
    fn set_database_user(&mut self, value: String) {
        self.database_user = Set(Some(value));
    }
    fn set_args(&mut self, value: Option<serde_json::Value>) {
        self.args = Set(value);
    }
}

/// A store of the shared `engine_database` table, which eight engines write to.
macro_rules! shared_store {
    ($store:ident, $engine:ident) => {
        /// The rows of one of the engines that share `engine_database`.
        #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
        pub struct $store;

        impl $store {
            /// The engine's name, as the table stores it.
            const SLUG: &'static str = Engine::$engine.slug();
        }

        impl EngineStore for $store {
            const ENGINE: Engine = Engine::$engine;
            type Active = engine_database::ActiveModel;
            type Model = engine_database::Model;

            fn load(
                db: &DatabaseConnection,
                id: &str,
            ) -> impl Future<Output = Result<Option<Self::Model>, DbErr>> + Send {
                async move {
                    Ok(find_engine_database_by_id(db, id)
                        .await?
                        .filter(|row| row.engine == Self::SLUG))
                }
            }

            fn load_all(
                db: &DatabaseConnection,
            ) -> impl Future<Output = Result<Vec<Self::Model>, DbErr>> + Send {
                find_engine_databases(db, Self::SLUG)
            }

            fn load_page(
                db: &DatabaseConnection,
                page: u64,
                per_page: u64,
            ) -> impl Future<Output = Result<(Vec<Self::Model>, u64), DbErr>> + Send {
                async move {
                    let result = page_engine_databases(db, Self::SLUG, page, per_page).await?;
                    Ok((result.data, result.total))
                }
            }

            fn insert(
                db: &DatabaseConnection,
                new: NewDatabase,
            ) -> impl Future<Output = Result<Self::Model, DbErr>> + Send {
                create_engine_database(
                    db,
                    Self::SLUG,
                    new.name,
                    new.app_name,
                    new.database_name,
                    new.database_user,
                    new.password,
                    new.docker_image,
                    new.environment_id,
                )
            }

            fn delete(
                db: &DatabaseConnection,
                id: &str,
            ) -> impl Future<Output = Result<(), DbErr>> + Send {
                async move { delete_engine_database(db, id).await.map(|_| ()) }
            }

            fn to_record(model: &Self::Model) -> DatabaseRecord {
                <engine_database::ActiveModel as EngineActive>::record(model)
            }
        }
    };
}

shared_store!(KeydbStore, Keydb);
shared_store!(DragonflyStore, Dragonfly);
shared_store!(ClickhouseStore, Clickhouse);
shared_store!(SqliteStore, Sqlite);
shared_store!(ValkeyStore, Valkey);
shared_store!(PostgisStore, Postgis);
shared_store!(TimescaledbStore, Timescaledb);
shared_store!(RustfsStore, Rustfs);
shared_store!(CassandraStore, Cassandra);
shared_store!(ScylladbStore, Scylladb);

/// An engine a clone, a move between servers, a mount or a dependency edge can name (P07.S08,
/// P07.S11). A handler mounted with a store that is not one fails to compile, so no check is left
/// to a run.
pub trait TransferableStore: EngineStore {
    /// The kind that names a database of this engine.
    const KIND: TransferResourceKind;
}

macro_rules! transferable {
    ($store:ident, $kind:ident) => {
        impl TransferableStore for $store {
            const KIND: TransferResourceKind = TransferResourceKind::$kind;
        }
    };
}

transferable!(KeydbStore, Keydb);
transferable!(DragonflyStore, Dragonfly);
transferable!(ClickhouseStore, Clickhouse);
transferable!(SqliteStore, Sqlite);
transferable!(ValkeyStore, Valkey);
transferable!(PostgisStore, Postgis);
transferable!(TimescaledbStore, Timescaledb);
transferable!(RustfsStore, Rustfs);

/// Call one async method of the store of `engine` and wait for it.
macro_rules! for_every_engine {
    ($engine:expr, $method:ident($($args:tt)*)) => {
        match $engine {
            Engine::Postgres => PostgresStore::$method($($args)*).await,
            Engine::Mysql => MysqlStore::$method($($args)*).await,
            Engine::Mariadb => MariadbStore::$method($($args)*).await,
            Engine::Mongo => MongoStore::$method($($args)*).await,
            Engine::Redis => RedisStore::$method($($args)*).await,
            Engine::Libsql => LibsqlStore::$method($($args)*).await,
            Engine::Keydb => KeydbStore::$method($($args)*).await,
            Engine::Dragonfly => DragonflyStore::$method($($args)*).await,
            Engine::Clickhouse => ClickhouseStore::$method($($args)*).await,
            Engine::Sqlite => SqliteStore::$method($($args)*).await,
            Engine::Valkey => ValkeyStore::$method($($args)*).await,
            Engine::Postgis => PostgisStore::$method($($args)*).await,
            Engine::Timescaledb => TimescaledbStore::$method($($args)*).await,
            Engine::Rustfs => RustfsStore::$method($($args)*).await,
            Engine::Cassandra => CassandraStore::$method($($args)*).await,
            Engine::Scylladb => ScylladbStore::$method($($args)*).await,
        }
    };
}

/// [`record!`] of every row a method of the store of `engine` answers, as
/// [`find_databases_with_tls`] reads them.
macro_rules! records_of_every_engine {
    ($engine:expr, $method:ident($($args:tt)*)) => {
        match $engine {
            Engine::Postgres => {
                PostgresStore::$method($($args)*).await?.iter().map(PostgresStore::to_record).collect::<Vec<_>>()
            }
            Engine::Mysql => {
                MysqlStore::$method($($args)*).await?.iter().map(MysqlStore::to_record).collect::<Vec<_>>()
            }
            Engine::Mariadb => {
                MariadbStore::$method($($args)*).await?.iter().map(MariadbStore::to_record).collect::<Vec<_>>()
            }
            Engine::Mongo => {
                MongoStore::$method($($args)*).await?.iter().map(MongoStore::to_record).collect::<Vec<_>>()
            }
            Engine::Redis => {
                RedisStore::$method($($args)*).await?.iter().map(RedisStore::to_record).collect::<Vec<_>>()
            }
            Engine::Libsql => {
                LibsqlStore::$method($($args)*).await?.iter().map(LibsqlStore::to_record).collect::<Vec<_>>()
            }
            Engine::Keydb => {
                KeydbStore::$method($($args)*).await?.iter().map(KeydbStore::to_record).collect::<Vec<_>>()
            }
            Engine::Dragonfly => {
                DragonflyStore::$method($($args)*).await?.iter().map(DragonflyStore::to_record).collect::<Vec<_>>()
            }
            Engine::Clickhouse => {
                ClickhouseStore::$method($($args)*).await?.iter().map(ClickhouseStore::to_record).collect::<Vec<_>>()
            }
            Engine::Sqlite => {
                SqliteStore::$method($($args)*).await?.iter().map(SqliteStore::to_record).collect::<Vec<_>>()
            }
            Engine::Valkey => {
                ValkeyStore::$method($($args)*).await?.iter().map(ValkeyStore::to_record).collect::<Vec<_>>()
            }
            Engine::Postgis => {
                PostgisStore::$method($($args)*).await?.iter().map(PostgisStore::to_record).collect::<Vec<_>>()
            }
            Engine::Timescaledb => {
                TimescaledbStore::$method($($args)*).await?.iter().map(TimescaledbStore::to_record).collect::<Vec<_>>()
            }
            Engine::Rustfs => {
                RustfsStore::$method($($args)*).await?.iter().map(RustfsStore::to_record).collect::<Vec<_>>()
            }
            Engine::Cassandra => {
                CassandraStore::$method($($args)*).await?.iter().map(CassandraStore::to_record).collect::<Vec<_>>()
            }
            Engine::Scylladb => {
                ScylladbStore::$method($($args)*).await?.iter().map(ScylladbStore::to_record).collect::<Vec<_>>()
            }
        }
    };
}

/// The row in `engine_database` of the database `id` that `engine` has there (P07.S08), with
/// every column of its table, or `None` when no row of that engine has the id.
pub async fn find_engine_database(
    db: &DatabaseConnection,
    engine: Engine,
    id: &str,
) -> Result<Option<engine_database::Model>, DbErr> {
    use sea_orm::{ColumnTrait, QueryFilter};
    engine_database::Entity::find_by_id(id)
        .filter(engine_database::Column::Engine.eq(engine.slug()))
        .one(db)
        .await
}

/// [`find_engine_database`] for the engine a kind names, or `None` for a kind that names no
/// engine of `engine_database`.
pub async fn find_engine_database_of_kind(
    db: &DatabaseConnection,
    kind: TransferResourceKind,
    id: &str,
) -> Result<Option<engine_database::Model>, DbErr> {
    match Engine::of_transfer_kind(kind) {
        Some(engine) => find_engine_database(db, engine, id).await,
        None => Ok(None),
    }
}

/// [`find_database`] for the engine a kind names, or `None` for a kind that names no engine of
/// `engine_database`.
pub async fn find_database_of_kind(
    db: &DatabaseConnection,
    kind: TransferResourceKind,
    id: &str,
) -> Result<Option<DatabaseRecord>, DbErr> {
    match Engine::of_transfer_kind(kind) {
        Some(engine) => find_database(db, engine, id).await,
        None => Ok(None),
    }
}

/// The row of the database `id` of `engine`, whichever table it is in.
pub async fn find_database(
    db: &DatabaseConnection,
    engine: Engine,
    id: &str,
) -> Result<Option<DatabaseRecord>, DbErr> {
    for_every_engine!(engine, find(db, id))
}

/// The image `id` of `engine` runs, as an upgrade leaves it (DBS-031).
pub async fn set_database_image(
    db: &DatabaseConnection,
    engine: Engine,
    id: &str,
    image: &str,
) -> Result<Option<DatabaseRecord>, DbErr> {
    for_every_engine!(engine, edit(db, id, |row| row.set_docker_image(image.to_owned())))
}

/// The database `id` of `engine` with its status set to `status`, or `None` when there is none.
pub async fn set_database_status(
    db: &DatabaseConnection,
    engine: Engine,
    id: &str,
    status: ApplicationStatus,
) -> Result<Option<DatabaseRecord>, DbErr> {
    for_every_engine!(engine, edit(db, id, |row| row.set_status(status)))
}

/// What a database with TLS on is told to have (P07.S03).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseTls {
    /// Whether the server speaks TLS.
    pub enable_ssl: bool,
    /// What a client is told to ask of the connection, where the server speaks TLS.
    pub ssl_mode: SslMode,
}

/// The database `id` of `engine` with its TLS set, or `None` when there is none.
pub async fn set_database_tls(
    db: &DatabaseConnection,
    engine: Engine,
    id: &str,
    tls: DatabaseTls,
) -> Result<Option<DatabaseRecord>, DbErr> {
    for_every_engine!(
        engine,
        edit(db, id, |row| {
            row.set_enable_ssl(tls.enable_ssl);
            row.set_ssl_mode(tls.ssl_mode.as_str().to_owned());
        })
    )
}

/// The names a database's certificate answers to besides its container's name.
///
/// That is the address of its server, where it has one a certificate can name: a client from
/// outside connects to that address through the published port. The address is taken as it is
/// written where it is a hostname, and left out where it is neither an address nor a name a
/// certificate answers to.
pub fn tls_certificate_names(app_name: &str, server_address: Option<&str>) -> Vec<String> {
    let Some(address) = server_address.map(str::trim).filter(|address| !address.is_empty()) else {
        return Vec::new();
    };
    let address = address.trim_start_matches('[').trim_end_matches(']');
    std::iter::once(address)
        .filter(|address| {
            address.parse::<std::net::IpAddr>().is_ok()
                || oxploy_domain::validate::validate_hostname(address).is_ok()
        })
        .map(str::to_owned)
        .filter(|address| address != app_name)
        .collect()
}

/// Every database whose row says TLS, with its engine (P07.S03), wherever it is.
///
/// Each of the fourteen stores is read: a row is in one of them.
pub async fn find_databases_with_tls(
    db: &DatabaseConnection,
) -> Result<Vec<(Engine, DatabaseRecord)>, DbErr> {
    let mut found = Vec::new();
    for engine in Engine::ALL {
        for row in records_of_every_engine!(engine, load_all(db)) {
            if row.enable_ssl {
                found.push((engine, row));
            }
        }
    }
    Ok(found)
}

/// Every database of every engine, with its engine: what the resource-agnostic API lists
/// (PLT-009, P16.S02).
///
/// Each of the fourteen stores is read: a row is in one of them.
pub async fn all_databases(
    db: &DatabaseConnection,
) -> Result<Vec<(Engine, DatabaseRecord)>, DbErr> {
    let mut found = Vec::new();
    for engine in Engine::ALL {
        for row in records_of_every_engine!(engine, load_all(db)) {
            found.push((engine, row));
        }
    }
    Ok(found)
}
