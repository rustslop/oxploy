//! Middleware layer for the Oxploy API.
//!
//! The audit-log middleware records every mutating API operation; it used
//! to be an enterprise (cloud-gated) extra and ships in every build since
//! IAM-025 (P14.S02).
//!
//! The OTLP tracing middleware that used to live here was deleted in
//! P00.S11: nothing ever called it and its opentelemetry dependencies were
//! never declared, so it had never compiled. P12.S05 rebuilds telemetry
//! against actual requirements by deploying an OpenTelemetry Collector
//! container per server.

#![allow(missing_docs)]

mod audit;

pub use audit::audit_middleware_with_state;
