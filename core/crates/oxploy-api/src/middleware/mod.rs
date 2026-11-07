//! Middleware layer for the Oxploy API.
//!
//! When the `cloud` feature is enabled, additional middleware for audit
//! logging is available for enterprise support.
//!
//! The OTLP tracing middleware that used to live here was deleted in
//! P00.S11: nothing ever called it and its opentelemetry dependencies were
//! never declared, so it had never compiled. P12.S05 rebuilds telemetry
//! against actual requirements by deploying an OpenTelemetry Collector
//! container per server.

#![allow(missing_docs)]

#[cfg(feature = "cloud")]
mod audit;

#[cfg(feature = "cloud")]
pub use audit::audit_middleware_with_state;
