//! API error types with RFC 9457 Problem JSON responses.

#![allow(clippy::use_self)]

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use std::collections::HashMap;

/// Upper bound for the original (plain-text) body echoed into the `detail`
/// member when reshaping a rejection (J-32). Extractor rejections are short
/// one-liners; the cap only guards against echoing a pathological body.
const REJECTION_DETAIL_LIMIT: usize = 512;

/// Unified API error type.
#[derive(Debug)]
pub enum ApiError {
    /// 400 Bad Request.
    BadRequest(String),
    /// 401 Unauthorized.
    Unauthorized,
    /// 403 Forbidden.
    Forbidden(String),
    /// 404 Not Found.
    NotFound(String),
    /// 409 Conflict.
    Conflict(String),
    /// 413 Payload Too Large.
    PayloadTooLarge(String),
    /// 422 Validation Error.
    Validation {
        /// Field-level errors.
        fields: HashMap<String, Vec<String>>,
    },
    /// 429 Rate Limited.
    RateLimited,
    /// 429 Too Many Requests with a specific reason (such as a full deployment queue).
    TooManyRequests(String),
    /// 500 Internal Server Error.
    Internal(String),
    /// 502 Bad Gateway (upstream error).
    Upstream(String),
    /// 503 Service Unavailable.
    Unavailable(String),
    /// 501 Not Implemented — the endpoint exists but the work behind it is
    /// not built yet. Never answer a request like this with a success body.
    NotImplemented(String),
}

/// RFC 9457 Problem JSON.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProblemJson {
    r#type: String,
    title: String,
    status: u16,
    detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    instance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    errors: Option<HashMap<String, Vec<String>>>,
}

/// The statuses [`ApiError`] answers with, for the OpenAPI document of every handler that
/// returns it: each is RFC 9457 problem+json.
impl utoipa::IntoResponses for ApiError {
    fn responses() -> std::collections::BTreeMap<
        String,
        utoipa::openapi::RefOr<utoipa::openapi::response::Response>,
    > {
        fn problem() -> utoipa::openapi::RefOr<utoipa::openapi::response::Response> {
            let mut response = utoipa::openapi::response::Response::default();
            response.description =
                String::from("RFC 9457 problem details: `type`, `title`, `status` and `detail`.");
            response.content.insert(
                String::from("application/problem+json"),
                utoipa::openapi::RefOr::T(utoipa::openapi::content::Content::new(Some(
                    utoipa::openapi::schema::Ref::from_schema_name("ProblemJson"),
                ))),
            );
            utoipa::openapi::RefOr::T(response)
        }

        [
            StatusCode::BAD_REQUEST,
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
            StatusCode::NOT_FOUND,
            StatusCode::CONFLICT,
            StatusCode::PAYLOAD_TOO_LARGE,
            StatusCode::UNPROCESSABLE_ENTITY,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::BAD_GATEWAY,
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::NOT_IMPLEMENTED,
        ]
        .into_iter()
        .map(|status| (status.as_str().to_owned(), problem()))
        .collect()
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, title, detail, code) = match &self {
            ApiError::BadRequest(d) => {
                (StatusCode::BAD_REQUEST, "Bad Request", d.as_str(), "BAD_REQUEST")
            }
            ApiError::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "Unauthorized",
                "Missing or invalid authentication",
                "UNAUTHORIZED",
            ),
            ApiError::Forbidden(d) => (StatusCode::FORBIDDEN, "Forbidden", d.as_str(), "FORBIDDEN"),
            ApiError::NotFound(d) => (StatusCode::NOT_FOUND, "Not Found", d.as_str(), "NOT_FOUND"),
            ApiError::Conflict(d) => (StatusCode::CONFLICT, "Conflict", d.as_str(), "CONFLICT"),
            ApiError::PayloadTooLarge(d) => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "Payload Too Large",
                d.as_str(),
                "PAYLOAD_TOO_LARGE",
            ),
            ApiError::Validation { .. } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Validation Error",
                "Request validation failed",
                "VALIDATION_ERROR",
            ),
            ApiError::RateLimited => {
                (StatusCode::TOO_MANY_REQUESTS, "Rate Limited", "Too many requests", "RATE_LIMITED")
            }
            ApiError::TooManyRequests(d) => (
                StatusCode::TOO_MANY_REQUESTS,
                "Too Many Requests",
                d.as_str(),
                "TOO_MANY_REQUESTS",
            ),
            ApiError::Internal(_) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal Error",
                "An unexpected error occurred",
                "INTERNAL_ERROR",
            ),
            ApiError::Upstream(d) => {
                (StatusCode::BAD_GATEWAY, "Upstream Error", d.as_str(), "UPSTREAM_ERROR")
            }
            ApiError::Unavailable(d) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Service Unavailable",
                d.as_str(),
                "SERVICE_UNAVAILABLE",
            ),
            ApiError::NotImplemented(d) => {
                (StatusCode::NOT_IMPLEMENTED, "Not Implemented", d.as_str(), "NOT_IMPLEMENTED")
            }
        };

        let problem = ProblemJson {
            r#type: format!(
                "https://docs.oxploy.dev/errors/{}",
                code.to_lowercase().replace('_', "-")
            ),
            title: title.to_string(),
            status: status.as_u16(),
            detail: detail.to_string(),
            instance: None,
            errors: match &self {
                ApiError::Validation { fields } => Some(fields.clone()),
                _ => None,
            },
        };

        // J-32 (run 6): the problem body was previously served with axum's
        // default `application/json` content type — `Json` never emits the
        // RFC 9457 media type, so no handler error actually claimed
        // problem+json on the wire. Set it explicitly.
        let mut response = (status, Json(problem)).into_response();
        response.headers_mut().insert(
            axum::http::header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("application/problem+json"),
        );
        response
    }
}

/// Reshape every non-problem+json 4xx/5xx response into RFC 9457 (J-32).
///
/// Handler-emitted [`ApiError`]s already serialize as problem+json, but axum
/// extractors and the router itself answer failures OUTSIDE the handler with
/// plain-text bodies: `Json`/`Query`/`Path` rejections (400/415/422), 405
/// Method Not Allowed, 413 body-limit overflows, and governor 429s. Applied
/// as a layer on the API router, this middleware detects error responses
/// whose content type is not `application/problem+json` and rewrites them
/// into the canonical problem shape — status is preserved, the original
/// short body text becomes `detail`, and non-entity headers (e.g. the
/// governor's `Retry-After`) are carried over. Successful responses and
/// already-shaped problem responses pass through untouched.
pub(crate) async fn shape_problem_json(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let res = next.run(req).await;
    if !res.status().is_client_error() && !res.status().is_server_error() {
        return res;
    }

    let already_problem = res
        .headers()
        .get(http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.starts_with("application/problem+json"));
    if already_problem {
        return res;
    }

    let (mut parts, body) = res.into_parts();
    let original = axum::body::to_bytes(body, REJECTION_DETAIL_LIMIT)
        .await
        .map_or_default(|b| String::from_utf8_lossy(&b).trim().to_owned());
    let mut detail: String = original.chars().take(REJECTION_DETAIL_LIMIT).collect();
    if detail.is_empty() {
        parts.status.canonical_reason().unwrap_or("request rejected").clone_into(&mut detail);
    }

    let title = parts.status.canonical_reason().unwrap_or("Error").to_owned();
    let problem = ProblemJson {
        r#type: format!(
            "https://docs.oxploy.dev/errors/{}",
            title.to_lowercase().replace(' ', "-")
        ),
        title,
        status: parts.status.as_u16(),
        detail,
        instance: None,
        errors: None,
    };

    // Carry over non-entity headers (Retry-After, WWW-Authenticate, CORS
    // headers set by outer layers) so reshaping does not drop semantics.
    let old_headers = std::mem::take(&mut parts.headers);
    let mut response = (parts.status, Json(problem)).into_response();
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/problem+json"),
    );
    for (name, value) in old_headers.iter() {
        if matches!(name, &http::header::CONTENT_TYPE | &http::header::CONTENT_LENGTH) {
            continue;
        }
        response.headers_mut().append(name, value.clone());
    }
    response
}

impl From<garde::Report> for ApiError {
    fn from(report: garde::Report) -> Self {
        let mut fields = HashMap::new();
        for (path, error) in report.iter() {
            fields.entry(path.to_string()).or_insert_with(Vec::new).push(error.to_string());
        }
        ApiError::Validation { fields }
    }
}

impl From<sea_orm::DbErr> for ApiError {
    fn from(err: sea_orm::DbErr) -> Self {
        tracing::error!(error = %err, "database error");
        ApiError::Internal(err.to_string())
    }
}

impl From<oxploy_auth::AuthError> for ApiError {
    // Complexity is inherent: exhaustive error-mapping ladder over AuthError variants.
    fn from(err: oxploy_auth::AuthError) -> Self {
        use oxploy_auth::AuthError;
        match &err {
            AuthError::InvalidCredentials
            | AuthError::SessionExpired
            | AuthError::SessionNotFound
            | AuthError::InvalidTotpCode
            | AuthError::InvalidApiKeyToken
            | AuthError::ApiKeyExpired
            | AuthError::InvalidToken
            | AuthError::Unauthenticated
            | AuthError::TotpRequired => {
                tracing::warn!(error = %err, "auth rejected");
                ApiError::Unauthorized
            }
            AuthError::AdminRequired | AuthError::OwnerRequired => {
                tracing::warn!(error = %err, "auth forbidden");
                ApiError::Forbidden(err.to_string())
            }
            AuthError::PermissionDenied { .. } => {
                tracing::warn!(error = %err, "permission denied");
                ApiError::Forbidden(err.to_string())
            }
            AuthError::RateLimitExceeded => ApiError::RateLimited,
            AuthError::AccountLocked => ApiError::Forbidden(err.to_string()),
            _ => {
                tracing::error!(error = %err, "auth error");
                ApiError::Internal(err.to_string())
            }
        }
    }
}

impl From<oxploy_traefik::TraefikError> for ApiError {
    fn from(err: oxploy_traefik::TraefikError) -> Self {
        tracing::error!(error = %err, "traefik config error");
        ApiError::Internal(format!("Traefik error: {err}"))
    }
}

impl From<oxploy_infra::error::InfraError> for ApiError {
    fn from(err: oxploy_infra::error::InfraError) -> Self {
        match &err {
            oxploy_infra::error::InfraError::Docker(e) => {
                tracing::error!(error = %e, "docker upstream error");
                ApiError::Upstream(format!("Docker error: {e}"))
            }
            e => {
                tracing::error!(error = %e, "infrastructure error");
                ApiError::Internal(format!("Infrastructure error: {e}"))
            }
        }
    }
}

impl From<oxploy_jobs::queue::QueueError> for ApiError {
    fn from(err: oxploy_jobs::queue::QueueError) -> Self {
        use oxploy_jobs::queue::QueueError;
        match &err {
            QueueError::QueueFull { .. } => {
                tracing::warn!(error = %err, "deployment queue limit reached");
                ApiError::TooManyRequests(err.to_string())
            }
            QueueError::NotFound(_) => ApiError::NotFound(err.to_string()),
            QueueError::Conflict { .. }
            | QueueError::IllegalTransition { .. }
            | QueueError::NotHolder { .. } => ApiError::Conflict(err.to_string()),
            QueueError::Database(_) | QueueError::Json(_) => {
                tracing::error!(error = %err, "job queue error");
                ApiError::Internal(err.to_string())
            }
        }
    }
}

/// Map a Docker error raised because the host's Swarm mode is inactive
/// (daemon answers 503 "not a swarm manager") to a friendly 503 problem that
/// tells the operator how to enable the feature, instead of a raw 502 with
/// upstream error text. Any other error falls through unchanged.
pub(crate) fn swarm_required_error(err: oxploy_infra::error::InfraError) -> ApiError {
    if let oxploy_infra::error::InfraError::Docker(
        bollard::errors::Error::DockerResponseServerError { status_code: 503, message },
    ) = &err
        && message.to_lowercase().contains("not a swarm manager")
    {
        return ApiError::Unavailable(
            "Docker Swarm mode is not active on this host — run `docker swarm init` (or join \
                 an existing swarm) to enable cluster features."
                .into(),
        );
    }
    err.into()
}

/// Map a Docker error raised because the Traefik container is absent
/// (daemon answers 404 "No such container") to a friendly 503 problem that
/// tells the operator how to install it, instead of a raw 502 with upstream
/// error text. Any other error falls through unchanged.
pub(crate) fn traefik_required_error(err: oxploy_infra::error::InfraError) -> ApiError {
    if let oxploy_infra::error::InfraError::Docker(
        bollard::errors::Error::DockerResponseServerError { status_code: 404, message },
    ) = &err
        && message.to_lowercase().contains("no such container")
    {
        return ApiError::Unavailable(
            "Traefik is not installed on this host — run `oxploy setup --proxy traefik` (or \
                 install the Traefik container) to manage it here."
                .into(),
        );
    }
    err.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bollard_error(status_code: u16, message: &str) -> oxploy_infra::error::InfraError {
        oxploy_infra::error::InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code,
            message: message.to_owned(),
        })
    }

    #[test]
    fn swarm_required_error_maps_not_a_swarm_manager_to_unavailable() {
        let mapped = swarm_required_error(bollard_error(503, "This node is not a swarm manager."));
        match mapped {
            ApiError::Unavailable(detail) => {
                assert!(detail.contains("Docker Swarm mode is not active"));
                assert!(detail.contains("docker swarm init"));
            }
            other => panic!("expected Unavailable, got {other:?}"),
        }
    }

    #[test]
    fn swarm_required_error_passes_through_other_errors() {
        let mapped = swarm_required_error(bollard_error(500, "boom"));
        assert!(matches!(mapped, ApiError::Upstream(_)));
    }

    #[test]
    fn traefik_required_error_maps_no_such_container_to_unavailable() {
        let mapped = traefik_required_error(bollard_error(404, "No such container: traefik"));
        match mapped {
            ApiError::Unavailable(detail) => {
                assert!(detail.contains("Traefik is not installed"));
                assert!(detail.contains("oxploy setup --proxy traefik"));
            }
            other => panic!("expected Unavailable, got {other:?}"),
        }
    }

    #[test]
    fn traefik_required_error_passes_through_other_errors() {
        let mapped = traefik_required_error(bollard_error(503, "not a swarm manager"));
        assert!(matches!(mapped, ApiError::Upstream(_)));
    }

    // --- J-32: rejection shaping middleware ---

    use axum::extract::Query;
    use axum::routing::{get, post};
    use http::header::CONTENT_TYPE;
    use tower::ServiceExt;

    fn test_router() -> axum::Router {
        axum::Router::new()
            .route(
                "/echo",
                post(|body: Json<serde_json::Value>| async move {
                    Json(serde_json::json!({ "got": body.0 }))
                }),
            )
            .route(
                "/page",
                get(|q: Query<std::collections::HashMap<String, u64>>| async move {
                    Json(serde_json::json!({ "page": q.0 }))
                }),
            )
            .route("/bad", get(|| async { ApiError::BadRequest("handler 400".into()) }))
            .route("/ok", get(|| async { Json(serde_json::json!({ "fine": true })) }))
            .layer(axum::middleware::from_fn(shape_problem_json))
    }

    async fn response_of(
        router: axum::Router,
        req: http::Request<String>,
    ) -> axum::response::Response {
        router.oneshot(req.map(axum::body::Body::from)).await.expect("infallible oneshot")
    }

    #[tokio::test]
    async fn json_rejection_is_reshaped_to_problem_json() {
        let res = response_of(
            test_router(),
            axum::http::Request::builder()
                .method("POST")
                .uri("/echo")
                .header(CONTENT_TYPE, "application/json")
                .body("{not json".to_owned())
                .expect("request builds"),
        )
        .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert!(
            res.headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|ct| ct.starts_with("application/problem+json"))
        );
        let body = axum::body::to_bytes(res.into_body(), 8192).await.expect("body");
        let val: serde_json::Value = serde_json::from_slice(&body).expect("problem json parses");
        assert_eq!(val["status"], 400);
        assert_eq!(val["title"], "Bad Request");
        assert!(val["detail"].as_str().is_some_and(|d| d.contains("JSON")));
    }

    #[tokio::test]
    async fn query_rejection_is_reshaped_to_problem_json() {
        let res = response_of(
            test_router(),
            axum::http::Request::builder()
                .uri("/page?page=abc")
                .body(String::new())
                .expect("request builds"),
        )
        .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        assert!(
            res.headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|ct| ct.starts_with("application/problem+json"))
        );
    }

    #[tokio::test]
    async fn handler_problem_responses_pass_through_undoubled() {
        let res = response_of(
            test_router(),
            axum::http::Request::builder().uri("/bad").body(String::new()).expect("request builds"),
        )
        .await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(res.into_body(), 8192).await.expect("body");
        let val: serde_json::Value = serde_json::from_slice(&body).expect("problem json parses");
        assert_eq!(val["detail"], "handler 400");
    }

    #[tokio::test]
    async fn success_responses_are_never_touched() {
        let res = response_of(
            test_router(),
            axum::http::Request::builder().uri("/ok").body(String::new()).expect("request builds"),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert!(
            res.headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|ct| ct.starts_with("application/json"))
        );
    }

    #[tokio::test]
    async fn method_not_allowed_is_reshaped_to_problem_json() {
        let res = response_of(
            test_router(),
            axum::http::Request::builder()
                .method("DELETE")
                .uri("/ok")
                .body(String::new())
                .expect("request builds"),
        )
        .await;
        assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert!(
            res.headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|ct| ct.starts_with("application/problem+json"))
        );
    }
}
