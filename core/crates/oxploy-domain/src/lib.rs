//! OXploy Domain Types
//!
//! Core domain types, IDs, environment handling, Traefik configuration,
//! and permission definitions for the OXploy platform.
//!
//! # Modules
//!
//! - [`types`] - All status/type enumerations (BuildType, AppStatus, etc.)
//! - [`id`] - ULID-based strongly-typed ID newtypes
//! - [`env`] - Environment variable types and resolver
//! - [`error`] - Domain error types
//! - [`path`] - Safe filesystem path types
//! - [`permissions`] - RBAC permission types
//! - [`traefik`] - Traefik reverse-proxy configuration types

#![warn(missing_docs)]

pub mod env;
pub mod error;
pub mod id;
pub mod path;
pub mod permissions;
pub mod traefik;
pub mod types;

// Re-export the most commonly used types at crate root
pub use env::{EnvResolver, EnvValue};
pub use error::DomainError;
pub use id::*;
pub use path::OxployPath;
pub use permissions::{Action, Permission, PermissionSet, ResourceType};
pub use types::*;
