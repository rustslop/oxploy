//! Maps to: dokploy/packages/server/src/utils/docker/types.ts + compose utilities
//!
//! Core domain types, IDs, environment handling, Traefik configuration,
//! Docker Compose parsing/randomization, and permission definitions.
//!
//! # Modules
//!
//! - [`types`] - All status/type enumerations (`BuildType`, `ApplicationStatus`, etc.)
//! - [`id`] - ULID-based strongly-typed ID newtypes
//! - [`env`] - Environment variable types and resolver
//! - [`error`] - Domain error types
//! - [`path`] - Safe filesystem path types
//! - [`permissions`] - RBAC permission types
//! - [`traefik`] - Traefik reverse-proxy configuration types
//! - [`compose`] - Docker Compose parsing, suffix randomization, and validation

#![warn(missing_docs)]
#![allow(clippy::doc_markdown)]

pub mod compose;
pub mod env;
pub mod error;
pub mod id;
pub mod path;
pub mod permissions;
pub mod traefik;
pub mod types;

// Re-export the most commonly used types at crate root
pub use compose::{parse_compose, serialize_compose, ComposeSpecification};
pub use env::{EnvResolver, EnvValue};
pub use error::DomainError;
pub use id::*;
pub use path::OxployPath;
pub use permissions::{Action, Permission, PermissionSet, ResourceType};
pub use types::*;
