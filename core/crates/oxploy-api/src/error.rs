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
            oxploy_infra::error::InfraError::License(e) => {
                use oxploy_infra::db::services::license::LicenseError;
                match e {
                    LicenseError::ServerUnreachable => {
                        tracing::error!(error = %e, "license server unreachable");
                        ApiError::Unavailable(e.to_string())
                    }
                    LicenseError::InvalidLicense | LicenseError::NoLicenseKey => {
                        tracing::warn!(error = %e, "license validation failed");
                        ApiError::BadRequest(e.to_string())
                    }
                    LicenseError::EnterpriseNotEnabled => {
                        tracing::warn!(error = %e, "enterprise not enabled");
                        ApiError::BadRequest(e.to_string())
                    }
                    LicenseError::UserNotFound(id) => {
                        tracing::warn!(user_id = %id, "user not found for license operation");
                        ApiError::NotFound(format!("User not found: {id}"))
                    }
                    LicenseError::ServerError(msg) => {
                        tracing::error!(error = %msg, "license server error");
                        ApiError::Upstream(format!("License server error: {msg}"))
                    }
                    LicenseError::Database(db_err) => {
                        tracing::error!(error = %db_err, "license database error");
                        ApiError::Internal(format!("License database error: {db_err}"))
                    }
                    LicenseError::Http(http_err) => {
                        tracing::error!(error = %http_err, "license HTTP error");
                        ApiError::Upstream(format!("License HTTP error: {http_err}"))
                    }
                }
            }
            e => {
                tracing::error!(error = %e, "infrastructure error");
                ApiError::Internal(format!("Infrastructure error: {e}"))
            }
        }
    }
}
