//! OpenTelemetry ingest (P23.S01, APM-008/009/010).
//!
//! OTLP/JSON in the shape a real SDK sends lands as spans, the trace is
//! viewed end to end with its GenAI span flagged, a wrong key is refused,
//! and ingest over the monthly budget is a counted 429.

use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::project;
use crate::Failure;
use crate::env::Env;
use reqwest::Method;

/// Minimal OTLP/protobuf encoder (no codegen dep): enough to emit one
/// ExportTraceServiceRequest with a real-SDK-shaped GenAI span. This is the
/// wire format a real OpenTelemetry SDK sends by default (OTLP/HTTP protobuf).
fn pb_varint(mut v: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
    out
}
fn pb_len(field: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = pb_varint(u64::from(field << 3 | 2));
    out.extend(pb_varint(payload.len() as u64));
    out.extend_from_slice(payload);
    out
}
fn pb_str(field: u32, s: &str) -> Vec<u8> {
    pb_len(field, s.as_bytes())
}
fn pb_fixed64(field: u32, v: u64) -> Vec<u8> {
    let mut out = pb_varint(u64::from(field << 3 | 1));
    out.extend_from_slice(&v.to_le_bytes());
    out
}
fn pb_varint_field(field: u32, v: u64) -> Vec<u8> {
    let mut out = pb_varint(u64::from(field << 3));
    out.extend(pb_varint(v));
    out
}
fn pb_double(field: u32, v: f64) -> Vec<u8> {
    let mut out = pb_varint(u64::from(field << 3 | 1));
    out.extend_from_slice(&v.to_le_bytes());
    out
}
fn pb_kv_string(key: &str, value: &str) -> Vec<u8> {
    // KeyValue: key=1, value=2 AnyValue(string_value=1)
    let anyv = pb_str(1, value);
    let mut kv = pb_str(1, key);
    kv.extend(pb_len(2, &anyv));
    kv
}
fn pb_kv_int(key: &str, value: i64) -> Vec<u8> {
    let anyv = pb_varint_field(3, value.cast_unsigned());
    let mut kv = pb_str(1, key);
    kv.extend(pb_len(2, &anyv));
    kv
}
fn pb_kv_double(key: &str, value: f64) -> Vec<u8> {
    let anyv = pb_double(4, value);
    let mut kv = pb_str(1, key);
    kv.extend(pb_len(2, &anyv));
    kv
}
/// Build an OTLP/protobuf ExportTraceServiceRequest containing one GenAI span.
fn otlp_protobuf_trace(trace_id_hex: &str, span_id_hex: &str, model: &str) -> Vec<u8> {
    let trace_id = hex::decode(trace_id_hex).unwrap_or_else(|_| vec![0; 16]);
    let span_id = hex::decode(span_id_hex).unwrap_or_else(|_| vec![0; 8]);
    // Span
    let mut span = Vec::new();
    span.extend(pb_len(1, &trace_id)); // trace_id
    span.extend(pb_len(2, &span_id)); // span_id
    span.extend(pb_str(5, "sdk.chat")); // name
    span.extend(pb_varint_field(6, 3)); // kind = CLIENT
    span.extend(pb_fixed64(7, 1_000_000)); // start
    span.extend(pb_fixed64(8, 5_000_000)); // end
    // attributes
    for kv in [
        pb_kv_string("gen_ai.system", "openai"),
        pb_kv_string("gen_ai.request.model", model),
        pb_kv_int("gen_ai.usage.input_tokens", 120),
        pb_kv_int("gen_ai.usage.output_tokens", 30),
        pb_kv_double("gen_ai.usage.cost", 0.0042),
    ] {
        span.extend(pb_len(9, &kv));
    }
    // status code=1 OK
    let status = pb_varint_field(3, 1);
    span.extend(pb_len(15, &status));

    // ScopeSpans { spans=2 }
    let scope_spans = pb_len(2, &span);
    // Resource { attributes: service.name }
    let mut resource = Vec::new();
    resource.extend(pb_len(1, &pb_kv_string("service.name", "real-otel-sdk-probe")));
    // ResourceSpans { resource=1, scope_spans=2 }
    let mut rs = Vec::new();
    rs.extend(pb_len(1, &resource));
    rs.extend(pb_len(2, &scope_spans));
    // ExportTraceServiceRequest { resource_spans=1 }
    pb_len(1, &rs)
}

/// Turn observability on for the project with the given flags, returning
/// the settings id and a fresh ingest key.
async fn enable(
    env: &Env,
    api: &crate::api::ApiClient,
    project: &str,
    flags: Value,
) -> Result<(String, String), Failure> {
    let made = api.get(&format!("projects/{project}/observability")).await?;
    let made: Value = made.decode().map_err(|e| env.abort(format!("settings: {e}")))?;
    let sid = made["id"].as_str().unwrap_or_default().to_owned();
    let mut body = flags;
    body["enabled"] = json!(true);
    body["rotate_key"] = json!(true);
    let saved = api.put(&format!("projects/{project}/observability"), body).await?;
    let saved: Value = saved.decode().map_err(|e| env.abort(format!("enable: {e}")))?;
    let key = saved["ingest_key"].as_str().unwrap_or_default().to_owned();
    if sid.is_empty() || key.is_empty() {
        return Err(env.abort(format!("no settings id or key: {saved}")));
    }
    Ok((sid, key))
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "otel").await?;
        let (sid, key) = enable(env, &api, &project, json!({ "otel_enabled": true })).await?;
        let trace = json!({
            "resourceSpans": [{
                "resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "api"}}]},
                "scopeSpans": [{"spans": [
                    {"traceId": "t1", "spanId": "s1", "name": "GET /pay", "startTimeUnixNano": "1000", "endTimeUnixNano": "5000"},
                    {"traceId": "t1", "spanId": "s2", "parentSpanId": "s1", "name": "chat", "startTimeUnixNano": "2000", "endTimeUnixNano": "4000",
                     "attributes": [{"key": "gen_ai.system", "value": {"stringValue": "openai"}}]}
                ]}]
            }]
        });
        let auth = format!("Bearer {key}");
        let sent = api
            .send_with_headers(
                Method::POST,
                &format!("ingest/{sid}/v1/traces"),
                Some(trace.to_string()),
                Duration::from_secs(10),
                &[("authorization", &auth)],
            )
            .await?;
        env.is("the trace is stored", sent.code() == 200, || sent.problem());
        let view = api.get(&format!("projects/{project}/observability/traces?trace_id=t1")).await?;
        let view: Value = view.decode()?;
        env.is(
            "the trace reads back end to end, GenAI flagged",
            view["spans"].as_array().is_some_and(|s| s.len() == 2)
                && view["spans"][1]["is_genai"] == true,
            || format!("{view}"),
        );

        // Real OTLP/HTTP protobuf (the wire format OTel SDKs emit by default),
        // carrying GenAI semantic-convention model/tokens/cost attributes.
        let proto =
            otlp_protobuf_trace("0af7651916cd43dd8448eb211c80319c", "b7ad6b7169203331", "gpt-4.1");
        let sent_proto = api
            .send_bytes_with_headers(
                Method::POST,
                &format!("ingest/{sid}/v1/traces"),
                proto,
                "application/x-protobuf",
                Duration::from_secs(10),
                &[("authorization", &auth)],
            )
            .await?;
        env.is("a real OTLP/protobuf trace is stored", sent_proto.code() == 200, || {
            sent_proto.problem()
        });
        let pview = api
            .get(&format!(
                "projects/{project}/observability/traces?trace_id=0af7651916cd43dd8448eb211c80319c"
            ))
            .await?;
        let pview: Value = pview.decode()?;
        let span = pview["spans"].as_array().and_then(|s| s.first());
        env.is(
            "the protobuf trace reads back end to end with GenAI model/tokens/cost",
            span.is_some_and(|s| {
                s["is_genai"] == true
                    && s["genai_model"] == "gpt-4.1"
                    && s["genai_input_tokens"] == 120
                    && s["genai_output_tokens"] == 30
                    && s["genai_total_tokens"] == 150
                    && s["genai_cost"] == 0.0042
            }),
            || format!("{pview}"),
        );

        env.section("A real opentelemetry-otlp SDK binary sends a trace");
        let probe = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("oxploy-otel-probe")));
        let probe_ok = probe.as_ref().is_some_and(|path| path.is_file());
        env.is("the real OTel SDK probe binary is built beside the runner", probe_ok, || {
            format!(
                "missing {}",
                probe
                    .as_ref()
                    .map_or_else(|| "<runner dir>".to_owned(), |p| p.display().to_string())
            )
        });
        if let Some(probe) = probe.filter(|path| path.is_file()) {
            let endpoint =
                format!("{}/api/v1/ingest/{sid}/v1/traces", env.url().trim_end_matches('/'));
            let model = "sdk-probe-model";
            let output = std::process::Command::new(&probe)
                .arg(&endpoint)
                .arg(&key)
                .arg(model)
                .output()
                .map_err(|error| {
                    Failure::new(format!("the OTel SDK probe did not run: {error}"))
                })?;
            env.is("the real OTel SDK probe exits 0", output.status.success(), || {
                format!(
                    "probe {}: {}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr).trim()
                )
            });
            let mut found: Option<Value> = None;
            for _ in 0..20 {
                let latest =
                    api.get(&format!("projects/{project}/observability/traces?limit=20")).await?;
                let latest: Value = latest.decode().unwrap_or(Value::Null);
                found = latest["traces"].as_array().and_then(|traces| {
                    traces
                        .iter()
                        .find(|trace| trace["service_name"] == json!("real-otel-sdk-probe"))
                        .cloned()
                });
                if found.is_some() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            env.is(
                "the real SDK trace is listed end to end with GenAI model, tokens and cost",
                found.as_ref().is_some_and(|trace| {
                    trace["span_count"] == 1
                        && trace["name"] == "sdk.chat"
                        && trace["has_genai"] == true
                        && trace["genai_model"] == model
                        && trace["genai_input_tokens"] == 120
                        && trace["genai_output_tokens"] == 30
                        && trace["genai_total_tokens"] == 150
                        && trace["genai_cost"]
                            .as_f64()
                            .is_some_and(|cost| (cost - 0.0042).abs() < 1e-9)
                }),
                || format!("traces: {found:?}"),
            );
            if let Some(trace_id) =
                found.as_ref().and_then(|trace| trace["trace_id"].as_str()).map(str::to_owned)
            {
                let view = api
                    .get(&format!("projects/{project}/observability/traces?trace_id={trace_id}"))
                    .await?;
                let view: Value = view.decode().unwrap_or(Value::Null);
                let span = view["spans"].as_array().and_then(|spans| spans.first());
                env.is(
                    "the real SDK trace can be viewed with its GenAI span flagged",
                    span.is_some_and(|span| {
                        span["name"] == "sdk.chat"
                            && span["service_name"] == "real-otel-sdk-probe"
                            && span["is_genai"] == true
                            && span["genai_model"] == model
                    }),
                    || format!("trace view: {view}"),
                );
            }
        }

        env.section("Sustained ingest load (O-7 measurement)");
        let load_started = Instant::now();
        let mut accepted_spans = 0u64;
        let mut failed_batches = 0u32;
        for batch in 0..20u32 {
            let mut spans = Vec::new();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .and_then(|elapsed| u64::try_from(elapsed.as_nanos()).ok())
                .unwrap_or(0);
            for index in 0..100u32 {
                spans.push(json!({
                    "traceId": format!("{:032x}", u128::from(batch) * 1_000_000 + u128::from(index)),
                    "spanId": format!("{:016x}", u64::from(index) + 1),
                    "name": "load.span",
                    "startTimeUnixNano": (now + u64::from(index)).to_string(),
                    "endTimeUnixNano": (now + u64::from(index) + 1000).to_string(),
                    "attributes": [
                        {"key": "gen_ai.system", "value": {"stringValue": "openai"}},
                        {"key": "gen_ai.request.model", "value": {"stringValue": "gpt-4.1"}},
                        {"key": "gen_ai.usage.input_tokens", "value": {"intValue": "10"}},
                        {"key": "gen_ai.usage.output_tokens", "value": {"intValue": "5"}}
                    ]
                }));
            }
            let payload = json!({
                "resourceSpans": [{"resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "load-harness"}}]}, "scopeSpans": [{"spans": spans}]}]
            });
            let answer = api
                .send_with_headers(
                    Method::POST,
                    &format!("ingest/{sid}/v1/traces"),
                    Some(payload.to_string()),
                    Duration::from_secs(30),
                    &[("authorization", &auth)],
                )
                .await?;
            if answer.code() == 200 {
                accepted_spans += 100;
            } else {
                failed_batches += 1;
            }
        }
        let elapsed = load_started.elapsed();
        let accepted_float = f64::from(u32::try_from(accepted_spans).unwrap_or(u32::MAX));
        let spans_per_second =
            if elapsed.is_zero() { 0.0 } else { accepted_float / elapsed.as_secs_f64() };
        env.is(
            "2000 spans over 20 OTLP batches are accepted",
            accepted_spans == 2000 && failed_batches == 0,
            || format!("accepted {accepted_spans}, failed batches {failed_batches}"),
        );
        env.pass(&format!(
            "OTel load: 2000 spans accepted in {:.3}s ({:.1} spans/s)",
            elapsed.as_secs_f64(),
            spans_per_second
        ));

        let refused = api
            .send_with_headers(
                Method::POST,
                &format!("ingest/{sid}/v1/traces"),
                Some(trace.to_string()),
                Duration::from_secs(10),
                &[("authorization", "Bearer oxp_wrong")],
            )
            .await?;
        env.eq("a wrong ingest key is refused", &refused.code(), &401);
        let _ = api
            .put(
                &format!("projects/{project}/observability"),
                json!({ "monthly_budget_bytes": 10 }),
            )
            .await?;
        let over = api
            .send_with_headers(
                Method::POST,
                &format!("ingest/{sid}/v1/traces"),
                Some(trace.to_string()),
                Duration::from_secs(10),
                &[("authorization", &auth)],
            )
            .await?;
        env.eq("ingest over the budget is refused", &over.code(), &429);
        Ok(())
    })
}
