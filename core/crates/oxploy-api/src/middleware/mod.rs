//! Middleware layer for the Oxploy API.
//!
//! Modules:
//! - `ws_rate_limit` — per-IP concurrent WebSocket connection limiter
//! - `ws_compression` — permessage-deflate compression for WebSocket connections
//!
//! When the `cloud` feature is enabled, additional middleware for audit
//! logging and distributed tracing is available for enterprise support.

#![allow(missing_docs)]

pub mod ws_compression;
pub mod ws_rate_limit;

#[cfg(feature = "cloud")]
mod audit;

#[cfg(feature = "cloud")]
pub use audit::AuditLogLayer;

#[cfg(feature = "cloud")]
pub mod tracing;
