//! Traefik configuration I/O operations for OXploy.
//!
//! This crate provides atomic file-level operations for reading, writing, and
//! managing Traefik dynamic configuration files, as well as helpers for
//! generating Docker / Compose labels and performing initial Traefik setup.
//!
//! # Modules
//!
//! - [`error`] - Error types for Traefik I/O operations
//! - [`writer`] - Atomic YAML config file writer
//! - [`reader`] - Config file reader and directory listing
//! - [`setup`] - Traefik directory initialization and default configs
//! - [`labels`] - Docker / Compose label generation from domain types

#![allow(clippy::doc_markdown)]

#![warn(missing_docs)]

pub mod error;
pub mod labels;
pub mod reader;
pub mod setup;
pub mod writer;

// Re-export core domain types for convenience
pub use oxploy_domain::traefik::{
    TraefikDynamicConfig, TraefikHealthCheck, TraefikHttpConfig, TraefikLoadBalancer,
    TraefikMiddleware, TraefikRouter, TraefikServer, TraefikService, TraefikTlsConfig,
};
pub use oxploy_domain::types::CertificateType;

// Re-export error type
pub use error::TraefikError;
