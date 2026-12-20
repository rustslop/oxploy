//! Tiny real OpenTelemetry SDK probe (P23 APM-008/010).
//!
//! Emits one OTLP/HTTP protobuf trace (the SDK default) containing a GenAI
//! span with model/tokens/cost attributes. Used by the e2e scenario to prove a
//! real OTel SDK trace lands end to end.

use std::collections::HashMap;

use opentelemetry::KeyValue;
use opentelemetry::trace::{TraceContextExt as _, Tracer, TracerProvider as _};
use opentelemetry_otlp::{SpanExporter, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::trace::TracerProvider;

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let endpoint = args.next().expect("endpoint arg");
    let key = args.next().expect("key arg");
    let model = args.next().unwrap_or_else(|| "gpt-4.1".to_owned());

    let mut headers = HashMap::new();
    headers.insert("Authorization".to_string(), format!("Bearer {key}"));

    let exporter = SpanExporter::builder()
        .with_http()
        .with_endpoint(endpoint)
        .with_headers(headers)
        .build()
        .expect("build exporter");

    let provider = TracerProvider::builder()
        .with_simple_exporter(exporter)
        .with_resource(Resource::new(vec![KeyValue::new("service.name", "real-otel-sdk-probe")]))
        .build();

    let tracer = provider.tracer("oxploy-probe");
    tracer.in_span("sdk.chat", |cx| {
        let span = cx.span();
        span.set_attribute(KeyValue::new("gen_ai.system", "openai"));
        span.set_attribute(KeyValue::new("gen_ai.request.model", model));
        span.set_attribute(KeyValue::new("gen_ai.usage.input_tokens", 120i64));
        span.set_attribute(KeyValue::new("gen_ai.usage.output_tokens", 30i64));
        span.set_attribute(KeyValue::new("gen_ai.usage.total_tokens", 150i64));
        span.set_attribute(KeyValue::new("gen_ai.usage.cost", 0.0042f64));
    });

    provider.shutdown().expect("shutdown");
}
