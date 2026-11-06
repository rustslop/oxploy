//! Middleware layer for the Oxploy API.
//!
//! When the `cloud` feature is enabled, additional middleware for audit
//! logging and distributed tracing is available for enterprise support.

#![allow(missing_docs)]

#[cfg(feature = "cloud")]
mod audit;

#[cfg(feature = "cloud")]
pub use audit::audit_middleware_with_state;

#[cfg(feature = "cloud")]
pub mod tracing;
