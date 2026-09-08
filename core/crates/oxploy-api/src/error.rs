//! API error types with RFC 9457 Problem JSON responses.

#![allow(clippy::use_self)]

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use std::collections::HashMap;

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
    /// 422 Validation Error.
    Validation {
        /// Field-level errors.
        fields: HashMap<String, Vec<String>>,
    },
    /// 429 Rate Limited.
    RateLimited,
    /// 500 Internal Server Error.
    Internal(String),
    /// 502 Bad Gateway (upstream error).
    Upstream(String),
    /// 503 Service Unavailable.
    Unavailable(String),
}

/// RFC 9457 Problem JSON.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProblemJson {
    r#type: String,
    title: String,
    status: u16,
    detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    instance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    errors: Option<HashMap<String, Vec<String>>>,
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
            ApiError::Validation { .. } => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Validation Error",
                "Request validation failed",
                "VALIDATION_ERROR",
            ),
            ApiError::RateLimited => {
                (StatusCode::TOO_MANY_REQUESTS, "Rate Limited", "Too many requests", "RATE_LIMITED")
            }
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

        (status, Json(problem)).into_response()
    }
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
    #[allow(clippy::cognitive_complexity)]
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

/// Map a Docker error raised because the host's Swarm mode is inactive
/// (daemon answers 503 "not a swarm manager") to a friendly 503 problem that
/// tells the operator how to enable the feature, instead of a raw 502 with
/// upstream error text. Any other error falls through unchanged.
pub(crate) fn swarm_required_error(err: oxploy_infra::error::InfraError) -> ApiError {
    if let oxploy_infra::error::InfraError::Docker(
        bollard::errors::Error::DockerResponseServerError { status_code: 503, message },
    ) = &err
    {
        if message.to_lowercase().contains("not a swarm manager") {
            return ApiError::Unavailable(
                "Docker Swarm mode is not active on this host — run `docker swarm init` (or join \
                 an existing swarm) to enable cluster features."
                    .into(),
            );
        }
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
    {
        if message.to_lowercase().contains("no such container") {
            return ApiError::Unavailable(
                "Traefik is not installed on this host — run `oxploy setup --proxy traefik` (or \
                 install the Traefik container) to manage it here."
                    .into(),
            );
        }
    }
    err.into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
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
}
