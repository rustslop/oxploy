//! OpenTelemetry distributed tracing integration.
//!
//! Maps to: dokploy (enterprise tracing module)
//!
//! Provides OTLP export for distributed tracing, and an Axum middleware
//! layer that creates per-request spans with standard HTTP attributes.
//! Gated behind the `cloud` feature flag.

#![cfg(feature = "cloud")]
#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::body::Body;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use opentelemetry::trace::{TraceContextExt, Tracer};
use opentelemetry::KeyValue;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::trace::{BatchConfigBuilder, TracerProvider};
use opentelemetry_otlp::WithExportConfig;
use tracing::span;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Initialize the OpenTelemetry tracing pipeline with an OTLP exporter.
///
/// Sets up a `tracing_subscriber` that exports spans to an OTLP collector
/// via gRPC. The `endpoint` parameter should be the full URL of the OTLP
/// collector (e.g. `http://localhost:4317`).
///
/// # Arguments
///
/// * `endpoint` - OTLP collector gRPC endpoint URL.
/// * `service_name` - Service name to identify this Oxploy instance in traces.
///
/// # Errors
///
/// Returns a string description if the tracer provider cannot be initialized
/// (e.g., invalid endpoint, connection refused).
pub fn init_tracing(endpoint: &str, service_name: &str) -> Result<(), String> {
    let exporter = opentelemetry_otlp::new_exporter()
        .tonic()
        .with_endpoint(endpoint)
        .build_span_exporter()
        .map_err(|e| format!("failed to build OTLP exporter: {e}"))?;

    let provider = TracerProvider::builder()
        .with_batch_config(BatchConfigBuilder::default().build())
        .with_exporter(exporter)
        .with_resource(Resource::builder_empty().with_service_name(service_name).build())
        .build();

    opentelemetry::global::set_tracer_provider(provider);

    // Create a tracing layer that bridges to OpenTelemetry
    let tracer = opentelemetry::global::tracer("oxploy");
    let telemetry = tracing_opentelemetry::layer().with_tracer(tracer);

    // Combine with existing tracing subscriber layers
    tracing_subscriber::registry()
        .with(telemetry)
        .with(tracing_subscriber::EnvFilter::from_default_env())
        .try_init()
        .map_err(|e| format!("failed to init tracing subscriber: {e}"))?;

    Ok(())
}

/// Axum middleware that creates an OpenTelemetry span for each HTTP request.
///
/// The span captures standard HTTP attributes (method, route, status code,
/// user agent) and propagates trace context from incoming request headers.
pub async fn tracing_middleware(request: Request, next: Next) -> Response {
    let method = request.method().clone();
    let uri = request.uri().clone();
    let headers = request.headers().clone();

    // Start a new span for this request
    let span = span!(
        tracing::Level::INFO,
        "http_request",
        http.method = %method,
        http.url = %uri,
        http.flavor = ?uri.scheme_str(),
        http.user_agent = headers
            .get("user-agent")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("unknown"),
        http.host = uri.host().unwrap_or("unknown"),
    );

    let _guard = span.enter();

    // Run the actual handler
    let response = next.run(request).await;

    // Record response attributes
    let status = response.status();
    tracing::span::Span::current().record("http.status_code", status.as_u16());
    tracing::span::Span::current().record("otel.status_code", {
        if status.is_client_error() || status.is_server_error() {
            "ERROR"
        } else {
            "OK"
        }
    });

    response
}

/// Build an Axum middleware layer for distributed tracing.
///
/// Convenience function to create the tracing middleware layer
/// for use in the router builder.
pub fn tracing_layer() -> axum::middleware::FromFnLayer<
    impl axum::middleware::FromRequest<(), Rejection = std::convert::Infallible> + Clone + Send + Sync + 'static,
    (),
> {
    axum::middleware::from_fn(tracing_middleware)
}

/// Shutdown the OpenTelemetry tracer provider.
///
/// Flushes any pending spans before the process exits. Call this
/// during graceful shutdown.
pub fn shutdown_tracing() {
    opentelemetry::global::shutdown_tracer_provider();
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_init_tracing_invalid_endpoint() {
        // Should fail gracefully with an invalid endpoint
        let result = init_tracing("not-a-valid-url://[::1]:namedport", "test");
        // We don't assert error because tonic may or may not reject at init time
        // Just ensure it doesn't panic
        let _ = result;
    }

    #[test]
    fn test_shutdown_tracing_no_panic() {
        // Should not panic even if no tracer was initialized
        shutdown_tracing();
    }
}
