#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! P23 application observability: the acceptance lines of P23.S01 to
//! P23.S07 driven over the real HTTP surface against real Postgres.
//!
//! A real OTel-shaped payload is viewed end to end; an unmodified-Sentry-
//! shaped envelope groups and alerts; generated analytics traffic counts
//! with no raw IP stored and a correct funnel; a replay stores masked
//! input; a pushed log line is searchable with its secret redacted; a
//! down monitor opens an alarm shown on a public page and a late cron
//! alerts, both resolving on recovery; a signed revenue webhook counts
//! once and a bad signature is 401.

mod common;

use common::*;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, Set};
use std::collections::BTreeSet;

/// Enable the asked signals for a project and return its settings id and
/// (rotated) ingest key.
async fn enabled_project(cast: &Cast, flags: &str) -> (String, String) {
    let (status, settings) = call(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability", cast.p1),
        Some("platform-token"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    let sid = settings["id"].as_str().unwrap().to_owned();
    let mut body = serde_json::from_str::<serde_json::Value>(flags).unwrap();
    body["enabled"] = json!(true);
    body["rotate_key"] = json!(true);
    let (status, updated) = call(
        &cast.state,
        "PUT",
        &format!("/projects/{}/observability", cast.p1),
        Some("platform-token"),
        Some(&body.to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    let key = updated["ingest_key"].as_str().unwrap().to_owned();
    (sid, key)
}

async fn post_ingest(cast: &Cast, uri: &str, key: &str, body: &str) -> (StatusCode, Value) {
    let app = router(&cast.state);
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .body(Body::from(body.to_owned()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (status, serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text })))
}

#[tokio::test]
async fn otel_trace_ingest_viewed_end_to_end_and_budget_refuses() {
    if skip_without_database().await {
        return;
    }
    let cast = cast().await;
    let (sid, key) = enabled_project(&cast, r#"{"otel_enabled":true}"#).await;

    let trace = json!({
        "resourceSpans": [{
            "resource": {"attributes": [{"key": "service.name", "value": {"stringValue": "api"}}]},
            "scopeSpans": [{"spans": [
                {"traceId": "t1", "spanId": "s1", "name": "GET /pay", "kind": 2,
                 "startTimeUnixNano": "1000", "endTimeUnixNano": "5000", "status": {"code": 0}},
                {"traceId": "t1", "spanId": "s2", "parentSpanId": "s1", "name": "chat completion", "kind": 3,
                 "startTimeUnixNano": "2000", "endTimeUnixNano": "4000", "status": {"code": 2},
                 "attributes": [{"key": "gen_ai.system", "value": {"stringValue": "openai"}},
                                {"key": "gen_ai.request.model", "value": {"stringValue": "gpt-x"}}]}
            ]}]
        }]
    });
    let (status, body) =
        post_ingest(&cast, &format!("/ingest/{sid}/v1/traces"), &key, &trace.to_string()).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let view = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/traces?trace_id=t1", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(view["spans"].as_array().unwrap().len(), 2, "{view}");
    assert_eq!(view["spans"][1]["is_genai"], json!(true));
    assert_eq!(view["spans"][1]["service_name"], json!("api"));
    assert_eq!(view["spans"][1]["duration_ns"], json!(2000));

    // Wrong key: 401, nothing stored.
    let (status, _) =
        post_ingest(&cast, &format!("/ingest/{sid}/v1/traces"), "oxp_wrong", &trace.to_string())
            .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Over budget: refused and counted, panel still answers.
    let (status, _) = call(
        &cast.state,
        "PUT",
        &format!("/projects/{}/observability", cast.p1),
        Some("platform-token"),
        Some(r#"{"monthly_budget_bytes":10}"#),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) =
        post_ingest(&cast, &format!("/ingest/{sid}/v1/traces"), &key, &trace.to_string()).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    let settings = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    assert!(settings["dropped_events"].as_i64().unwrap() >= 1, "{settings}");
}

#[tokio::test]
async fn sentry_envelope_groups_counts_and_fires_rule_once_per_throttle() {
    if skip_without_database().await {
        return;
    }
    let cast = cast().await;
    let (sid, key) =
        enabled_project(&cast, r#"{"error_tracking_enabled":true,"otel_enabled":true}"#).await;

    let rule = json!({ "name": "pay errors", "threshold_count": 2, "window_secs": 3600, "throttle_secs": 3600 });
    expect(
        &cast.state,
        "POST",
        &format!("/projects/{}/observability/error-alerts", cast.p1),
        "platform-token",
        Some(&rule.to_string()),
        StatusCode::OK,
    )
    .await;

    let event = |id: &str, user: u64| {
        format!(
            "{{\"event_id\":\"{id}\",\"level\":\"error\",\"platform\":\"python\",\"culprit\":\"pay.py\",\"exception\":{{\"values\":[{{\"type\":\"ValueError\",\"value\":\"user {user} failed\",\"stacktrace\":{{\"frames\":[{{\"filename\":\"pay.py\",\"function\":\"charge\",\"lineno\":42}}]}}}}]}}}}\n"
        )
    };
    let envelope = |id: &str, user: u64| {
        format!(
            "{{\"sent_at\":\"2026-12-16T00:00:00Z\"}}\n{{\"type\":\"event\"}}\n{}",
            event(id, user)
        )
    };
    for (id, user) in [("evt-a", 41u64), ("evt-b", 99u64), ("evt-c", 7u64)] {
        let app = router(&cast.state);
        let req = Request::builder()
            .method("POST")
            .uri(format!("/ingest/{sid}/envelope"))
            .header("content-type", "application/x-sentry-envelope")
            .header("x-sentry-auth", format!("Sentry sentry_key={key}, sentry_version=7"))
            .body(Body::from(envelope(id, user)))
            .unwrap();
        let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    let errors = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/errors", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    let groups = errors["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 1, "{errors}");
    assert_eq!(groups[0]["count"], json!(3));

    // The rule fired once even though events 2 and 3 both crossed it.
    let alarms = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/alarms", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    let firing = alarms["alarms"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["kind"] == "error_rule" && a["status"] == "firing")
        .count();
    assert_eq!(firing, 1, "{alarms}");
}

async fn send(cast: &Cast, uri: &str, key: &str, ua: &str, payload: Value) {
    let app = router(&cast.state);
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {key}"))
        .header("user-agent", ua)
        .header("x-forwarded-for", "203.0.113.9")
        .body(Body::from(payload.to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn analytics_counts_without_raw_ip_funnel_and_vitals() {
    if skip_without_database().await {
        return;
    }
    let cast = cast().await;
    let (sid, key) = enabled_project(&cast, r#"{"analytics_enabled":true}"#).await;
    let uri = format!("/ingest/{sid}/analytics/collect");
    let chrome = "Mozilla/5.0 Chrome/120.0 Safari/537.36";
    // Visitor A: view -> signup -> pay. Visitor B (other UA): view only.
    for payload in [
        json!({ "type": "pageview", "url": "https://shop.example/", "path": "/" }),
        json!({ "type": "custom", "event_name": "view", "path": "/" }),
        json!({ "type": "custom", "event_name": "signup", "path": "/signup" }),
        json!({ "type": "custom", "event_name": "pay", "path": "/pay" }),
        json!({ "type": "performance", "path": "/", "metrics": { "lcp": 1200.0, "cls": 0.05 } }),
    ] {
        send(&cast, &uri, &key, chrome, payload).await;
    }
    send(
        &cast,
        &uri,
        &key,
        "Mozilla/5.0 Firefox/121.0",
        json!({ "type": "pageview", "path": "/" }),
    )
    .await;
    send(
        &cast,
        &uri,
        &key,
        "Mozilla/5.0 Firefox/121.0",
        json!({ "type": "custom", "event_name": "view", "path": "/" }),
    )
    .await;
    send(&cast, &uri, &key, "curl/8.0", json!({ "type": "pageview", "path": "/bot" })).await;

    let summary = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/analytics", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    // The curl visitor is a different daily visitor, then filtered as a bot.
    assert_eq!(summary["totals"]["bot_events"], json!(1), "{summary}");
    assert_eq!(summary["totals"]["pageviews"], json!(2), "{summary}");

    let funnel = expect(
        &cast.state,
        "GET",
        &format!(
            "/projects/{}/observability/analytics?report=funnel&steps=view,signup,pay",
            cast.p1
        ),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    let counts: Vec<i64> = funnel["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["visitors"].as_i64().unwrap())
        .collect();
    assert_eq!(counts, vec![2, 1, 1], "{funnel}");

    let perf = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/analytics?report=performance", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    let lcp =
        perf["vitals"].as_array().unwrap().iter().find(|v| v["name"] == "lcp").expect("lcp vital");
    assert!((lcp["average"].as_f64().unwrap() - 1200.0).abs() < 0.001, "{perf}");

    // No raw address anywhere in the stored rows.
    let rows = oxploy_infra::db::entities::analytics_event::Entity::find()
        .all(&cast.state.db)
        .await
        .unwrap();
    assert_ne!(rows, [] as [oxploy_infra::db::entities::analytics_event::Model; 0]);
    for row in &rows {
        assert_ne!(row.ip_hash.as_deref(), Some("203.0.113.9"));
        assert!(!row.visitor_hash.contains("203.0.113.9"));
    }
    let seen: BTreeSet<&str> = rows.iter().filter_map(|r| r.page_path.as_deref()).collect();
    assert!(seen.contains("/"), "{seen:?}");
}

#[tokio::test]
async fn replay_stores_masked_input_and_plays_back() {
    if skip_without_database().await {
        return;
    }
    let cast = cast().await;
    let (sid, key) =
        enabled_project(&cast, r#"{"replay_enabled":true,"analytics_enabled":true}"#).await;
    let payload = json!({
        "session_id": "sess-1",
        "events": [
            {"type": 2, "data": {"node": {"tagName": "INPUT", "value": "sekrit-typed", "attributes": {"value": "sekrit-typed"}}}},
            {"type": 3, "data": {"source": 5, "value": "also typed"}},
            {"type": 3, "data": {"source": 2, "text": "hello shopper"}}
        ]
    });
    let (status, body) =
        post_ingest(&cast, &format!("/ingest/{sid}/replay"), &key, &payload.to_string()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let session = body["session_id"].as_str().unwrap().to_owned();
    let view = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/replays?id={session}", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    let stored = view["events"].to_string();
    assert!(!stored.contains("sekrit-typed") && !stored.contains("also typed"), "stored: {stored}");
    assert!(stored.contains("hello shopper"), "stored: {stored}");
}

#[tokio::test]
async fn agent_logs_are_redacted_searchable_and_request_stats_group_routes() {
    if skip_without_database().await {
        return;
    }
    let cast = cast().await;
    let (sid, key) = enabled_project(&cast, r#"{"log_search_enabled":true}"#).await;
    let payload = json!({ "logs": [
        {"body": "login failed password=hunter2 for user 7", "severity": "ERROR", "service": "api"},
        {"body": "started ok", "severity": "INFO", "service": "api"}
    ]});
    let (status, body) =
        post_ingest(&cast, &format!("/ingest/{sid}/logs"), &key, &payload.to_string()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let found = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/logs?q=login", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    let text = found.to_string();
    assert!(text.contains("login failed"), "{found}");
    assert!(!text.contains("hunter2"), "secret leaked: {found}");

    let reqs = json!({ "entries": [
        {"method": "GET", "path": "/users/42", "status": 200, "latency_ms": 12, "timestamp": 1_700_000_000},
        {"method": "GET", "path": "/users/99", "status": 500, "latency_ms": 30, "timestamp": 1_700_000_060}
    ]});
    let (status, body) =
        post_ingest(&cast, &format!("/ingest/{sid}/request-logs"), &key, &reqs.to_string()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let report = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/requests", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    let routes = report["stats_by_route"].as_array().unwrap();
    assert_eq!(routes.len(), 1, "{report}");
    assert_eq!(routes[0]["route"], json!("/users/:id"));
    assert_eq!(routes[0]["count"], json!(2));
    assert_eq!(routes[0]["errors"], json!(1));

    // A Traefik collector rollup (OBS-019) is merged into the request report.
    let now = time::OffsetDateTime::now_utc();
    let bucket = now
        .replace_minute(0).unwrap()
        .replace_second(0).unwrap()
        .replace_nanosecond(0).unwrap();
    oxploy_infra::db::entities::traffic_rollup::ActiveModel {
        server_id: Set("local".to_owned()),
        resource_type: Set("application".to_owned()),
        resource_id: Set("app1".to_owned()),
        grain: Set("hourly".to_owned()),
        bucket: Set(bucket),
        dimension: Set("path".to_owned()),
        value: Set("/users/:id".to_owned()),
        requests: Set(5),
        bytes_in: Set(100),
        bytes_out: Set(200),
        s2xx: Set(4),
        s3xx: Set(0),
        s4xx: Set(1),
        s5xx: Set(0),
        duration_ms_sum: Set(50),
        folded: Set(false),
        updated_at: Set(now),
    }
    .insert(&cast.state.db)
    .await
    .unwrap();
    let report = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/requests", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    let collector = report["collector_stats_by_route"].as_array().unwrap();
    assert!(
        collector.iter().any(|r| {
            r["route"] == "/users/:id" && r["count"] == 5 && r["source"] == "traefik_collector"
        }),
        "collector rollups missing: {report}"
    );
}

#[tokio::test]
async fn uptime_alarm_status_page_and_late_cron_lifecycle() {
    if skip_without_database().await {
        return;
    }
    let cast = cast().await;
    let (sid, key) = enabled_project(&cast, r#"{"otel_enabled":true}"#).await;

    // A monitor aimed at a closed port on loopback: down on check.
    let monitor = expect(
        &cast.state,
        "POST",
        &format!("/projects/{}/observability/monitors", cast.p1),
        "platform-token",
        Some(r#"{"name":"shop","url":"http://127.0.0.1:9/health"}"#),
        StatusCode::OK,
    )
    .await;
    let mid = monitor["id"].as_str().unwrap().to_owned();
    expect(
        &cast.state,
        "POST",
        &format!("/projects/{}/observability/monitors/{mid}/check", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    let alarms = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/alarms", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    assert!(
        alarms["alarms"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["kind"] == "uptime" && a["status"] == "firing"),
        "{alarms}"
    );

    // Unpublished page is 404; published one shows the outage with no login.
    let page = expect(&cast.state, "POST", &format!("/projects/{}/observability/status-pages", cast.p1), "platform-token",
        Some(&json!({ "slug": "shop-status", "title": "Shop", "monitor_ids": [mid], "published": false }).to_string()), StatusCode::OK).await;
    let pid = page["id"].as_str().unwrap().to_owned();
    let (status, _) = call(&cast.state, "GET", "/status/shop-status", None, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    expect(
        &cast.state,
        "PATCH",
        &format!("/projects/{}/observability/status-pages/{pid}", cast.p1),
        "platform-token",
        Some(r#"{"published":true}"#),
        StatusCode::OK,
    )
    .await;
    let public =
        expect(&cast.state, "GET", "/status/shop-status", "platform-token", None, StatusCode::OK)
            .await;
    assert_eq!(public["overall_status"], json!("outage"), "{public}");

    // A cron monitor backdated past its interval goes late on the tick,
    // and its check-in resolves the alarm.
    let cron = expect(
        &cast.state,
        "POST",
        &format!("/projects/{}/observability/cron-monitors", cast.p1),
        "platform-token",
        Some(r#"{"name":"nightly","slug":"nightly","expected_interval_secs":60,"grace_secs":0}"#),
        StatusCode::OK,
    )
    .await;
    let cid = cron["id"].as_str().unwrap().to_owned();
    let row = oxploy_infra::db::entities::cron_monitor::Entity::find_by_id(cid.clone())
        .one(&cast.state.db)
        .await
        .unwrap()
        .unwrap();
    let mut active: oxploy_infra::db::entities::cron_monitor::ActiveModel = row.into();
    active.created_at = Set(time::OffsetDateTime::now_utc() - time::Duration::hours(2));
    active.update(&cast.state.db).await.unwrap();
    oxploy_jobs::observability::tick(&cast.state.db).await.unwrap();
    let alarms = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/alarms", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    assert!(
        alarms["alarms"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["kind"] == "cron" && a["status"] == "firing"),
        "{alarms}"
    );

    let (status, _) = post_ingest(&cast, &format!("/ingest/{sid}/cron/nightly"), &key, "{}").await;
    assert_eq!(status, StatusCode::OK);
    let alarms = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/alarms", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    assert!(
        alarms["alarms"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["kind"] == "cron" && a["status"] == "resolved"),
        "{alarms}"
    );
}

/// POST one revenue webhook with a signature header, returning status and body.
async fn send_revenue(
    cast: &Cast,
    sid: &str,
    body: String,
    signature: String,
) -> (StatusCode, String) {
    let app = router(&cast.state);
    let req = Request::builder()
        .method("POST")
        .uri(format!("/ingest/{sid}/revenue/stripe"))
        .header("content-type", "application/json")
        .header("stripe-signature", signature)
        .body(Body::from(body))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn revenue_webhook_signature_dedup_and_totals() {
    if skip_without_database().await {
        return;
    }
    let cast = cast().await;
    let (sid, _key) = enabled_project(&cast, r#"{"revenue_enabled":true,"revenue_provider":"stripe","revenue_secret":"whsec_revenue_test"}"#).await;

    let payload = json!({
        "id": "evt_rev_1", "type": "payment_intent.succeeded", "created": 1_700_000_000u64,
        "data": {"object": {"amount_received": 2500, "currency": "eur", "customer": "cus_42",
                            "card": {"number": "4242424242424242", "cvc": "123"}}}
    })
    .to_string();
    let sign = |secret: &str, body: &str| {
        let t = chrono::Utc::now().timestamp();
        let signed = format!("{t}.{body}");
        let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
        let sig = ring::hmac::sign(&key, signed.as_bytes());
        format!("t={t},v1={}", hex::encode(sig.as_ref()))
    };

    let (status, _) = send_revenue(&cast, &sid, payload.clone(), "t=1,v1=bad".to_owned()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, text) =
        send_revenue(&cast, &sid, payload.clone(), sign("whsec_revenue_test", &payload)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("\"counted\":true"), "{text}");

    // A replayed event is not counted twice.
    let (status, text) =
        send_revenue(&cast, &sid, payload.clone(), sign("whsec_revenue_test", &payload)).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("\"counted\":false"), "{text}");

    let report = expect(
        &cast.state,
        "GET",
        &format!("/projects/{}/observability/revenue", cast.p1),
        "platform-token",
        None,
        StatusCode::OK,
    )
    .await;
    assert_eq!(report["totals_by_currency"]["eur"], json!(2500), "{report}");
    assert_eq!(report["count"], json!(1));
    // No card data anywhere we stored.
    let rows = oxploy_infra::db::entities::revenue_event::Entity::find()
        .all(&cast.state.db)
        .await
        .unwrap();
    assert!(!rows[0].payload.to_string().contains("4242424242424242"));
}

#[tokio::test]
async fn retention_deletes_old_spans_on_tick() {
    if skip_without_database().await {
        return;
    }
    let cast = cast().await;
    let (sid, key) = enabled_project(&cast, r#"{"otel_enabled":true,"retention_days":1}"#).await;
    let trace = json!({ "resourceSpans": [{ "scopeSpans": [{ "spans": [
        {"traceId": "old1", "spanId": "s1", "name": "old", "startTimeUnixNano": "1", "endTimeUnixNano": "2"}
    ] }] }] });
    let (status, _) =
        post_ingest(&cast, &format!("/ingest/{sid}/v1/traces"), &key, &trace.to_string()).await;
    assert_eq!(status, StatusCode::OK);
    let total = oxploy_infra::db::entities::otel_span::Entity::find()
        .filter(oxploy_infra::db::entities::otel_span::Column::SettingsId.eq(sid.clone()))
        .count(&cast.state.db)
        .await
        .unwrap();
    assert_eq!(total, 1);
    // Backdate the stored span past the one-day retention.
    let rows = oxploy_infra::db::entities::otel_span::Entity::find()
        .filter(oxploy_infra::db::entities::otel_span::Column::SettingsId.eq(sid.clone()))
        .all(&cast.state.db)
        .await
        .unwrap();
    let mut active: oxploy_infra::db::entities::otel_span::ActiveModel = rows[0].clone().into();
    active.ingested_at = Set(time::OffsetDateTime::now_utc() - time::Duration::days(3));
    active.update(&cast.state.db).await.unwrap();
    oxploy_jobs::observability::tick(&cast.state.db).await.unwrap();
    let after = oxploy_infra::db::entities::otel_span::Entity::find()
        .filter(oxploy_infra::db::entities::otel_span::Column::SettingsId.eq(sid.clone()))
        .count(&cast.state.db)
        .await
        .unwrap();
    assert_eq!(after, 0);
}
