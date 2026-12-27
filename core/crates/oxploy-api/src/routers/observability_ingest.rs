//! Application observability ingest (P23): the public surface unmodified
//! SDKs and scripts send to, authenticated by the per-project ingest key
//! (or, for revenue webhooks, by the provider signature alone).
//!
//! - OTLP over HTTP (`/ingest/{settings}/v1/traces|metrics|logs`), JSON
//!   and protobuf bodies as a real OpenTelemetry SDK sends them (APM-008).
//! - Sentry store and envelope ingest from an unmodified Sentry SDK
//!   (APM-006), grouped by fingerprint (APM-007).
//! - The web-analytics script and collection endpoint (APM-001/003):
//!   cookieless daily visitor hashing, hashed visitor addresses, bot
//!   flagging, Core Web Vitals from the browser.
//! - Session-replay segments (APM-004), masked server-side before storage
//!   where the project asks for masking (the default).
//! - Agent log lines (APM-011) and proxy request lines (APM-016), both
//!   redacted and budgeted like everything else here.
//! - Cron check-ins (APM-014) and payment-provider revenue webhooks
//!   (APM-017): signature-verified, deduplicated, no card data stored.
//!
//! Every route charges the project's monthly ingest budget before
//! storing: over budget is a counted 429, a disabled signal a 403, and
//! neither takes the panel down (APM-008 acceptance).

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::response::{Html, IntoResponse};
use hmac::{Hmac, Mac};
use oxploy_domain::observability as obs;
use oxploy_infra::db::entities::{
    analytics_event, cron_monitor, error_event, error_group, obs_request_log, obs_settings,
    otel_log, otel_metric, otel_span, revenue_event, session_replay, status_page,
};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;
use std::fmt::Write as _;
use time::OffsetDateTime;
use tracing::{instrument, warn};
use ulid::Ulid;

use super::observability::{attrs_value, authenticate_ingest, charge_budget, public_status_value};
use crate::error::ApiError;
use crate::extractors::ClientIp;
use crate::state::AppState;

fn new_id() -> String {
    Ulid::new().to_string()
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

type HmacSha256 = Hmac<Sha256>;

/// Query carrying the ingest key where a sender cannot set headers.
#[derive(Debug, Default, Deserialize)]
pub struct IngestQuery {
    /// Ingest key (browser scripts: a beacon sets no headers).
    pub key: Option<String>,
}

fn content_type(headers: &HeaderMap) -> String {
    headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn json_body(bytes: &[u8]) -> Result<Value, ApiError> {
    serde_json::from_slice(bytes)
        .map_err(|_| ApiError::BadRequest("body is not valid JSON".to_owned()))
}

fn nano_now() -> i64 {
    i64::try_from(now().unix_timestamp_nanos()).unwrap_or(0)
}

/// A numeric timestamp of unknown unit folded to nanoseconds.
fn nano_of(value: Option<&Value>) -> i64 {
    let Some(n) = value.and_then(Value::as_i64) else {
        return nano_now();
    };
    match n {
        x if x > 1_000_000_000_000_000_000 => x,
        x if x > 1_000_000_000_000_000 => x * 1_000,
        x if x > 1_000_000_000_000 => x * 1_000_000,
        x if x > 1_000_000_000 => x * 1_000_000_000,
        _ => nano_now(),
    }
}

async fn insert_spans(
    state: &AppState,
    settings: &obs_settings::Model,
    spans: Vec<obs::SpanIn>,
) -> Result<u64, ApiError> {
    let at = now();
    let mut models = Vec::new();
    for span in spans {
        models.push(otel_span::ActiveModel {
            id: Set(new_id()),
            settings_id: Set(settings.id.clone()),
            project_id: Set(settings.project_id.clone()),
            trace_id: Set(span.trace_id),
            span_id: Set(span.span_id),
            parent_span_id: Set(span.parent_span_id),
            name: Set(span.name),
            kind: Set(span.kind),
            service_name: Set(span.service_name),
            start_unix_nano: Set(span.start_unix_nano),
            end_unix_nano: Set(span.end_unix_nano),
            duration_ns: Set((span.end_unix_nano - span.start_unix_nano).max(0)),
            status_code: Set(span.status_code),
            is_genai: Set(obs::is_genai_span(&span.attributes.clone())),
            attributes: Set(attrs_value(&span.attributes)),
            ingested_at: Set(at),
        });
    }
    let count = models.len() as u64;
    for chunk in models.chunks(500) {
        otel_span::Entity::insert_many(chunk.iter().cloned()).exec(&state.db).await?;
    }
    Ok(count)
}

async fn insert_metrics(
    state: &AppState,
    settings: &obs_settings::Model,
    metrics: Vec<obs::MetricIn>,
) -> Result<u64, ApiError> {
    let at = now();
    let mut models = Vec::new();
    for metric in metrics {
        models.push(otel_metric::ActiveModel {
            id: Set(new_id()),
            settings_id: Set(settings.id.clone()),
            project_id: Set(settings.project_id.clone()),
            name: Set(metric.name),
            unit: Set(metric.unit),
            kind: Set(metric.kind),
            service_name: Set(metric.service_name),
            timestamp_unix_nano: Set(metric.timestamp_unix_nano),
            value: Set(metric.value),
            count: Set(metric.count),
            attributes: Set(attrs_value(&metric.attributes)),
            ingested_at: Set(at),
        });
    }
    let count = models.len() as u64;
    for chunk in models.chunks(500) {
        otel_metric::Entity::insert_many(chunk.iter().cloned()).exec(&state.db).await?;
    }
    Ok(count)
}

async fn insert_logs(
    state: &AppState,
    settings: &obs_settings::Model,
    logs: Vec<obs::LogIn>,
) -> Result<u64, ApiError> {
    let at = now();
    let mut models = Vec::new();
    for log in logs {
        models.push(otel_log::ActiveModel {
            id: Set(new_id()),
            settings_id: Set(settings.id.clone()),
            project_id: Set(settings.project_id.clone()),
            timestamp_unix_nano: Set(log.timestamp_unix_nano),
            severity_number: Set(log.severity_number),
            severity_text: Set(log.severity_text),
            body: Set(obs::redact_text(&log.body)),
            service_name: Set(log.service_name),
            trace_id: Set(log.trace_id),
            span_id: Set(log.span_id),
            attributes: Set(attrs_value(&log.attributes)),
            ingested_at: Set(at),
        });
    }
    let count = models.len() as u64;
    for chunk in models.chunks(500) {
        otel_log::Entity::insert_many(chunk.iter().cloned()).exec(&state.db).await?;
    }
    Ok(count)
}

/// `POST /ingest/{sid}/v1/{signal}`: OTLP/HTTP ingest for traces, metrics
/// and logs, in JSON or protobuf as the SDK sends it.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ingest/{sid}/v1/{signal}", operation_id = "observability_otlp_ingest", tag = "observability", params(("sid" = String, Path), ("signal" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn otlp_ingest(
    State(state): State<AppState>,
    Path((sid, signal)): Path<(String, String)>,
    Query(query): Query<IngestQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    if !matches!(signal.as_str(), "traces" | "metrics" | "logs") {
        return Err(ApiError::NotFound("unknown OTLP signal".to_owned()));
    }
    let settings = authenticate_ingest(&state, &sid, &headers, query.key.as_deref()).await?;
    let settings = charge_budget(
        &state,
        &settings,
        u64::try_from(body.len()).unwrap_or(0),
        settings.otel_enabled,
    )
    .await?;
    let is_proto = content_type(&headers).contains("protobuf") || !body.starts_with(b"{");
    let stored = match signal.as_str() {
        "traces" => {
            let spans = if is_proto {
                obs::spans_from_proto(&body)
            } else {
                obs::spans_from_json(&json_body(&body)?)
            };
            insert_spans(&state, &settings, spans).await?
        }
        "metrics" => {
            let metrics = if is_proto {
                obs::metrics_from_proto(&body)
            } else {
                obs::metrics_from_json(&json_body(&body)?)
            };
            insert_metrics(&state, &settings, metrics).await?
        }
        _ => {
            let logs = if is_proto {
                obs::logs_from_proto(&body)
            } else {
                obs::logs_from_json(&json_body(&body)?)
            };
            insert_logs(&state, &settings, logs).await?
        }
    };
    Ok(Json(json!({
        "partialSuccess": { "rejectedCount": 0, "stored": stored }
    })))
}

fn frames_of(ary: &[Value]) -> Vec<String> {
    ary.iter()
        .map(|frame| {
            let file = frame.get("filename").and_then(Value::as_str).unwrap_or_default();
            let func = frame.get("function").and_then(Value::as_str).unwrap_or_default();
            let line = frame.get("lineno").and_then(Value::as_u64).unwrap_or(0);
            format!("{file}:{func}:{line}")
        })
        .collect()
}

fn sentry_frames(event: &Value) -> Vec<String> {
    let from_exception = event
        .get("exception")
        .and_then(|e| e.get("values"))
        .and_then(Value::as_array)
        .and_then(|values| values.last().cloned())
        .and_then(|last| {
            last.get("stacktrace").and_then(|s| s.get("frames")).and_then(Value::as_array).cloned()
        })
        .map_or_else(Vec::new, |ary| frames_of(&ary));
    if !from_exception.is_empty() {
        return from_exception;
    }
    event
        .get("stacktrace")
        .and_then(|s| s.get("frames"))
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |ary| frames_of(ary))
}

/// Store one Sentry-shaped event: deduplicate by event id, group by
/// fingerprint (counting a repeat, reopening a resolved group), then
/// evaluate the error alert rules against the group.
async fn process_sentry_event(
    state: &AppState,
    settings: &obs_settings::Model,
    event: &Value,
) -> Result<String, ApiError> {
    let event_id = event
        .get("event_id")
        .and_then(Value::as_str)
        .map(|s| s.replace('-', ""))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| Ulid::new().to_string());
    if let Some(existing) = error_event::Entity::find()
        .filter(error_event::Column::SettingsId.eq(settings.id.clone()))
        .filter(error_event::Column::SentryEventId.eq(event_id.clone()))
        .one(&state.db)
        .await?
    {
        return Ok(existing.sentry_event_id);
    }
    let exception = event
        .get("exception")
        .and_then(|e| e.get("values"))
        .and_then(Value::as_array)
        .and_then(|v| v.last().cloned());
    let exc_type = exception
        .as_ref()
        .and_then(|e| e.get("type"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let exc_value = exception
        .as_ref()
        .and_then(|e| e.get("value"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let message = event
        .get("message")
        .and_then(|m| {
            m.get("message")
                .or_else(|| m.get("formatted"))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| m.as_str().map(str::to_owned))
        })
        .unwrap_or_default();
    let logentry = event
        .get("logentry")
        .and_then(|m| m.get("message").or_else(|| m.get("formatted")))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let title = if !exc_type.is_empty() || !exc_value.is_empty() {
        let mut t = exc_type.clone();
        if !exc_value.is_empty() {
            if !t.is_empty() {
                t.push_str(": ");
            }
            t.push_str(&exc_value);
        }
        t
    } else if !message.is_empty() {
        message.clone()
    } else if !logentry.is_empty() {
        logentry.clone()
    } else {
        event.get("culprit").and_then(Value::as_str).unwrap_or("unknown error").to_owned()
    };
    let culprit = event.get("culprit").and_then(Value::as_str).unwrap_or_default().to_owned();
    let level = event.get("level").and_then(Value::as_str).unwrap_or("error").to_owned();
    let platform = event.get("platform").and_then(Value::as_str).unwrap_or_default().to_owned();
    let frames = sentry_frames(event);
    let top_frames: Vec<String> = frames.iter().rev().take(5).cloned().collect();
    let fingerprint = obs::error_fingerprint(&exc_type, &title, &culprit, &top_frames);
    // An explicit Sentry fingerprint wins over the computed one.
    let fingerprint =
        event.get("fingerprint").and_then(Value::as_array).map_or(fingerprint, |parts| {
            let joined: Vec<String> =
                parts.iter().filter_map(Value::as_str).map(str::to_owned).collect();
            obs::sha256_hex(&joined.join("\u{1f}"))
        });
    let at = now();
    let group = match error_group::Entity::find()
        .filter(error_group::Column::SettingsId.eq(settings.id.clone()))
        .filter(error_group::Column::Fingerprint.eq(fingerprint.clone()))
        .one(&state.db)
        .await?
    {
        Some(group) => {
            let mut active: error_group::ActiveModel = group.clone().into();
            active.count = Set(group.count + 1);
            active.last_seen = Set(at);
            active.status = Set("unresolved".to_owned());
            active.updated_at = Set(at);
            active.update(&state.db).await?
        }
        None => {
            error_group::ActiveModel {
                id: Set(new_id()),
                settings_id: Set(settings.id.clone()),
                project_id: Set(settings.project_id.clone()),
                fingerprint: Set(fingerprint),
                title: Set(obs::redact_text(&title)),
                culprit: Set(culprit.clone()),
                level: Set(level.clone()),
                exception_type: Set(exc_type.clone()),
                count: Set(1),
                first_seen: Set(at),
                last_seen: Set(at),
                status: Set("unresolved".to_owned()),
                sample_event_id: Set(Some(event_id.clone())),
                created_at: Set(at),
                updated_at: Set(at),
            }
            .insert(&state.db)
            .await?
        }
    };
    let tags = match event.get("tags") {
        Some(Value::Array(pairs)) => {
            let mut map = serde_json::Map::new();
            for pair in pairs {
                if let Some(arr) = pair.as_array()
                    && arr.len() >= 2
                    && let (Some(k), Some(v)) = (arr[0].as_str(), arr[1].as_str())
                {
                    map.insert(k.to_owned(), json!(v));
                }
            }
            Value::Object(map)
        }
        Some(other) => other.clone(),
        None => json!({}),
    };
    let stacktrace = event
        .get("exception")
        .or_else(|| event.get("stacktrace"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let row = error_event::ActiveModel {
        id: Set(new_id()),
        settings_id: Set(settings.id.clone()),
        project_id: Set(settings.project_id.clone()),
        group_id: Set(Some(group.id.clone())),
        sentry_event_id: Set(event_id.clone()),
        level: Set(level),
        platform: Set(platform),
        title: Set(obs::redact_text(&title)),
        culprit: Set(culprit),
        exception_type: Set(if exc_type.is_empty() { None } else { Some(exc_type) }),
        exception_value: Set(if exc_value.is_empty() {
            None
        } else {
            Some(obs::redact_text(&exc_value))
        }),
        message: Set(if message.is_empty() { None } else { Some(obs::redact_text(&message)) }),
        stacktrace: Set(stacktrace),
        tags: Set(tags),
        received_at: Set(at),
    }
    .insert(&state.db)
    .await?;
    if let Err(e) =
        oxploy_jobs::observability::evaluate_error_rules(&state.db, settings, &group).await
    {
        warn!(error = %e, group_id = %group.id, "error alert rules not evaluated");
    }
    // AIX-003: automatic error-ingestion -> workflow trigger.
    let application_id = ["application_id", "applicationId"]
        .iter()
        .find_map(|key| row.tags.get(*key).and_then(Value::as_str));
    let trigger_event = serde_json::json!({
        "kind": "error_group",
        "error_group_id": group.id,
        "error_event_id": row.id,
        "sentry_event_id": row.sentry_event_id,
        "application_id": application_id,
        "title": row.title,
        "level": row.level,
        "platform": row.platform,
        "culprit": row.culprit,
        "exception_type": row.exception_type,
        "exception_value": row.exception_value,
        "message": row.message,
        "stacktrace": row.stacktrace,
    });
    crate::routers::ai_agents::trigger_error_workflows(state, &settings.project_id, trigger_event);
    Ok(row.sentry_event_id)
}

async fn insert_transaction_spans(
    state: &AppState,
    settings: &obs_settings::Model,
    tx: &Value,
) -> Result<(), ApiError> {
    let trace_id = tx
        .get("contexts")
        .and_then(|c| c.get("trace"))
        .and_then(|t| t.get("trace_id"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .replace('-', "");
    let start = tx.get("start_timestamp").and_then(Value::as_f64).unwrap_or(0.0);
    let service = tx.get("transaction").and_then(Value::as_str).map(str::to_owned);
    let mut spans = Vec::new();
    if let Some(ary) = tx.get("spans").and_then(Value::as_array) {
        for span in ary {
            let s_start = span.get("start_timestamp").and_then(Value::as_f64).unwrap_or(start);
            let s_end = span.get("timestamp").and_then(Value::as_f64).unwrap_or(s_start);
            spans.push(obs::SpanIn {
                trace_id: trace_id.clone(),
                span_id: span
                    .get("span_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .replace('-', ""),
                parent_span_id: span
                    .get("parent_span_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.replace('-', "")),
                name: span
                    .get("description")
                    .and_then(Value::as_str)
                    .or_else(|| span.get("op").and_then(Value::as_str))
                    .unwrap_or_default()
                    .to_owned(),
                kind: 0,
                start_unix_nano: (s_start * 1_000_000_000.0) as i64,
                end_unix_nano: (s_end * 1_000_000_000.0) as i64,
                attributes: Vec::new(),
                status_code: 0,
                service_name: service.clone(),
            });
        }
    }
    if !trace_id.is_empty() {
        let _ = insert_spans(state, settings, spans).await;
    }
    Ok(())
}

/// `POST /ingest/{sid}/envelope`: the Sentry envelope endpoint an
/// unmodified Sentry SDK posts to.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ingest/{sid}/envelope", operation_id = "observability_sentry_envelope", tag = "observability", params(("sid" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn sentry_envelope(
    State(state): State<AppState>,
    Path(sid): Path<String>,
    Query(query): Query<IngestQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let settings = authenticate_ingest(&state, &sid, &headers, query.key.as_deref()).await?;
    let settings = charge_budget(
        &state,
        &settings,
        u64::try_from(body.len()).unwrap_or(0),
        settings.error_tracking_enabled,
    )
    .await?;
    let text = String::from_utf8_lossy(&body);
    let mut lines = text.lines();
    let _header = lines.next();
    let mut last_id = new_id();
    let mut item_type: Option<String> = None;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        if parsed.get("type").is_some() && item_type.is_none() {
            item_type = parsed.get("type").and_then(Value::as_str).map(str::to_owned);
            continue;
        }
        match item_type.as_deref() {
            Some("event") => {
                last_id = process_sentry_event(&state, &settings, &parsed).await?;
            }
            Some("transaction") => {
                let _ = insert_transaction_spans(&state, &settings, &parsed).await;
                if let Some(id) = parsed.get("event_id").and_then(Value::as_str) {
                    last_id = id.replace('-', "");
                }
            }
            _ => {}
        }
        item_type = None;
    }
    Ok(Json(json!({ "id": last_id })))
}

/// `POST /ingest/{sid}/store`: the legacy Sentry store endpoint (one
/// JSON event).
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ingest/{sid}/store", operation_id = "observability_sentry_store", tag = "observability", params(("sid" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn sentry_store(
    State(state): State<AppState>,
    Path(sid): Path<String>,
    Query(query): Query<IngestQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let settings = authenticate_ingest(&state, &sid, &headers, query.key.as_deref()).await?;
    let settings = charge_budget(
        &state,
        &settings,
        u64::try_from(body.len()).unwrap_or(0),
        settings.error_tracking_enabled,
    )
    .await?;
    let event = json_body(&body)?;
    let id = process_sentry_event(&state, &settings, &event).await?;
    Ok(Json(json!({ "id": id })))
}

/// `POST /api/{sid}/envelope/`: the canonical Sentry envelope path an
/// unmodified SDK builds from a DSN (`http://key@host/api/v1/api/{sid}`).
/// Same handler, DSN-shaped route.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/api/{sid}/envelope/", operation_id = "observability_sentry_envelope_canonical", tag = "observability", params(("sid" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn sentry_envelope_canonical(
    State(state): State<AppState>,
    Path(sid): Path<String>,
    Query(query): Query<IngestQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    sentry_envelope(State(state), Path(sid), Query(query), headers, body).await
}

/// `POST /api/{sid}/store/`: the canonical Sentry store path from a DSN.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/api/{sid}/store/", operation_id = "observability_sentry_store_canonical", tag = "observability", params(("sid" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn sentry_store_canonical(
    State(state): State<AppState>,
    Path(sid): Path<String>,
    Query(query): Query<IngestQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    sentry_store(State(state), Path(sid), Query(query), headers, body).await
}

fn page_path_of(body: &Value) -> Option<String> {
    if let Some(path) = body.get("path").and_then(Value::as_str) {
        return Some(path.split(['?', '#']).next().unwrap_or(path).to_owned());
    }
    let url = body.get("url").and_then(Value::as_str)?;
    let after_host = url.split("://").nth(1).unwrap_or(url);
    let path = after_host.split_once('/').map_or("/", |(_, p)| p);
    Some(format!("/{path}").split(['?', '#']).next().unwrap_or("/").to_owned())
}

/// `POST /ingest/{sid}/analytics/collect`: one pageview, custom event or
/// performance entry from the script.
///
/// Cookieless: the visitor is a daily hash of address and agent.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ingest/{sid}/analytics/collect", operation_id = "observability_analytics_collect", tag = "observability", params(("sid" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn analytics_collect(
    ClientIp(client): ClientIp,
    State(state): State<AppState>,
    Path(sid): Path<String>,
    Query(query): Query<IngestQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let payload = json_body(&body)?;
    let body_key = payload.get("key").and_then(Value::as_str).map(str::to_owned);
    let settings =
        authenticate_ingest(&state, &sid, &headers, body_key.as_deref().or(query.key.as_deref()))
            .await?;
    let settings = charge_budget(
        &state,
        &settings,
        u64::try_from(body.len()).unwrap_or(0),
        settings.analytics_enabled,
    )
    .await?;
    let kind = payload.get("type").and_then(Value::as_str).unwrap_or("pageview").to_owned();
    let kind = match kind.as_str() {
        "pageview" | "custom" | "performance" | "event" => {
            if kind == "event" {
                "custom".to_owned()
            } else {
                kind
            }
        }
        _ => "custom".to_owned(),
    };
    let ua = headers.get("user-agent").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let ip = client.map_or_else(|| "unknown".to_owned(), |ip| ip.to_string());
    let day = now()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
        .chars()
        .take(10)
        .collect::<String>();
    let visitor = obs::visitor_hash(&ip, &ua, &day, &settings.id);
    let session_hash = payload
        .get("session_id")
        .or_else(|| payload.get("sessionId"))
        .and_then(Value::as_str)
        .map(|s| obs::sha256_hex(&format!("{}:{s}", settings.id)));
    let (browser, os_name, device) = obs::parse_user_agent(&ua);
    let referrer = payload.get("referrer").and_then(Value::as_str).unwrap_or_default();
    let utm = |key: &str| payload.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
    let metrics = match payload.get("metrics") {
        Some(Value::Object(obj)) => {
            let mut kept = serde_json::Map::new();
            for (k, v) in obj {
                if v.as_f64().is_some() {
                    kept.insert(k.clone(), v.clone());
                }
            }
            Value::Object(kept)
        }
        _ => json!({}),
    };
    analytics_event::ActiveModel {
        id: Set(new_id()),
        settings_id: Set(settings.id.clone()),
        project_id: Set(settings.project_id.clone()),
        kind: Set(kind),
        visitor_hash: Set(visitor),
        session_hash: Set(session_hash),
        ip_hash: Set(Some(obs::hash_ip(&ip, &settings.id))),
        page_path: Set(page_path_of(&payload)),
        page_url: Set(payload.get("url").and_then(Value::as_str).map(str::to_owned)),
        referrer_host: Set({
            let host = obs::referrer_host(referrer);
            if host.is_empty() { None } else { Some(host) }
        }),
        source: Set(obs::traffic_source(referrer, &utm("utm_source"), &utm("utm_medium"))),
        medium: Set({
            let m = utm("utm_medium");
            if m.is_empty() { None } else { Some(m) }
        }),
        campaign: Set({
            let c = utm("utm_campaign");
            if c.is_empty() { None } else { Some(c) }
        }),
        event_name: Set(payload
            .get("event_name")
            .or_else(|| payload.get("name"))
            .and_then(Value::as_str)
            .map(str::to_owned)),
        browser: Set(browser),
        os: Set(os_name),
        device: Set(device),
        is_bot: Set(obs::is_bot_user_agent(&ua)),
        metrics: Set(metrics),
        properties: Set(payload.get("properties").cloned().unwrap_or_else(|| json!({}))),
        created_at: Set(now()),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({ "ok": true })))
}

/// The analytics (and, where enabled, replay) script a site embeds.
const ANALYTICS_SCRIPT: &str = r#"(function(){try{
var cfg=window.__oxp||{};var base=cfg.base||"";var key=cfg.key||"";
function send(p){try{var b=JSON.stringify(Object.assign({key:key},p));
if(navigator.sendBeacon){navigator.sendBeacon(base+"/analytics/collect",new Blob([b],{type:"application/json"}));}
else{fetch(base+"/analytics/collect",{method:"POST",headers:{"Content-Type":"application/json"},body:b,keepalive:true}).catch(function(){});}}catch(e){}}
function page(){send({type:"pageview",url:location.href,path:location.pathname,referrer:document.referrer,title:document.title,
utm_source:new URLSearchParams(location.search).get("utm_source")||"",utm_medium:new URLSearchParams(location.search).get("utm_medium")||"",utm_campaign:new URLSearchParams(location.search).get("utm_campaign")||""});send({type:"performance",url:location.href,path:location.pathname,metrics:cwv()});}
function cwv(){var m={};try{var n=performance.getEntriesByType("navigation")[0];if(n){m.ttfb=n.responseStart;}var p=performance.getEntriesByType("paint");for(var i=0;i<p.length;i++){if(p[i].name==="first-contentful-paint")m.fcp=p[i].startTime;}
var l=performance.getEntriesByType("largest-contentful-paint");if(l.length)m.lcp=l[l.length-1].startTime;}catch(e){}return m;}
window.__oxpTrack=function(name,props){send({type:"custom",event_name:name,properties:props||{},url:location.href,path:location.pathname});};
if(document.readyState==="complete")page();else window.addEventListener("load",page);
var last=location.pathname;window.addEventListener("popstate",function(){if(location.pathname!==last){last=location.pathname;page();}});
var push=history.pushState;history.pushState=function(){push.apply(this,arguments);if(location.pathname!==last){last=location.pathname;page();}};
__REPLAY__
}catch(e){}})();
"#;

const REPLAY_SNIPPET: &str = r#"// Session replay: periodic DOM snapshots, masked server-side before storage.
(function(){try{
var key=cfg.key||"";var sid=cfg.sessionId||(sessionStorage.getItem("__oxp_sid")||function(){var s=String(Date.now())+Math.random();sessionStorage.setItem("__oxp_sid",s);return s;}());
var started=Date.now();var events=[];var timer=null;
function snap(){events.push({t:Date.now()-started,type:"snapshot",html:document.documentElement.outerHTML});}
snap();timer=setInterval(snap,3000);
new MutationObserver(function(){snap();}).observe(document.documentElement,{subtree:true,childList:true,attributes:true,characterData:true});
window.addEventListener("beforeunload",function(){clearInterval(timer);
try{var b=JSON.stringify({key:key,session_id:sid,events:events.slice(-200)});
if(navigator.sendBeacon)navigator.sendBeacon(base+"/replay",new Blob([b],{type:"application/json"}));}catch(e){}});
}catch(e){}})();"#;

/// `GET /ingest/{sid}/analytics.js?key=…`: the embeddable script.
///
/// Pageviews, Core Web Vitals, `window.__oxpTrack`, and (where the
/// project turned replay on) a snapshot recorder. The key rides in the
/// page because a public script's key is public by design; it can only
/// write to this project, and every write is budgeted.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/ingest/{sid}/analytics.js", operation_id = "observability_analytics_script", tag = "observability", params(("sid" = String, Path)), responses((status = 200, body = Object)))]
pub async fn analytics_script(
    State(state): State<AppState>,
    Path(sid): Path<String>,
    Query(query): Query<IngestQuery>,
    headers: HeaderMap,
) -> Result<axum::response::Response, ApiError> {
    let settings = authenticate_ingest(&state, &sid, &headers, query.key.as_deref()).await?;
    if !settings.enabled || !settings.analytics_enabled {
        return Err(ApiError::Forbidden(
            "web analytics is not enabled for this project".to_owned(),
        ));
    }
    let replay = if settings.replay_enabled { REPLAY_SNIPPET } else { "" };
    let script = ANALYTICS_SCRIPT.replace("__REPLAY__", replay).replace(
        "var cfg=window.__oxp||{};",
        &format!(
            "var cfg={{\"key\":\"{}\",\"base\":\"/api/v1/ingest/{}\"}};",
            query.key.clone().unwrap_or_default(),
            sid
        ),
    );
    Ok(([(axum::http::header::CONTENT_TYPE, "application/javascript; charset=utf-8")], script)
        .into_response())
}

/// `POST /ingest/{sid}/replay`: one segment of masked-at-ingest replay
/// events. Capped in bytes and events; retention deletes old sessions.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ingest/{sid}/replay", operation_id = "observability_replay_ingest", tag = "observability", params(("sid" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn replay_ingest(
    State(state): State<AppState>,
    Path(sid): Path<String>,
    Query(query): Query<IngestQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    if body.len() > 1_000_000 {
        return Err(ApiError::PayloadTooLarge("one replay segment is at most 1 MiB".to_owned()));
    }
    let settings = authenticate_ingest(&state, &sid, &headers, query.key.as_deref()).await?;
    let settings = charge_budget(
        &state,
        &settings,
        u64::try_from(body.len()).unwrap_or(0),
        settings.replay_enabled,
    )
    .await?;
    let payload = json_body(&body)?;
    let session_raw = payload
        .get("session_id")
        .or_else(|| payload.get("sessionId"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if session_raw.is_empty() {
        return Err(ApiError::BadRequest("session_id is required".to_owned()));
    }
    let mut events = payload
        .get("events")
        .or_else(|| payload.get("segments"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    if let Some(arr) = events.as_array_mut() {
        arr.truncate(1000);
    }
    if settings.mask_replay {
        obs::mask_replay_events(&mut events);
    }
    let count = i32::try_from(events.as_array().map_or(0, Vec::len)).unwrap_or(i32::MAX);
    let size =
        i64::try_from(serde_json::to_vec(&events).map_or(0, |v| v.len())).unwrap_or(i64::MAX);
    let session_key = obs::sha256_hex(&format!("{}:{session_raw}", settings.id));
    let at = now();
    let row = session_replay::ActiveModel {
        id: Set(new_id()),
        settings_id: Set(settings.id.clone()),
        project_id: Set(settings.project_id.clone()),
        session_key: Set(session_key.clone()),
        visitor_hash: Set(None),
        events: Set(events),
        event_count: Set(count),
        size_bytes: Set(size),
        started_at: Set(Some(at)),
        created_at: Set(at),
        updated_at: Set(at),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({ "id": row.id, "session_id": session_key, "stored_events": count })))
}

fn severity_number(text: &str) -> i32 {
    match text.to_ascii_uppercase().as_str() {
        "TRACE" | "DEBUG" => 5,
        "INFO" | "INFORMATION" | "NOTICE" => 9,
        "WARN" | "WARNING" => 13,
        "ERROR" | "ERR" => 17,
        "FATAL" | "CRIT" | "CRITICAL" => 21,
        _ => 0,
    }
}

/// `POST /ingest/{sid}/logs`: agent log lines (the Fluent Bit / agent
/// push shape), redacted at ingest and kept for central search.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ingest/{sid}/logs", operation_id = "observability_agent_logs", tag = "observability", params(("sid" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn agent_logs(
    State(state): State<AppState>,
    Path(sid): Path<String>,
    Query(query): Query<IngestQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let settings = authenticate_ingest(&state, &sid, &headers, query.key.as_deref()).await?;
    let settings = charge_budget(
        &state,
        &settings,
        u64::try_from(body.len()).unwrap_or(0),
        settings.log_search_enabled || settings.otel_enabled,
    )
    .await?;
    let payload = json_body(&body)?;
    let entries: Vec<Value> = match &payload {
        Value::Array(arr) => arr.clone(),
        Value::Object(_) => payload
            .get("logs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_else(|| vec![payload.clone()]),
        _ => Vec::new(),
    };
    let mut logs = Vec::new();
    for entry in &entries {
        let text = entry
            .get("body")
            .or_else(|| entry.get("message"))
            .or_else(|| entry.get("text"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let severity_text = entry
            .get("severity_text")
            .or_else(|| entry.get("severity"))
            .or_else(|| entry.get("level"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let mut attributes = entry.get("attributes").cloned().unwrap_or_else(|| json!({}));
        if !attributes.is_object() {
            attributes = json!({});
        }
        logs.push(obs::LogIn {
            timestamp_unix_nano: nano_of(
                entry
                    .get("timestamp_unix_nano")
                    .or_else(|| entry.get("timestamp"))
                    .or_else(|| entry.get("time")),
            ),
            severity_number: entry
                .get("severity_number")
                .and_then(Value::as_i64)
                .unwrap_or_else(|| i64::from(severity_number(&severity_text)))
                as i32,
            severity_text,
            body: text,
            attributes: Vec::new(),
            trace_id: None,
            span_id: None,
            service_name: entry
                .get("service_name")
                .or_else(|| entry.get("service"))
                .and_then(Value::as_str)
                .map(str::to_owned),
        });
        // Attributes ride along on the stored JSON, not the typed vec.
        if let Some(last) = logs.last_mut()
            && let Some(obj) = attributes.as_object()
        {
            last.attributes = obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        }
    }
    let stored = insert_logs(&state, &settings, logs).await?;
    Ok(Json(json!({ "stored": stored })))
}

/// `POST /ingest/{sid}/request-logs`: proxy request lines pushed by the
/// proxy/agent, normalised to routes for the request report.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ingest/{sid}/request-logs", operation_id = "observability_request_logs_ingest", tag = "observability", params(("sid" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn request_logs_ingest(
    State(state): State<AppState>,
    Path(sid): Path<String>,
    Query(query): Query<IngestQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let settings = authenticate_ingest(&state, &sid, &headers, query.key.as_deref()).await?;
    let settings = charge_budget(
        &state,
        &settings,
        u64::try_from(body.len()).unwrap_or(0),
        settings.log_search_enabled || settings.otel_enabled,
    )
    .await?;
    let payload = json_body(&body)?;
    let entries: Vec<Value> = payload
        .get("entries")
        .or_else(|| payload.get("requests"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| match &payload {
            Value::Array(arr) => arr.clone(),
            _ => Vec::new(),
        });
    let at = now();
    let mut models = Vec::new();
    for entry in &entries {
        let path = entry
            .get("path")
            .or_else(|| entry.get("url"))
            .and_then(Value::as_str)
            .unwrap_or("/")
            .to_owned();
        let route = entry
            .get("route")
            .and_then(Value::as_str)
            .map_or_else(|| obs::normalize_route(&path), str::to_owned);
        let ip_hash = entry
            .get("ip")
            .or_else(|| entry.get("client_ip"))
            .and_then(Value::as_str)
            .map(|ip| obs::hash_ip(ip, &settings.id));
        models.push(obs_request_log::ActiveModel {
            id: Set(new_id()),
            settings_id: Set(settings.id.clone()),
            project_id: Set(settings.project_id.clone()),
            server_id: Set(entry.get("server_id").and_then(Value::as_str).map(str::to_owned)),
            service_name: Set(entry
                .get("service_name")
                .or_else(|| entry.get("service"))
                .and_then(Value::as_str)
                .map(str::to_owned)),
            method: Set(entry
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("GET")
                .to_ascii_uppercase()),
            route: Set(route),
            path: Set(path),
            status_code: Set(entry
                .get("status_code")
                .or_else(|| entry.get("status"))
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32),
            latency_ms: Set(entry
                .get("latency_ms")
                .or_else(|| entry.get("duration_ms"))
                .or_else(|| entry.get("latency"))
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32),
            ip_hash: Set(ip_hash),
            request_at: Set(entry
                .get("timestamp")
                .and_then(Value::as_i64)
                .map(|sec| OffsetDateTime::from_unix_timestamp(sec).unwrap_or(at))),
            created_at: Set(at),
        });
    }
    let count = models.len() as u64;
    for chunk in models.chunks(500) {
        obs_request_log::Entity::insert_many(chunk.iter().cloned()).exec(&state.db).await?;
    }
    Ok(Json(json!({ "stored": count })))
}

/// `POST /ingest/{sid}/cron/{slug}`: a cron job's check-in.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ingest/{sid}/cron/{slug}", operation_id = "observability_cron_checkin", tag = "observability", params(("sid" = String, Path), ("slug" = String, Path)), responses((status = 200, body = Object)))]
pub async fn cron_checkin(
    State(state): State<AppState>,
    Path((sid, slug)): Path<(String, String)>,
    Query(query): Query<IngestQuery>,
    headers: HeaderMap,
) -> Result<Json<Value>, ApiError> {
    let settings = authenticate_ingest(&state, &sid, &headers, query.key.as_deref()).await?;
    let _ = charge_budget(&state, &settings, 64, true).await?;
    let row = cron_monitor::Entity::find()
        .filter(cron_monitor::Column::SettingsId.eq(settings.id.clone()))
        .filter(cron_monitor::Column::Slug.eq(slug.clone()))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("cron monitor not found".to_owned()))?;
    if !row.enabled {
        return Err(ApiError::Forbidden("cron monitor is disabled".to_owned()));
    }
    let at = now();
    let mut active: cron_monitor::ActiveModel = row.clone().into();
    active.last_checkin_at = Set(Some(at));
    active.last_status = Set("ok".to_owned());
    active.updated_at = Set(at);
    active.update(&state.db).await?;
    let _ =
        oxploy_jobs::observability::resolve_alarm(&state.db, &settings.id, "cron", &row.id).await;
    Ok(Json(json!({
        "ok": true, "slug": slug,
        "last_checkin_at": at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
    })))
}

fn hmac_hex(secret: &str, data: &[u8]) -> Option<String> {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).ok()?;
    mac.update(data);
    Some(hex::encode(mac.finalize().into_bytes()))
}

fn verify_stripe(secret: &str, signature_header: &str, body: &[u8]) -> bool {
    let mut timestamp: Option<&str> = None;
    let mut signatures: Vec<&str> = Vec::new();
    for part in signature_header.split(',') {
        let part = part.trim();
        if let Some(t) = part.strip_prefix("t=") {
            timestamp = Some(t);
        } else if let Some(v) = part.strip_prefix("v1=") {
            signatures.push(v);
        }
    }
    let Some(t) = timestamp else { return false };
    let Ok(t_secs) = t.parse::<i64>() else { return false };
    if (now().unix_timestamp() - t_secs).abs() > 300 {
        return false;
    }
    let signed = format!("{t}.{}", String::from_utf8_lossy(body));
    let Some(expected) = hmac_hex(secret, signed.as_bytes()) else { return false };
    signatures.iter().any(|s| *s == expected)
}

fn verify_generic(secret: &str, signature_header: &str, body: &[u8]) -> bool {
    // Bare hex HMAC of the body, or Paddle's `ts=…;h1=…` over `ts:body`.
    if signature_header.contains("h1=") {
        return verify_paddle(secret, signature_header, body);
    }
    hmac_hex(secret, body)
        .is_some_and(|expected| signature_header.trim().eq_ignore_ascii_case(&expected))
}

fn verify_paddle(secret: &str, signature_header: &str, body: &[u8]) -> bool {
    let mut ts: Option<String> = None;
    let mut h1: Option<String> = None;
    for part in signature_header.split(';') {
        let part = part.trim();
        if let Some(v) = part.strip_prefix("ts=") {
            ts = Some(v.to_owned());
        } else if let Some(v) = part.strip_prefix("h1=") {
            h1 = Some(v.to_owned());
        }
    }
    let (Some(ts), Some(h1)) = (ts, h1) else { return false };
    let signed = format!("{ts}:{}", String::from_utf8_lossy(body));
    hmac_hex(secret, signed.as_bytes()).is_some_and(|expected| expected.eq_ignore_ascii_case(&h1))
}

fn amount_of(obj: &Value) -> i64 {
    let num = |key: &str| obj.get(key).and_then(Value::as_i64);
    num("amount_received")
        .or_else(|| num("amount_total"))
        .or_else(|| num("amount_cents"))
        .or_else(|| num("total_cents"))
        .or_else(|| num("amount"))
        .unwrap_or(0)
}

/// `POST /ingest/{sid}/revenue/{provider}`: a payment-provider webhook.
///
/// The signature is the credential (Stripe `t=…,v1=…`, Paddle
/// `ts=…;h1=…`, or a bare hex HMAC for generic senders), a bad one gets
/// 401, and a replayed provider event id is counted once. Only
/// whitelisted fields are stored: no card data ever reaches the table.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ingest/{sid}/revenue/{provider}", operation_id = "observability_revenue_webhook", tag = "observability", params(("sid" = String, Path), ("provider" = String, Path)), request_body = Object, responses((status = 200, body = Object)))]
pub async fn revenue_webhook(
    State(state): State<AppState>,
    Path((sid, provider)): Path<(String, String)>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let settings = obs_settings::Entity::find_by_id(sid.clone())
        .one(&state.db)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    if !settings.enabled || !settings.revenue_enabled {
        return Err(ApiError::Forbidden(
            "revenue tracking is not enabled for this project".to_owned(),
        ));
    }
    let sealed = settings
        .revenue_secret_hash
        .clone()
        .ok_or_else(|| ApiError::Forbidden("no revenue webhook secret is set".to_owned()))?;
    let secret = crate::crypto::decrypt_value(state.encryption_key.as_deref(), &sealed)
        .map_err(|_| ApiError::Internal("webhook secret could not be read".to_owned()))?;
    let header =
        |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let valid = match provider.as_str() {
        "stripe" => verify_stripe(&secret, &header("stripe-signature"), &body),
        "paddle" => verify_paddle(&secret, &header("paddle-signature"), &body),
        _ => verify_generic(
            &secret,
            &{
                let sig = header("x-revenue-signature");
                if sig.is_empty() { header("x-signature") } else { sig }
            },
            &body,
        ),
    };
    if !valid {
        return Err(ApiError::Unauthorized);
    }
    let payload = json_body(&body)?;
    let (event_id, kind, amount, currency, customer, occurred) = parse_revenue(&provider, &payload);
    if event_id.is_empty() {
        return Err(ApiError::BadRequest("provider event id is required".to_owned()));
    }
    let _charged =
        charge_budget(&state, &settings, u64::try_from(body.len()).unwrap_or(0), true).await?;
    if let Some(existing) = revenue_event::Entity::find()
        .filter(revenue_event::Column::SettingsId.eq(sid.clone()))
        .filter(revenue_event::Column::Provider.eq(provider.clone()))
        .filter(revenue_event::Column::ProviderEventId.eq(event_id.clone()))
        .one(&state.db)
        .await?
    {
        return Ok(Json(json!({ "counted": false, "duplicate": true, "id": existing.id })));
    }
    let at = now();
    let row = revenue_event::ActiveModel {
        id: Set(new_id()),
        settings_id: Set(sid.clone()),
        project_id: Set(settings.project_id.clone()),
        provider: Set(provider.clone()),
        provider_event_id: Set(event_id.clone()),
        kind: Set(kind.clone()),
        amount_cents: Set(amount),
        currency: Set(currency.clone()),
        customer_ref: Set(customer.map(|c| obs::sha256_hex(&c))),
        occurred_at: Set(occurred),
        received_at: Set(at),
        payload: Set(json!({
            "provider_event_id": event_id, "kind": kind,
            "amount_cents": amount, "currency": currency,
        })),
    }
    .insert(&state.db)
    .await?;
    Ok(Json(json!({ "counted": true, "id": row.id })))
}

fn parse_revenue(
    provider: &str,
    payload: &Value,
) -> (String, String, i64, String, Option<String>, OffsetDateTime) {
    let at = now();
    if provider == "stripe" {
        let event_id = payload.get("id").and_then(Value::as_str).unwrap_or_default().to_owned();
        let typ = payload.get("type").and_then(Value::as_str).unwrap_or_default().to_owned();
        let obj =
            payload.get("data").and_then(|d| d.get("object")).cloned().unwrap_or_else(|| json!({}));
        let mut amount = amount_of(&obj);
        let kind = if typ.contains("refund")
            || obj.get("refunded").and_then(Value::as_bool).unwrap_or(false)
        {
            amount = -amount.abs();
            "refund".to_owned()
        } else if typ.contains("subscription") {
            "subscription".to_owned()
        } else {
            "payment".to_owned()
        };
        let currency =
            obj.get("currency").and_then(Value::as_str).unwrap_or("usd").to_ascii_lowercase();
        let customer = obj.get("customer").and_then(Value::as_str).map(str::to_owned);
        let occurred = payload
            .get("created")
            .and_then(Value::as_i64)
            .and_then(|sec| OffsetDateTime::from_unix_timestamp(sec).ok())
            .unwrap_or(at);
        return (event_id, kind, amount, currency, customer, occurred);
    }
    if provider == "paddle" {
        let event_id =
            payload.get("event_id").and_then(Value::as_str).unwrap_or_default().to_owned();
        let data = payload.get("data").cloned().unwrap_or_else(|| json!({}));
        let currency =
            data.get("currency_code").and_then(Value::as_str).unwrap_or("usd").to_ascii_lowercase();
        let customer = data.get("customer_id").and_then(Value::as_str).map(str::to_owned);
        return (event_id, "payment".to_owned(), amount_of(&data), currency, customer, at);
    }
    let event_id = payload
        .get("event_id")
        .or_else(|| payload.get("id"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let kind = payload
        .get("kind")
        .or_else(|| payload.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("payment")
        .to_owned();
    let currency =
        payload.get("currency").and_then(Value::as_str).unwrap_or("usd").to_ascii_lowercase();
    let customer = payload.get("customer").and_then(Value::as_str).map(str::to_owned);
    let occurred = payload
        .get("occurred_at")
        .and_then(Value::as_i64)
        .and_then(|sec| OffsetDateTime::from_unix_timestamp(sec).ok())
        .unwrap_or(at);
    (event_id, kind, amount_of(payload), currency, customer, occurred)
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn render_status_page(value: &Value, accept: &str) -> axum::response::Response {
    if accept.contains("text/html") {
        let title = html_escape(value.get("title").and_then(Value::as_str).unwrap_or("Status"));
        let overall =
            html_escape(value.get("overall_status").and_then(Value::as_str).unwrap_or("unknown"));
        let mut monitors_html = String::new();
        if let Some(monitors) = value.get("monitors").and_then(Value::as_array) {
            for m in monitors {
                let name = html_escape(m.get("name").and_then(Value::as_str).unwrap_or_default());
                let st = html_escape(m.get("status").and_then(Value::as_str).unwrap_or("unknown"));
                let _ = write!(monitors_html, "<li>{name}: {st}</li>");
            }
        }
        let html = format!(
            "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>{title}</title></head><body><h1>{title}</h1><p>Overall: {overall}</p><ul>{monitors_html}</ul></body></html>"
        );
        return Html(html).into_response();
    }
    Json(value.clone()).into_response()
}

/// A published status page whose custom domain is `host`, if any.
pub(crate) async fn published_status_page_by_domain(
    state: &AppState,
    host: &str,
) -> Result<Option<status_page::Model>, ApiError> {
    let host = oxploy_domain::managed_dns::normalize_host(host);
    if host.is_empty() {
        return Ok(None);
    }
    Ok(status_page::Entity::find()
        .filter(status_page::Column::Domain.eq(host))
        .filter(status_page::Column::Published.eq(true))
        .one(&state.db)
        .await?)
}

/// Serve the public status page for a custom domain host, when one is published there.
pub(crate) async fn public_status_for_host(
    state: &AppState,
    host: &str,
    accept: &str,
) -> Result<Option<axum::response::Response>, ApiError> {
    let Some(page) = published_status_page_by_domain(state, host).await? else {
        return Ok(None);
    };
    let value = public_status_value(state, &page).await?;
    Ok(Some(render_status_page(&value, accept)))
}

/// `GET /status/{slug}`: the public status page. No login; an
/// unpublished (or unknown) page is a 404 and exposes nothing.
#[instrument(skip_all)]
#[utoipa::path(get, path = "/status/{slug}", operation_id = "observability_public_status", tag = "observability", params(("slug" = String, Path)), responses((status = 200, body = Object)))]
pub async fn public_status(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
) -> Result<axum::response::Response, ApiError> {
    let page = status_page::Entity::find()
        .filter(status_page::Column::Slug.eq(slug.clone()))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("status page not found".to_owned()))?;
    if !page.published {
        return Err(ApiError::NotFound("status page not found".to_owned()));
    }
    let value = public_status_value(&state, &page).await?;
    let accept = headers.get("accept").and_then(|v| v.to_str().ok()).unwrap_or_default();
    Ok(render_status_page(&value, accept))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stripe_signature_verification() {
        let secret = "whsec_test";
        let body = br#"{\"id\":\"evt_1\"}"#;
        let t = now().unix_timestamp();
        let signed = format!("{t}.{}", String::from_utf8_lossy(body));
        let sig = hmac_hex(secret, signed.as_bytes()).unwrap_or_default();
        let header = format!("t={t},v1={sig}");
        assert!(verify_stripe(secret, &header, body));
        assert!(!verify_stripe(secret, &header, br#"{"id":"evt_2"}"#));
        assert!(!verify_stripe("other", &header, body));
        let stale = format!("t={},v1={}", t - 10_000, sig);
        assert!(!verify_stripe(secret, &stale, body));
    }

    #[test]
    fn generic_signature_and_revenue_parse() {
        let secret = "s3cr3t";
        let body = br#"{"event_id":"e1","amount_cents":2500,"currency":"EUR"}"#;
        assert!(verify_generic(secret, &hmac_hex(secret, body).unwrap_or_default(), body));
        assert!(!verify_generic(secret, "00", body));
        let payload: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let (id, kind, amount, currency, _, _) = parse_revenue("generic", &payload);
        assert_eq!(id, "e1");
        assert_eq!(kind, "payment");
        assert_eq!(amount, 2500);
        assert_eq!(currency, "eur");
    }

    #[test]
    fn envelope_lines_parse_like_an_sdk_sends() {
        // The handler reads the same shape: header line, item header, payload.
        let text = "{\"sent_at\":\"2026-12-16T00:00:00Z\"}\n{\"type\":\"event\",\"length\":10}\n{\"event_id\":\"abc\"}\n";
        let mut lines = text.lines();
        assert!(lines.next().is_some());
        let header: Value =
            serde_json::from_str(lines.next().unwrap_or_default()).unwrap_or(Value::Null);
        assert_eq!(header["type"], json!("event"));
    }
}
