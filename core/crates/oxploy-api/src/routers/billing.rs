//! Billing and subscription endpoints.
//!
//! Stripe billing is not built (decision O-2: no paid tiers, no Stripe), so
//! every endpoint here answers `501` instead of inventing subscriptions,
//! plans, checkout URLs, invoices or webhook processing. Decision O-2
//! schedules these routes for deletion at 1.0 unless it is reversed.
//!
//! All endpoints are gated behind the `cloud` feature flag.

#![allow(missing_docs, clippy::missing_errors_doc)]
#![cfg(feature = "cloud")]

use axum::Json;
use axum::extract::State;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use tracing::instrument;

/// Stripe billing is not implemented (decision O-2).
const NOT_IMPLEMENTED: &str =
    "Stripe billing is not implemented in Oxploy (decision O-2: no paid tiers)";

/// Get the current organization's subscription status.
///
/// `GET /api/v1/billing/subscription`
#[instrument(skip_all)]
pub async fn get_subscription(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Err(ApiError::NotImplemented(NOT_IMPLEMENTED.to_owned()))
}

/// List all available billing plans.
///
/// `GET /api/v1/billing/plans`
#[instrument(skip_all)]
pub async fn list_plans(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Err(ApiError::NotImplemented(NOT_IMPLEMENTED.to_owned()))
}

/// Create a Stripe Checkout session for plan subscription.
///
/// `POST /api/v1/billing/checkout`
#[instrument(skip_all)]
pub async fn create_checkout(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Err(ApiError::NotImplemented(NOT_IMPLEMENTED.to_owned()))
}

/// Create a Stripe Customer Portal session for managing billing.
///
/// `POST /api/v1/billing/portal`
#[instrument(skip_all)]
pub async fn create_portal(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Err(ApiError::NotImplemented(NOT_IMPLEMENTED.to_owned()))
}

/// List invoices for the current organization.
///
/// `GET /api/v1/billing/invoices`
#[instrument(skip_all)]
pub async fn list_invoices(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    Err(ApiError::NotImplemented(NOT_IMPLEMENTED.to_owned()))
}

/// Handle Stripe webhook events. No authentication required.
///
/// `POST /api/v1/billing/webhook`
///
/// J-42: fails CLOSED. The raw body is read as bytes (a `Json` extractor
/// would buffer the decoded value, losing the exact bytes the signature was
/// computed over), the `Stripe-Signature` header is verified as
/// HMAC-SHA256(`t`, `t.{body}`) with the endpoint secret from
/// `STRIPE_WEBHOOK_SECRET`, and only then is the payload considered. Missing
/// header, unparsable/absent secret config, timestamp drift, signature
/// mismatch, or invalid JSON all reject — the endpoint never acknowledges
/// an unauthenticated event.
///
/// Event processing itself is not built (decision O-2), so a correctly
/// signed event gets `501`, not an acknowledgment of work that did not
/// happen.
#[instrument(skip_all)]
pub async fn handle_webhook(
    State(_state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    use crate::routers::stripe_signature::{self, SignatureError};

    let signature = headers
        .get("stripe-signature")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| ApiError::Unauthorized)?;

    let secret = std::env::var("STRIPE_WEBHOOK_SECRET")
        .map_err(|_| ApiError::Internal("STRIPE_WEBHOOK_SECRET is not configured".into()))?;

    let now = chrono::Utc::now().timestamp();
    match stripe_signature::verify(signature, &body, secret.as_bytes(), now) {
        Ok(()) => {}
        Err(
            SignatureError::MissingSignature
            | SignatureError::MissingTimestamp
            | SignatureError::StaleTimestamp
            | SignatureError::Mismatch,
        ) => {
            tracing::warn!("Stripe webhook rejected: signature verification failed");
            return Err(ApiError::Unauthorized);
        }
    }

    Err(ApiError::NotImplemented(format!(
        "{NOT_IMPLEMENTED}; the event was signature-verified but no processing exists"
    )))
}
