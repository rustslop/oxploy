//! Database adapter layer.
//!
//! Provides types for managing PostgreSQL, MySQL,
//! MariaDB, MongoDB, Redis, and LibSQL containers via Docker Swarm.
//!
//! Maps to: dokploy/packages/common/src/database.ts

pub mod types;

pub use types::{
    ConnectionInfo, DatabaseConfig, DatabaseType, engine_internal_port, engine_volume_path,
};
