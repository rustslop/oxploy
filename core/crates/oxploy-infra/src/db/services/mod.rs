//! CRUD service layer for database entities.
//!
//! Each module provides create/read/update/delete operations for a group
//! of related entities, using SeaORM's active model patterns.

pub mod ai_gateway;
pub mod auth;
pub mod core;
pub mod env_var;
pub mod groups;
pub mod infra;
pub mod instance_variable;
pub mod secret_manager_link;
