//! The AI gateway's proxy: chat completions, embeddings, responses and the
//! Anthropic Messages API, under one set of keys, limits and usage records.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::state::AppState;
use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use oxploy_domain::ai_usage::{
    Price, StreamTally, Usage, estimate_tokens, event_data, price_for, take_event,
};
use oxploy_infra::db::entities::{ai_gateway_key, ai_gateway_provider};
use oxploy_infra::db::services::ai_gateway as svc;
use oxploy_infra::outbound;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tracing::instrument;

/// Largest request body the Messages routes accept.
pub const MAX_MESSAGES_BODY: usize = 32 * 1024 * 1024;
const ANTHROPIC_KIND: &str = "anthropic";
const ANTHROPIC_VERSION: &str = "2026-10-21";
const DEFAULT_MAX_OUTPUT: i64 = 4_096;
const MAX_INPUT_ESTIMATE: i64 = 1_000_000;
const MAX_EVENT_BYTES: usize = 8 * 1024 * 1024;
const PASSED_HEADERS: [&str; 5] =
    ["content-type", "retry-after", "request-id", "x-request-id", "x-should-retry"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Endpoint {
    ChatCompletions,
    Embeddings,
    Responses,
    Messages,
    CountTokens,
}

impl Endpoint {
    const fn path(self) -> &'static str {
        match self {
            Self::ChatCompletions => "chat/completions",
            Self::Embeddings => "embeddings",
            Self::Responses => "responses",
            Self::Messages => "messages",
            Self::CountTokens => "messages/count_tokens",
        }
    }

    const fn anthropic(self) -> bool {
        matches!(self, Self::Messages | Self::CountTokens)
    }
}

#[derive(Debug)]
struct Refused {
    error: ApiError,
    retry_after: Option<u64>,
}

impl From<ApiError> for Refused {
    fn from(error: ApiError) -> Self {
        Self { error, retry_after: None }
    }
}

impl From<sea_orm::DbErr> for Refused {
    fn from(error: sea_orm::DbErr) -> Self {
        ApiError::from(error).into()
    }
}

fn anthropic_error(status: StatusCode, kind: &str, message: &str) -> Response {
    (status, Json(json!({"type": "error", "error": {"type": kind, "message": message}})))
        .into_response()
}

impl Refused {
    fn respond(self, endpoint: Endpoint) -> Response {
        let retry_after = self.retry_after;
        let mut response = if endpoint.anthropic() {
            let (status, kind, message) = match self.error {
                ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, "invalid_request_error", m),
                ApiError::Unauthorized => (
                    StatusCode::UNAUTHORIZED,
                    "authentication_error",
                    "Missing or invalid gateway key".to_owned(),
                ),
                ApiError::PayloadTooLarge(m) => {
                    (StatusCode::PAYLOAD_TOO_LARGE, "request_too_large", m)
                }
                ApiError::TooManyRequests(m) => {
                    (StatusCode::TOO_MANY_REQUESTS, "rate_limit_error", m)
                }
                ApiError::NotImplemented(m) => (StatusCode::NOT_IMPLEMENTED, "api_error", m),
                ApiError::Upstream(m) => (StatusCode::BAD_GATEWAY, "api_error", m),
                ApiError::Unavailable(m) => (StatusCode::SERVICE_UNAVAILABLE, "api_error", m),
                other => {
                    tracing::error!(error = ?other, "AI gateway request failed");
                    (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "api_error",
                        "An unexpected error occurred".to_owned(),
                    )
                }
            };
            anthropic_error(status, kind, &message)
        } else {
            self.error.into_response()
        };
        if let Some(seconds) = retry_after {
            response.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        response
    }
}

fn gateway_token(headers: &HeaderMap) -> Option<&str> {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::trim);
    text("x-api-key")
        .or_else(|| text("authorization").and_then(|v| v.strip_prefix("Bearer ")).map(str::trim))
        .filter(|token| !token.is_empty())
}

async fn authenticate(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<ai_gateway_key::Model, Refused> {
    let token = gateway_token(headers).ok_or(ApiError::Unauthorized)?;
    let key = svc::find_key_by_hash(&state.db, &svc::hash_secret(token)).await?;
    key.filter(|k| k.is_enabled).ok_or_else(|| ApiError::Unauthorized.into())
}

fn pick_provider(
    providers: Vec<ai_gateway_provider::Model>,
    endpoint: Endpoint,
) -> Result<ai_gateway_provider::Model, ApiError> {
    let mut enabled: Vec<_> = providers.into_iter().filter(|p| p.is_enabled).collect();
    if enabled.is_empty() {
        return Err(ApiError::BadRequest("No enabled AI gateway provider for this project".into()));
    }
    let wanted = endpoint.anthropic();
    match enabled.iter().position(|p| (p.kind == ANTHROPIC_KIND) == wanted) {
        Some(index) => Ok(enabled.swap_remove(index)),
        None if wanted => Err(ApiError::NotImplemented(
            "The Messages API is passed through to providers of kind \"anthropic\" only. \
             This project has none enabled, and translating to other providers is not \
             implemented."
                .into(),
        )),
        None => Ok(enabled.swap_remove(0)),
    }
}

fn upstream_url(base: &str, endpoint: Endpoint) -> String {
    let base = base.trim_end_matches('/');
    if endpoint.anthropic() {
        let root = base.strip_suffix("/v1").unwrap_or(base);
        format!("{root}/v1/{}", endpoint.path())
    } else {
        format!("{base}/{}", endpoint.path())
    }
}

fn provider_client(
    provider: &ai_gateway_provider::Model,
    url: &str,
) -> Result<reqwest::Client, ApiError> {
    outbound::check_url(url).map_err(|why| {
        ApiError::BadRequest(format!("the provider's api_base_url is refused: {why}"))
    })?;
    let redirects = if provider.kind == ANTHROPIC_KIND { 0 } else { 5 };
    outbound::guarded_client(
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(600)),
        redirects,
    )
    .map_err(|e| ApiError::Internal(format!("provider client: {e}")))
}

fn authorize(
    request: reqwest::RequestBuilder,
    endpoint: Endpoint,
    provider_key: &str,
    version: &str,
) -> reqwest::RequestBuilder {
    if endpoint.anthropic() {
        request.header("x-api-key", provider_key).header("anthropic-version", version)
    } else {
        request.bearer_auth(provider_key)
    }
}

fn max_output(body: &Value, endpoint: Endpoint) -> i64 {
    if matches!(endpoint, Endpoint::Embeddings | Endpoint::CountTokens) {
        return 0;
    }
    let choices = body.get("n").and_then(Value::as_i64).unwrap_or(1).clamp(1, 128);
    ["max_tokens", "max_completion_tokens", "max_output_tokens"]
        .iter()
        .find_map(|key| body.get(*key).and_then(Value::as_i64))
        .unwrap_or(DEFAULT_MAX_OUTPUT)
        .clamp(0, 1_000_000)
        .saturating_mul(choices)
}

struct Call {
    state: AppState,
    request_id: String,
    project_id: String,
    key_id: String,
    provider_id: String,
    provider_key: String,
    endpoint: Endpoint,
    model: String,
    price: Price,
    us_only: bool,
    input_estimate: i64,
    strip_usage_chunk: bool,
}

impl Call {
    async fn settle(&self, status: StatusCode, model: Option<&str>, usage: Usage, source: &str) {
        let model = model.unwrap_or(&self.model);
        let listed = price_for(model, self.endpoint.anthropic());
        let price = if matches!(listed, Price::Listed(_)) { listed } else { self.price };
        let billed = status.is_success() && self.endpoint != Endpoint::CountTokens;
        let charge = svc::Charge {
            project_id: self.project_id.clone(),
            key_id: Some(self.key_id.clone()),
            provider_id: self.provider_id.clone(),
            model: model.to_owned(),
            endpoint: self.endpoint.path().to_owned(),
            usage,
            cost_micro_usd: if billed { price.cost_micro(&usage, self.us_only) } else { 0 },
            price_source: match source {
                "estimated" => "estimated",
                _ => price.source(),
            },
            status_code: i32::from(status.as_u16()),
        };
        if let Err(error) = svc::settle(&self.state.db, &self.request_id, charge).await {
            tracing::error!(%error, key_id = %self.key_id, "could not record AI gateway usage");
        }
    }

    fn redact(&self, bytes: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(bytes);
        if self.provider_key.is_empty() || !text.contains(&self.provider_key) {
            return bytes.to_vec();
        }
        text.replace(&self.provider_key, "[redacted]").into_bytes()
    }

    fn forwarded(&self, event: Vec<u8>, tally: &mut StreamTally) -> Option<Bytes> {
        let data = event_data(&event);
        let Some(data) = data else { return Some(event.into()) };
        tally.observe(&data);
        let usage_only = data.get("choices").and_then(Value::as_array).is_some_and(Vec::is_empty)
            && data.get("usage").is_some_and(Value::is_object);
        if self.strip_usage_chunk && usage_only {
            return None;
        }
        let failed = data.get("error").is_some();
        Some(if failed { self.redact(&event).into() } else { event.into() })
    }
}

fn passed_headers(from: &reqwest::header::HeaderMap) -> HeaderMap {
    PASSED_HEADERS
        .iter()
        .filter_map(|name| {
            let value = from.get(*name)?;
            Some((HeaderName::from_static(name), HeaderValue::from_bytes(value.as_bytes()).ok()?))
        })
        .collect()
}

fn reply(status: StatusCode, headers: HeaderMap, body: Body) -> Response {
    let mut response = Response::new(body);
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}

type Answer = Result<Response, Refused>;

async fn exchange(
    mut call: Call,
    request: reqwest::RequestBuilder,
    fallback: Option<reqwest::RequestBuilder>,
    answer: oneshot::Sender<Answer>,
) {
    let mut sent = request.send().await;
    if let (Ok(refused), Some(fallback)) = (&sent, fallback)
        && refused.status() == reqwest::StatusCode::BAD_REQUEST
    {
        call.strip_usage_chunk = false;
        sent = fallback.send().await;
    }
    let upstream = match sent {
        Ok(upstream) => upstream,
        Err(error) => {
            call.settle(StatusCode::BAD_GATEWAY, None, Usage::default(), "none").await;
            let error = error.without_url();
            let _ = answer
                .send(Err(ApiError::Upstream(format!("provider request failed: {error}")).into()));
            return;
        }
    };
    let status =
        StatusCode::from_u16(upstream.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let mut headers = passed_headers(upstream.headers());
    let streamed = status.is_success()
        && upstream
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"));
    if streamed {
        stream(call, upstream, status, headers, answer).await;
        return;
    }
    let bytes = match upstream.bytes().await {
        Ok(bytes) => bytes,
        Err(error) => {
            let usage = Usage { input: call.input_estimate, ..Usage::default() };
            call.settle(status, None, usage, "estimated").await;
            let error = error.without_url();
            let _ = answer
                .send(Err(
                    ApiError::Upstream(format!("provider response read failed: {error}")).into()
                ));
            return;
        }
    };
    let response = if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        call.settle(status, None, Usage::default(), "none").await;
        let message = "The provider rejected the request made with the gateway's stored key";
        let body = if call.endpoint.anthropic() {
            let kind = if status == StatusCode::UNAUTHORIZED {
                "authentication_error"
            } else {
                "permission_error"
            };
            json!({"type": "error", "error": {"type": kind, "message": message}})
        } else {
            json!({"error": {"type": "upstream_error", "message": message}})
        };
        (status, Json(body)).into_response()
    } else if status.is_success() {
        let parsed: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let mut usage = Usage::default();
        let mut source = "reported";
        if call.endpoint == Endpoint::CountTokens {
            usage.input = parsed.get("input_tokens").and_then(Value::as_i64).unwrap_or(0);
        } else if let Some(reported) = parsed.get("usage").filter(|u| u.is_object()) {
            usage.merge(reported);
        } else {
            usage.input = call.input_estimate;
            usage.output = estimate_tokens(bytes.len());
            source = "estimated";
        }
        let model = parsed.get("model").and_then(Value::as_str);
        call.settle(status, model, usage, source).await;
        reply(status, headers, Body::from(bytes))
    } else {
        call.settle(status, None, Usage::default(), "none").await;
        headers.remove(header::CONTENT_LENGTH);
        reply(status, headers, Body::from(call.redact(&bytes)))
    };
    let _ = answer.send(Ok(response));
}

async fn stream(
    call: Call,
    upstream: reqwest::Response,
    status: StatusCode,
    headers: HeaderMap,
    answer: oneshot::Sender<Answer>,
) {
    let (sender, receiver) = mpsc::channel::<Result<Bytes, std::io::Error>>(16);
    let body = Body::from_stream(futures_util::stream::unfold(receiver, |mut receiver| async {
        receiver.recv().await.map(|item| (item, receiver))
    }));
    let listening = answer.send(Ok(reply(status, headers, body))).is_ok();
    let mut sender = listening.then_some(sender);
    let mut tally = StreamTally::default();
    let mut buffer = Vec::new();
    let mut chunks = upstream.bytes_stream();
    let patience = Duration::from_secs(600);
    let forward = async |sender: &mut Option<mpsc::Sender<_>>, item: Result<Bytes, _>| {
        if let Some(open) = sender.as_ref()
            && open.send_timeout(item, patience).await.is_err()
        {
            *sender = None;
        }
    };
    while let Some(chunk) = chunks.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(error) => {
                let error = std::io::Error::other(error.without_url().to_string());
                forward(&mut sender, Err(error)).await;
                break;
            }
        };
        buffer.extend_from_slice(&chunk);
        while let Some(event) = take_event(&mut buffer) {
            if let Some(bytes) = call.forwarded(event, &mut tally) {
                forward(&mut sender, Ok(bytes)).await;
            }
        }
        if buffer.len() > MAX_EVENT_BYTES {
            forward(&mut sender, Ok(std::mem::take(&mut buffer).into())).await;
        }
    }
    if !buffer.is_empty()
        && let Some(bytes) = call.forwarded(buffer, &mut tally)
    {
        forward(&mut sender, Ok(bytes)).await;
    }
    let usage = tally.charged(call.input_estimate);
    let source = if tally.complete { "reported" } else { "estimated" };
    call.settle(status, tally.model.as_deref(), usage, source).await;
    drop(sender);
}

async fn proxy(state: AppState, headers: HeaderMap, endpoint: Endpoint, mut body: Value) -> Answer {
    let key = authenticate(&state, &headers).await?;
    let providers = svc::list_providers(&state.db, &key.project_id).await?;
    let provider = pick_provider(providers, endpoint)?;
    let provider_key =
        crate::crypto::decrypt_value(state.encryption_key.as_deref(), &provider.api_key_encrypted)
            .map_err(ApiError::from)?;
    let Some(object) = body.as_object_mut() else {
        return Err(ApiError::BadRequest("the request body must be a JSON object".into()).into());
    };
    if object.get("model").and_then(Value::as_str).unwrap_or("").is_empty()
        && !provider.default_model.is_empty()
    {
        object.insert("model".into(), provider.default_model.clone().into());
    }
    let model = body.get("model").and_then(Value::as_str).unwrap_or_default().to_owned();
    if key.budget_cents > 0 && body.get("speed").and_then(Value::as_str) == Some("fast") {
        return Err(ApiError::BadRequest(
            "the gateway cannot price fast mode, so a key with a budget may not use it".into(),
        )
        .into());
    }
    let us_only = body.get("inference_geo").and_then(Value::as_str) == Some("us");
    let input_estimate = estimate_tokens(body.to_string().len()).min(MAX_INPUT_ESTIMATE);
    let mut as_sent_by_the_client = None;
    let streaming = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    if endpoint == Endpoint::ChatCompletions && streaming {
        let asked = body.pointer("/stream_options/include_usage").and_then(Value::as_bool);
        if asked != Some(true) {
            as_sent_by_the_client = Some(body.clone());
            if !body.get("stream_options").is_some_and(Value::is_object) {
                body["stream_options"] = json!({});
            }
            body["stream_options"]["include_usage"] = true.into();
        }
    }

    let url = upstream_url(&provider.api_base_url, endpoint);
    let client = provider_client(&provider, &url)?;
    let version =
        headers.get("anthropic-version").and_then(|v| v.to_str().ok()).unwrap_or(ANTHROPIC_VERSION);
    let prepared = |body: &Value| {
        let mut request = authorize(client.post(&url).json(body), endpoint, &provider_key, version);
        if endpoint.anthropic() {
            for beta in headers.get_all("anthropic-beta") {
                if let Ok(beta) = beta.to_str() {
                    request = request.header("anthropic-beta", beta);
                }
            }
        }
        request
    };
    let request = prepared(&body);
    let fallback = as_sent_by_the_client.as_ref().map(prepared);
    let strip_usage_chunk = fallback.is_some();

    let price = price_for(&model, provider.kind == ANTHROPIC_KIND);
    let estimate = if endpoint == Endpoint::CountTokens {
        0
    } else {
        let usage = Usage {
            input: input_estimate,
            output: max_output(&body, endpoint),
            ..Usage::default()
        };
        price.cost_micro(&usage, us_only)
    };
    let request_id = match svc::admit(&state.db, &key.id, estimate).await? {
        Ok(id) => id,
        Err(svc::Refusal::RateLimited { retry_after }) => {
            return Err(Refused {
                error: ApiError::TooManyRequests(
                    "AI gateway rate limit exceeded for this key".into(),
                ),
                retry_after: Some(retry_after),
            });
        }
        Err(svc::Refusal::BudgetExceeded) => {
            return Err(ApiError::TooManyRequests(
                "AI gateway budget exceeded for this key".into(),
            )
            .into());
        }
        Err(svc::Refusal::UnknownKey) => return Err(ApiError::Unauthorized.into()),
    };
    let call = Call {
        state,
        request_id,
        project_id: key.project_id,
        key_id: key.id,
        provider_id: provider.id,
        provider_key,
        endpoint,
        model,
        price,
        us_only,
        input_estimate,
        strip_usage_chunk,
    };
    let (answer, answered) = oneshot::channel();
    tokio::spawn(exchange(call, request, fallback, answer));
    answered
        .await
        .map_err(|_| ApiError::Internal("the gateway call ended without an answer".into()))?
}

async fn openai(state: AppState, headers: HeaderMap, endpoint: Endpoint, body: Value) -> Response {
    proxy(state, headers, endpoint, body).await.unwrap_or_else(|e| e.respond(endpoint))
}

async fn anthropic(
    state: AppState,
    headers: HeaderMap,
    endpoint: Endpoint,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    let parsed = match body {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .map_err(|e| ApiError::BadRequest(format!("the request body is not JSON: {e}"))),
        Err(rejection) if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            Err(ApiError::PayloadTooLarge("the request body is larger than 32 MiB".into()))
        }
        Err(rejection) => Err(ApiError::BadRequest(rejection.body_text())),
    };
    let answer = match parsed {
        Ok(value) => proxy(state, headers, endpoint, value).await,
        Err(error) => Err(error.into()),
    };
    answer.unwrap_or_else(|e| e.respond(endpoint))
}

/// V1 chat completions.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ai-gateway/v1/chat/completions", operation_id = "ai_gateway_v1_chat_completions", tag = "ai-gateway", request_body = Object, responses((status = 200, body = Object)), security(("bearerAuth" = [])))]
pub async fn v1_chat_completions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    openai(state, headers, Endpoint::ChatCompletions, body).await
}

/// V1 embeddings.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ai-gateway/v1/embeddings", operation_id = "ai_gateway_v1_embeddings", tag = "ai-gateway", request_body = Object, responses((status = 200, body = Object)), security(("bearerAuth" = [])))]
pub async fn v1_embeddings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    openai(state, headers, Endpoint::Embeddings, body).await
}

/// V1 responses.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ai-gateway/v1/responses", operation_id = "ai_gateway_v1_responses", tag = "ai-gateway", request_body = Object, responses((status = 200, body = Object)), security(("bearerAuth" = [])))]
pub async fn v1_responses(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    openai(state, headers, Endpoint::Responses, body).await
}

/// Anthropic Messages API, passed through to a provider of kind `anthropic`.
/// The gateway key goes in `x-api-key` or as a bearer token.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ai-gateway/v1/messages", operation_id = "ai_gateway_v1_messages", tag = "ai-gateway", request_body = Object, responses((status = 200, body = Object), (status = 501, body = Object)), security(("bearerAuth" = [])))]
pub async fn v1_messages(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    anthropic(state, headers, Endpoint::Messages, body).await
}

/// Anthropic token counting. Counts against the rate limit and costs nothing.
#[instrument(skip_all)]
#[utoipa::path(post, path = "/ai-gateway/v1/messages/count_tokens", operation_id = "ai_gateway_v1_count_tokens", tag = "ai-gateway", request_body = Object, responses((status = 200, body = Object), (status = 501, body = Object)), security(("bearerAuth" = [])))]
pub async fn v1_count_tokens(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    anthropic(state, headers, Endpoint::CountTokens, body).await
}
/// The provider and model a panel job asks, with the provider's key.
pub(crate) struct Model {
    provider: ai_gateway_provider::Model,
    key: String,
    endpoint: Endpoint,
    pub(crate) name: String,
}

/// What the model answered and what it cost.
pub(crate) struct Completion {
    pub(crate) text: String,
    pub(crate) cut_off: bool,
    pub(crate) model: String,
    pub(crate) usage: Usage,
    pub(crate) reported: bool,
    /// `None` when the model has no price in the table.
    pub(crate) cost_micro_usd: Option<i64>,
}

impl Model {
    /// The provider the gateway would take for a chat call in this project,
    /// and `wanted` or else its default model.
    pub(crate) async fn of_project(
        state: &AppState,
        project_id: &str,
        wanted: Option<&str>,
    ) -> Result<Self, String> {
        let providers = svc::list_providers(&state.db, project_id)
            .await
            .map_err(|e| format!("the AI gateway providers could not be read: {e}"))?;
        let provider = pick_provider(providers, Endpoint::ChatCompletions).map_err(|_| {
            "this project has no enabled AI gateway provider; add one under AI gateway".to_owned()
        })?;
        let name = wanted.unwrap_or(&provider.default_model).trim().to_owned();
        if name.is_empty() {
            return Err("no model is named: set trigger_config_json.model or a default model on \
                        the AI gateway provider"
                .to_owned());
        }
        let key = crate::crypto::decrypt_value(
            state.encryption_key.as_deref(),
            &provider.api_key_encrypted,
        )
        .map_err(|_| "the AI gateway provider's key cannot be decrypted".to_owned())?;
        let endpoint = if provider.kind == ANTHROPIC_KIND {
            Endpoint::Messages
        } else {
            Endpoint::ChatCompletions
        };
        Ok(Self { provider, key, endpoint, name })
    }

    pub(crate) fn provider_name(&self) -> &str {
        &self.provider.name
    }

    fn price(&self) -> Price {
        price_for(&self.name, self.endpoint.anthropic())
    }

    pub(crate) fn has_listed_price(&self) -> bool {
        matches!(self.price(), Price::Listed(_))
    }

    /// The most a call can cost in micro-dollars, taking every byte of the
    /// prompt for a token. A model without a listed price is taken at the
    /// rate the gateway reserves for it.
    pub(crate) fn highest_cost(&self, prompt_bytes: usize, max_output: i64) -> i64 {
        let input = i64::try_from(prompt_bytes).unwrap_or(i64::MAX);
        self.price().cost_micro(&Usage { input, output: max_output, ..Usage::default() }, false)
    }

    /// Ask once, and record the usage as the gateway records its calls.
    pub(crate) async fn complete(
        &self,
        state: &AppState,
        system: &str,
        user: &str,
        max_output: i64,
    ) -> Result<Completion, String> {
        let url = upstream_url(&self.provider.api_base_url, self.endpoint);
        let client =
            provider_client(&self.provider, &url).map_err(|e| super::agent_run::said(&e))?;
        let body = if self.endpoint.anthropic() {
            json!({
                "model": self.name,
                "max_tokens": max_output,
                "system": system,
                "messages": [{"role": "user", "content": user}],
            })
        } else {
            let limit = if url.starts_with("https://api.openai.com/") {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            json!({
                "model": self.name,
                limit: max_output,
                "messages": [
                    {"role": "system", "content": system},
                    {"role": "user", "content": user},
                ],
            })
        };
        let request =
            authorize(client.post(&url).json(&body), self.endpoint, &self.key, ANTHROPIC_VERSION);
        let answer = request
            .send()
            .await
            .map_err(|e| format!("the provider request failed: {}", e.without_url()))?;
        let status = answer.status();
        let bytes = answer
            .bytes()
            .await
            .map_err(|e| format!("the provider's answer was cut off: {}", e.without_url()))?;
        if !status.is_success() {
            self.record(state, &self.name, Usage::default(), 0, "none", status.as_u16()).await;
            let mut said = String::from_utf8_lossy(&bytes).into_owned();
            if !self.key.is_empty() {
                said = said.replace(&self.key, "[redacted]");
            }
            let said: String = said.chars().take(300).collect();
            return Err(format!("the provider answered {}: {said}", status.as_u16()));
        }
        let parsed: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "the provider did not answer JSON".to_owned())?;
        let (text, stop) = if self.endpoint.anthropic() {
            let text = parsed
                .get("content")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<String>();
            (text, parsed.get("stop_reason").and_then(Value::as_str))
        } else {
            let text = parsed
                .pointer("/choices/0/message/content")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            (text, parsed.pointer("/choices/0/finish_reason").and_then(Value::as_str))
        };
        let cut_off = matches!(stop, Some("max_tokens" | "length"));
        let mut usage = Usage::default();
        let reported = parsed.get("usage").filter(|u| u.is_object());
        if let Some(reported) = reported {
            usage.merge(reported);
        } else {
            usage.input = estimate_tokens(system.len() + user.len());
            usage.output = estimate_tokens(text.len());
        }
        let model = parsed.get("model").and_then(Value::as_str).unwrap_or(&self.name).to_owned();
        let price = match price_for(&model, self.endpoint.anthropic()) {
            listed @ Price::Listed(_) => listed,
            _ => self.price(),
        };
        let cost = matches!(price, Price::Listed(_)).then(|| price.cost_micro(&usage, false));
        let source = match (cost, reported) {
            (None, _) => "unknown",
            (Some(_), None) => "estimated",
            (Some(_), Some(_)) => price.source(),
        };
        self.record(state, &model, usage, cost.unwrap_or(0), source, status.as_u16()).await;
        Ok(Completion {
            text,
            cut_off,
            model,
            usage,
            reported: reported.is_some(),
            cost_micro_usd: cost,
        })
    }

    async fn record(
        &self,
        state: &AppState,
        model: &str,
        usage: Usage,
        cost_micro_usd: i64,
        price_source: &'static str,
        status: u16,
    ) {
        let charge = svc::Charge {
            project_id: self.provider.project_id.clone(),
            key_id: None,
            provider_id: self.provider.id.clone(),
            model: model.to_owned(),
            endpoint: self.endpoint.path().to_owned(),
            usage,
            cost_micro_usd,
            price_source,
            status_code: i32::from(status),
        };
        if let Err(error) = svc::settle(&state.db, "", charge).await {
            tracing::error!(%error, "could not record AI usage");
        }
    }
}
