//! Billing and subscription endpoints.
//!
//! Stripe billing is not built (decision O-2: no paid tiers, no Stripe), so
//! every endpoint here answers `501` instead of inventing subscriptions,
//! plans, checkout URLs, invoices or webhook processing. Decision O-2
//! schedules these routes for deletion at 1.0 unless it is reversed.
//!
//! This module is the LAST feature gate in the tree: IAM-025 (P14.S02)
//! removed the old `cloud` gate from everything else, and this remnant is
//! named for what it actually guards. P19.S01 builds it or deletes it.

#![cfg(feature = "billing")]

use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, State};
use axum::routing::{get, post};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use tracing::instrument;

/// The authenticated billing routes, with the J-41 body limit the split-out
/// router must apply itself.
pub fn routes(state: &AppState) -> Router<AppState> {
    Router::new()
        .route("/billing/subscription", get(get_subscription))
        .route("/billing/plans", get(list_plans))
        .route("/billing/checkout", post(create_checkout))
        .route("/billing/portal", post(create_portal))
        .route("/billing/invoices", get(list_invoices))
        .layer(DefaultBodyLimit::max(10 * 1024 * 1024))
        .with_state(state.clone())
}

/// The unauthenticated Stripe webhook router (J-41/J-42).
///
/// Rate-limited and body-limited like the other public webhook routes
/// (`Stripe-Signature` verification + JSON parsing burn CPU; signature
/// failures must not be floodable).
pub fn webhook_routes(state: &AppState, rate_limit: bool) -> Router<AppState> {
    let routes = Router::new()
        .route("/billing/webhook", post(handle_webhook))
        .layer(DefaultBodyLimit::max(1024 * 1024));

    if rate_limit {
        #[allow(clippy::expect_used)] // per_second + burst_size with positive values is infallible
        let governor_conf = std::sync::Arc::new(
            tower_governor::governor::GovernorConfigBuilder::default()
                .per_second(2)
                .burst_size(5)
                .key_extractor(tower_governor::key_extractor::SmartIpKeyExtractor)
                .finish()
                .expect("billing-webhook rate-limit config"),
        );
        routes.layer(tower_governor::GovernorLayer::new(governor_conf)).with_state(state.clone())
    } else {
        routes.with_state(state.clone())
    }
}

/// Stripe billing is not implemented (decision O-2).
const NOT_IMPLEMENTED: &str =
    "Stripe billing is not implemented in Oxploy (decision O-2: no paid tiers)";

/// Get the current organization's subscription status.
///
/// `GET /api/v1/billing/subscription`
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/billing/subscription",
    operation_id = "billing_get_subscription",
    tag = "billing",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    get,
    path = "/billing/plans",
    operation_id = "billing_list_plans",
    tag = "billing",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    post,
    path = "/billing/checkout",
    operation_id = "billing_create_checkout",
    tag = "billing",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    post,
    path = "/billing/portal",
    operation_id = "billing_create_portal",
    tag = "billing",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    get,
    path = "/billing/invoices",
    operation_id = "billing_list_invoices",
    tag = "billing",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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
#[utoipa::path(
    post,
    path = "/billing/webhook",
    operation_id = "billing_handle_webhook",
    tag = "billing",
    responses((status = OK, body = Object)),
)]
pub async fn handle_webhook(
    State(_state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, ApiError> {
    use crate::routers::stripe_signature::{self, SignatureError};

    let signature = headers
        .get("stripe-signature")
        .and_then(|v| v.to_str().ok())
        .ok_or(ApiError::Unauthorized)?;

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
