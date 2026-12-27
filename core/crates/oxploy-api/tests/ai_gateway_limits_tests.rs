#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::significant_drop_tightening
)]
//! AI gateway limits (AIX-011) and the Anthropic Messages API (AIX-010).

mod common;

use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use common::*;
use futures_util::StreamExt;
use oxploy_infra::db::entities::{ai_gateway_key, ai_gateway_provider, ai_gateway_usage};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Semaphore;
use tower::ServiceExt;

const PROVIDER_KEY: &str = "sk-provider-secret-value";

#[derive(Clone)]
struct Fake {
    seen: Arc<Mutex<Vec<(String, HeaderMap, Value)>>>,
    gate: Arc<Semaphore>,
    url: String,
}

fn sse(events: &[Value]) -> String {
    let mut text = String::new();
    for event in events {
        if let Some(name) = event["type"].as_str() {
            let _ = writeln!(text, "event: {name}");
        }
        let _ = writeln!(text, "data: {event}\n");
    }
    text
}

fn gated_stream(first: String, rest: String, gate: Arc<Semaphore>) -> Response {
    let head = futures_util::stream::once(async move { Ok::<_, std::io::Error>(first) });
    let tail = futures_util::stream::once(async move {
        gate.acquire().await.unwrap().forget();
        Ok(rest)
    });
    ([("content-type", "text/event-stream")], axum::body::Body::from_stream(head.chain(tail)))
        .into_response()
}

async fn answer(fake: Fake, path: String, headers: HeaderMap, body: Value) -> Response {
    fake.seen.lock().unwrap().push((path.clone(), headers, body.clone()));
    let model = body["model"].as_str().unwrap_or_default().to_owned();
    let streaming = body["stream"].as_bool() == Some(true);
    match model.as_str() {
        "slow" => {
            fake.gate.acquire().await.unwrap().forget();
        }
        "reject" => {
            let message = format!("bad field, sent with {PROVIDER_KEY}");
            return (StatusCode::BAD_REQUEST, axum::Json(json!({"error": {"message": message}})))
                .into_response();
        }
        "unauthorized" => {
            let message = "Incorrect API key provided: sk-provi****alue";
            return (StatusCode::UNAUTHORIZED, axum::Json(json!({"error": {"message": message}})))
                .into_response();
        }
        _ => {}
    }
    if path.ends_with("/v1/messages/count_tokens") {
        return axum::Json(json!({"input_tokens": 42})).into_response();
    }
    if path.ends_with("/v1/messages") {
        let start = json!({"type": "message_start", "message": {"model": model, "usage": {
            "input_tokens": 1000, "output_tokens": 1, "cache_read_input_tokens": 4000,
            "cache_creation_input_tokens": 2000,
            "cache_creation": {"ephemeral_1h_input_tokens": 1000}}}});
        if streaming {
            let delta = json!({"type": "content_block_delta", "index": 0,
                "delta": {"type": "text_delta", "text": "hello"}});
            let end = json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"},
                "usage": {"output_tokens": 1000}});
            let stop = json!({"type": "message_stop"});
            return gated_stream(sse(&[start, delta]), sse(&[end, stop]), fake.gate);
        }
        let mut usage = start["message"]["usage"].clone();
        usage["output_tokens"] = json!(1000);
        return axum::Json(json!({"type": "message", "model": model, "usage": usage,
            "content": [{"type": "text", "text": "hello"}]}))
        .into_response();
    }
    if path.ends_with("/responses") {
        return axum::Json(json!({"usage": {"input_tokens": 7, "output_tokens": 5,
            "total_tokens": 12}}))
        .into_response();
    }
    if streaming {
        let text = json!({"choices": [{"index": 0, "delta": {"content": "hello"}}]});
        let mut rest =
            vec![json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]})];
        if body["stream_options"]["include_usage"] == json!(true) {
            rest.push(json!({"choices": [],
                "usage": {"prompt_tokens": 3000, "completion_tokens": 2000}}));
        }
        let rest = format!("{}data: [DONE]\n\n", sse(&rest));
        return gated_stream(sse(&[text]), rest, fake.gate);
    }
    axum::Json(json!({"choices": [{"message": {"content": "hello"}}],
        "usage": {"prompt_tokens": 3, "completion_tokens": 2, "total_tokens": 5}}))
    .into_response()
}

impl Fake {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://127.0.0.1:{}/v1", listener.local_addr().unwrap().port());
        let fake = Self { seen: Arc::default(), gate: Arc::new(Semaphore::new(0)), url };
        let shared = fake.clone();
        let app = axum::Router::new().fallback(
            move |uri: axum::http::Uri, headers: HeaderMap, axum::Json(body): axum::Json<Value>| {
                answer(shared.clone(), uri.path().to_owned(), headers, body)
            },
        );
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        fake
    }

    async fn called(&self, times: usize) {
        for _ in 0..500 {
            if self.seen.lock().unwrap().len() >= times {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the provider was not called {times} times");
    }
}

struct Gateway {
    cast: Cast,
    fake: Fake,
}

impl Gateway {
    async fn new(kind: &str) -> Self {
        let cast = cast().await;
        let fake = Fake::start().await;
        let now = time::OffsetDateTime::now_utc();
        ai_gateway_provider::ActiveModel {
            id: Set("aigp_limits".to_owned()),
            project_id: Set(cast.p1.clone()),
            organization_id: Set(cast.org1.clone()),
            name: Set("fake".to_owned()),
            kind: Set(kind.to_owned()),
            api_base_url: Set(fake.url.clone()),
            api_key_encrypted: Set(PROVIDER_KEY.to_owned()),
            default_model: Set("gpt-test".to_owned()),
            is_enabled: Set(true),
            created_at: Set(now),
            updated_at: Set(now),
        }
        .insert(&cast.state.db)
        .await
        .unwrap();
        Self { cast, fake }
    }

    async fn key(&self, budget_cents: i64, per_minute: i32) -> (String, String) {
        let (model, secret) = oxploy_infra::db::services::ai_gateway::create_key(
            &self.cast.state.db,
            self.cast.p1.clone(),
            self.cast.org1.clone(),
            "k".to_owned(),
            budget_cents,
            per_minute,
            false,
        )
        .await
        .unwrap();
        (model.id, secret)
    }

    fn post(
        &self,
        path: &str,
        auth: (&str, &str),
        body: &Value,
    ) -> tokio::task::JoinHandle<Response> {
        let request = Request::builder()
            .method("POST")
            .uri(format!("/ai-gateway/v1/{path}"))
            .header("content-type", "application/json")
            .header(auth.0, auth.1)
            .body(Body::from(body.to_string()))
            .unwrap();
        let app = router(&self.cast.state);
        tokio::spawn(async move { app.oneshot(request).await.unwrap() })
    }

    async fn call(&self, path: &str, secret: &str, body: Value) -> (StatusCode, HeaderMap, String) {
        let bearer = format!("Bearer {secret}");
        read(self.post(path, ("authorization", &bearer), &body).await.unwrap()).await
    }

    async fn usage(&self, key_id: &str, rows: usize) -> Vec<ai_gateway_usage::Model> {
        for _ in 0..500 {
            let found = ai_gateway_usage::Entity::find()
                .filter(ai_gateway_usage::Column::KeyId.eq(key_id))
                .all(&self.cast.state.db)
                .await
                .unwrap();
            if found.len() >= rows {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no usage was recorded");
    }

    async fn spent(&self, key_id: &str) -> (i64, i64) {
        let key = ai_gateway_key::Entity::find_by_id(key_id.to_owned())
            .one(&self.cast.state.db)
            .await
            .unwrap()
            .unwrap();
        (key.spent_cents, key.spent_micro_usd)
    }
}

async fn read(response: Response) -> (StatusCode, HeaderMap, String) {
    let (status, headers) = (response.status(), response.headers().clone());
    let bytes = axum::body::to_bytes(response.into_body(), 10_000_000).await.unwrap();
    (status, headers, String::from_utf8_lossy(&bytes).into_owned())
}

fn chat(model: &str) -> Value {
    json!({"model": model, "messages": [{"role": "user", "content": "hi"}]})
}

const OPUS_CALL_MICRO: i64 = 4_000 + 5_000 + 8_000 + 800 + 20_000;

#[tokio::test]
async fn a_second_call_cannot_spend_the_budget_reserved_by_the_first() {
    if skip_without_database().await {
        return;
    }
    let gw = Gateway::new("openai_compatible").await;
    let (key_id, secret) = gw.key(10, 100).await;
    let mut body = chat("slow");
    body["max_tokens"] = json!(8000);
    let bearer = format!("Bearer {secret}");
    let first = gw.post("chat/completions", ("authorization", &bearer), &body);
    gw.fake.called(1).await;
    let second = gw.post("chat/completions", ("authorization", &bearer), &body);
    let (status, _, text) =
        read(tokio::time::timeout(Duration::from_secs(10), second).await.unwrap().unwrap()).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{text}");
    assert!(text.contains("budget"), "{text}");
    gw.fake.gate.add_permits(1);
    assert_eq!(first.await.unwrap().status(), StatusCode::OK);
    gw.usage(&key_id, 1).await;
    let (status, _, text) = gw.call("chat/completions", &secret, chat("gpt-test")).await;
    assert_eq!(status, StatusCode::OK, "the reservation was not released: {text}");
}

#[tokio::test]
async fn the_rate_limit_of_a_key_is_enforced() {
    if skip_without_database().await {
        return;
    }
    let gw = Gateway::new("openai_compatible").await;
    let (_, secret) = gw.key(0, 2).await;
    for _ in 0..2 {
        let (status, _, text) = gw.call("chat/completions", &secret, chat("gpt-test")).await;
        assert_eq!(status, StatusCode::OK, "{text}");
    }
    let (status, headers, text) = gw.call("chat/completions", &secret, chat("gpt-test")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{text}");
    assert!(headers.contains_key("retry-after"));
}

#[tokio::test]
async fn a_streamed_answer_is_counted_and_charged() {
    if skip_without_database().await {
        return;
    }
    let gw = Gateway::new("openai_compatible").await;
    let (key_id, secret) = gw.key(100, 100).await;
    gw.fake.gate.add_permits(1);
    let mut body = chat("gpt-test");
    body["stream"] = json!(true);
    let (status, _, text) = gw.call("chat/completions", &secret, body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("hello") && text.contains("[DONE]"), "{text}");
    assert!(!text.contains("prompt_tokens"), "a usage chunk nobody asked for: {text}");
    let usage = gw.usage(&key_id, 1).await;
    assert_eq!((usage[0].prompt_tokens, usage[0].completion_tokens), (3000, 2000));
    assert_eq!(gw.spent(&key_id).await, (5, 50_000));
}

#[tokio::test]
async fn a_stream_is_charged_after_the_client_disconnects() {
    if skip_without_database().await {
        return;
    }
    let gw = Gateway::new("anthropic").await;
    let (key_id, secret) = gw.key(100, 100).await;
    let mut body = chat("claude-opus-5-6");
    body["stream"] = json!(true);
    body["max_tokens"] = json!(1000);
    let response = gw.post("messages", ("x-api-key", &secret), &body).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.into_body().into_data_stream();
    let first = stream.next().await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&first).contains("message_start"));
    drop(stream);
    gw.fake.gate.add_permits(1);
    let usage = gw.usage(&key_id, 1).await;
    assert_eq!((usage[0].completion_tokens, usage[0].cost_micro_usd), (1000, OPUS_CALL_MICRO));
    assert_eq!(gw.spent(&key_id).await.1, OPUS_CALL_MICRO);
}

#[tokio::test]
async fn messages_are_passed_through_with_cache_tokens_priced() {
    if skip_without_database().await {
        return;
    }
    let gw = Gateway::new("anthropic").await;
    let (key_id, secret) = gw.key(100, 100).await;
    let mut body = chat("claude-opus-5-6");
    body["max_tokens"] = json!(1000);
    let (status, _, text) =
        read(gw.post("messages", ("x-api-key", &secret), &body).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("hello"), "{text}");
    {
        let seen = gw.fake.seen.lock().unwrap();
        let (path, headers, _) = &seen[0];
        assert_eq!(path, "/v1/messages");
        assert_eq!(headers["x-api-key"], PROVIDER_KEY);
        assert_eq!(headers["anthropic-version"], "2026-10-21");
        assert!(!headers.contains_key("authorization"));
    }
    let usage = gw.usage(&key_id, 1).await;
    assert_eq!(usage[0].endpoint, "messages");
    assert_eq!(usage[0].price_source, "table");
    assert_eq!((usage[0].cache_creation_tokens, usage[0].cache_read_tokens), (2000, 4000));
    assert_eq!((usage[0].total_tokens, usage[0].cost_micro_usd), (8000, OPUS_CALL_MICRO));

    let (status, _, text) =
        gw.call("messages/count_tokens", &secret, chat("claude-opus-5-6")).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    assert!(text.contains("42"), "{text}");
    assert_eq!(gw.spent(&key_id).await.1, OPUS_CALL_MICRO);
}

#[tokio::test]
async fn messages_answer_in_the_anthropic_error_shape() {
    if skip_without_database().await {
        return;
    }
    let gw = Gateway::new("openai_compatible").await;
    let (_, secret) = gw.key(0, 100).await;
    let (status, _, text) = gw.call("messages", &secret, chat("claude-opus-5-6")).await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED, "{text}");
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["type"], "error");
    let (status, _, text) = gw.call("messages", "oxk_wrong", chat("claude-opus-5-6")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let error: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(error["error"]["type"], "authentication_error", "{text}");
}

#[tokio::test]
async fn upstream_errors_are_passed_on_without_the_provider_key() {
    if skip_without_database().await {
        return;
    }
    let gw = Gateway::new("openai_compatible").await;
    let (key_id, secret) = gw.key(100, 100).await;
    let (status, _, text) = gw.call("chat/completions", &secret, chat("reject")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    assert!(text.contains("bad field") && !text.contains(PROVIDER_KEY), "{text}");
    let (status, _, text) = gw.call("chat/completions", &secret, chat("unauthorized")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{text}");
    assert!(!text.contains("sk-provi"), "{text}");
    assert_eq!(gw.spent(&key_id).await, (0, 0));
}

#[tokio::test]
async fn responses_usage_is_read_by_its_own_field_names() {
    if skip_without_database().await {
        return;
    }
    let gw = Gateway::new("openai_compatible").await;
    let (key_id, secret) = gw.key(100, 100).await;
    let (status, _, text) =
        gw.call("responses", &secret, json!({"model": "gpt-test", "input": "hi"})).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let usage = gw.usage(&key_id, 1).await;
    assert_eq!((usage[0].prompt_tokens, usage[0].completion_tokens), (7, 5));
}
