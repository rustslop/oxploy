//! Billing and subscription endpoints.
//!
//! Maps to: dokploy (enterprise billing module)
//!
//! Provides Stripe billing integration: subscription management, plan listing,
//! checkout/portal sessions, invoice history, and webhook handling.
//! All endpoints are gated behind the `cloud` feature flag.

#![allow(missing_docs, clippy::missing_errors_doc)]
#![cfg(feature = "cloud")]

use axum::Json;
use axum::extract::State;
use garde::Validate;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use tracing::instrument;

// ---------------------------------------------------------------------------
// Response types
// ---------------------------------------------------------------------------

/// Subscription status returned by `get_subscription`.
// J-59 (run 6): the five response structs previously serialized camelCase
// (`#[serde(rename_all = "camelCase")]`) — the only camelCase outliers on an
// otherwise snake_case wire. Chosen fix: rename to snake_case (over a docs
// divergence entry) because the entire oxploy REST contract is snake_case,
// the `cloud` build is dormant, and no FE consumer exists (grep-verified).

#[derive(Debug, Clone, Serialize)]
pub struct SubscriptionResponse {
    /// Whether the subscription is currently active.
    pub is_active: bool,
    /// The current plan identifier (e.g. "free", "pro", "enterprise").
    pub plan_id: String,
    /// Human-readable plan name.
    pub plan_name: String,
    /// ISO 8601 timestamp when the subscription started.
    pub current_period_start: String,
    /// ISO 8601 timestamp when the current billing period ends.
    pub current_period_end: String,
    /// Whether the subscription will cancel at the end of the billing period.
    pub cancel_at_period_end: bool,
    /// Stripe customer ID (if known).
    pub stripe_customer_id: Option<String>,
}

/// A single billing plan returned by `list_plans`.
#[derive(Debug, Clone, Serialize)]
pub struct PlanResponse {
    /// Unique plan identifier.
    pub id: String,
    /// Human-readable plan name.
    pub name: String,
    /// Short description of the plan.
    pub description: String,
    /// Monthly price in cents (USD).
    pub price_cents: u64,
    /// Billing interval.
    pub interval: String,
    /// List of features included in this plan.
    pub features: Vec<String>,
    /// Whether this is the recommended/popular plan.
    pub highlighted: bool,
}

/// Stripe checkout session returned by `create_checkout`.
#[derive(Debug, Clone, Serialize)]
pub struct CheckoutSessionResponse {
    /// Stripe Checkout Session URL to redirect the user to.
    pub url: String,
}

/// Stripe customer portal session returned by `create_portal`.
#[derive(Debug, Clone, Serialize)]
pub struct PortalSessionResponse {
    /// Stripe Customer Portal URL.
    pub url: String,
}

/// A single invoice returned by `list_invoices`.
#[derive(Debug, Clone, Serialize)]
pub struct InvoiceResponse {
    /// Stripe invoice ID.
    pub id: String,
    /// Invoice number (e.g. "INV-001").
    pub number: String,
    /// Invoice status (e.g. "paid", "open", "draft", "void").
    pub status: String,
    /// Amount due in cents.
    pub amount_due_cents: u64,
    /// Amount paid in cents.
    pub amount_paid_cents: u64,
    /// ISO 8601 invoice date.
    pub created_at: String,
    /// PDF download URL (if available).
    pub invoice_pdf_url: Option<String>,
}

// ---------------------------------------------------------------------------
// Request types
// ---------------------------------------------------------------------------

/// Request body for creating a Stripe checkout session.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CreateCheckoutRequest {
    /// The plan to subscribe to.
    #[garde(length(min = 1, max = 100))]
    pub plan_id: String,
    /// Billing interval override ("month" or "year").
    #[garde(length(min = 1, max = 10))]
    pub interval: Option<String>,
}

/// Stripe webhook event payload (forwarded as raw JSON).
#[derive(Debug, Deserialize)]
pub struct WebhookEvent {
    /// The Stripe event ID (for idempotency / dedup).
    pub id: String,
    /// The event type (e.g. "invoice.paid", "customer.subscription.updated").
    #[serde(rename = "type")]
    pub event_type: String,
    /// Raw event data.
    pub data: serde_json::Value,
}

/// Webhook acknowledgment response.
#[derive(Debug, Serialize)]
pub struct WebhookAck {
    /// Acknowledgment status.
    pub received: bool,
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// Get the current organization's subscription status.
///
/// `GET /api/v1/billing/subscription`
#[instrument(skip_all)]
pub async fn get_subscription(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<SubscriptionResponse>, ApiError> {
    // TODO: Replace stub with actual Stripe API call.
    // Lookup the organization's Stripe customer ID from the DB,
    // then fetch the subscription from the Stripe API.
    Ok(Json(SubscriptionResponse {
        is_active: true,
        plan_id: "free".to_owned(),
        plan_name: "Free".to_owned(),
        current_period_start: chrono::Utc::now().to_rfc3339(),
        current_period_end: chrono::Utc::now()
            .checked_add_signed(chrono::TimeDelta::try_days(30).unwrap_or_default())
            .unwrap_or_default()
            .to_rfc3339(),
        cancel_at_period_end: false,
        stripe_customer_id: None,
    }))
}

/// List all available billing plans.
///
/// `GET /api/v1/billing/plans`
#[instrument(skip_all)]
pub async fn list_plans(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<Vec<PlanResponse>>, ApiError> {
    // TODO: Replace stub with Stripe Price/Product listing.
    Ok(Json(vec![
        PlanResponse {
            id: "free".to_owned(),
            name: "Free".to_owned(),
            description: "Self-hosted, unlimited deployments".to_owned(),
            price_cents: 0,
            interval: "forever".to_owned(),
            features: vec![
                "Unlimited applications".to_owned(),
                "Unlimited deployments".to_owned(),
                "Docker & Compose support".to_owned(),
                "Community support".to_owned(),
            ],
            highlighted: false,
        },
        PlanResponse {
            id: "pro".to_owned(),
            name: "Pro".to_owned(),
            description: "For growing teams".to_owned(),
            price_cents: 29_00,
            interval: "month".to_owned(),
            features: vec![
                "Everything in Free".to_owned(),
                "Custom roles & RBAC".to_owned(),
                "Audit logs".to_owned(),
                "Volume backups".to_owned(),
                "Priority support".to_owned(),
            ],
            highlighted: true,
        },
        PlanResponse {
            id: "enterprise".to_owned(),
            name: "Enterprise".to_owned(),
            description: "For large organizations".to_owned(),
            price_cents: 99_00,
            interval: "month".to_owned(),
            features: vec![
                "Everything in Pro".to_owned(),
                "GPU passthrough".to_owned(),
                "Distributed tracing".to_owned(),
                "SSO / SAML".to_owned(),
                "SLA & dedicated support".to_owned(),
            ],
            highlighted: false,
        },
    ]))
}

/// Create a Stripe Checkout session for plan subscription.
///
/// `POST /api/v1/billing/checkout`
#[instrument(skip_all)]
pub async fn create_checkout(
    _auth: AuthUser,
    State(_state): State<AppState>,
    Json(body): Json<CreateCheckoutRequest>,
) -> Result<Json<CheckoutSessionResponse>, ApiError> {
    body.validate()?;

    // TODO: Replace stub with Stripe Checkout Session creation.
    // 1. Look up or create a Stripe Customer for the org.
    // 2. Create a Stripe Checkout Session with the given plan's Price ID.
    // 3. Return the session URL.
    tracing::info!(plan_id = %body.plan_id, interval = ?body.interval, "checkout session requested");

    Ok(Json(CheckoutSessionResponse {
        url: format!("https://checkout.stripe.com/c/pay/cs_stub_{}", ulid::Ulid::new()),
    }))
}

/// Create a Stripe Customer Portal session for managing billing.
///
/// `POST /api/v1/billing/portal`
#[instrument(skip_all)]
pub async fn create_portal(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<PortalSessionResponse>, ApiError> {
    // TODO: Replace stub with Stripe Customer Portal Session creation.
    // 1. Look up the org's Stripe Customer ID.
    // 2. Create a billing portal session.
    // 3. Return the portal URL.
    Ok(Json(PortalSessionResponse {
        url: "https://billing.stripe.com/p/session_bps_stub".to_owned(),
    }))
}

/// List invoices for the current organization.
///
/// `GET /api/v1/billing/invoices`
#[instrument(skip_all)]
pub async fn list_invoices(
    _auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<Vec<InvoiceResponse>>, ApiError> {
    // TODO: Replace stub with Stripe Invoice listing.
    // List invoices for the org's Stripe Customer ID.
    Ok(Json(vec![]))
}

/// Handle Stripe webhook events. No authentication required.
///
/// `POST /api/v1/billing/webhook`
///
/// J-42: fails CLOSED. The raw body is read as bytes (a `Json` extractor
/// would buffer the decoded value, losing the exact bytes the signature was
/// computed over), the `Stripe-Signature` header is verified as
/// HMAC-SHA256(`t`, `t.{body}`) with the endpoint secret from
/// `STRIPE_WEBHOOK_SECRET`, and only then is the payload parsed. Missing
/// header, unparsable/absent secret config, timestamp drift, signature
/// mismatch, or invalid JSON all reject — the endpoint never acknowledges
/// an unauthenticated event.
#[instrument(skip_all)]
pub async fn handle_webhook(
    State(_state): State<AppState>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<WebhookAck>, ApiError> {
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

    let event: WebhookEvent = serde_json::from_slice(&body)
        .map_err(|e| ApiError::BadRequest(format!("invalid event: {e}")))?;

    // TODO: Dispatch to event-specific handlers:
    //   - checkout.session.completed → activate subscription
    //   - customer.subscription.updated → sync subscription status
    //   - customer.subscription.deleted → deactivate subscription
    //   - invoice.paid → record payment
    //   - invoice.payment_failed → send notification

    tracing::info!(
        event_id = %event.id,
        event_type = %event.event_type,
        "Stripe webhook received"
    );

    Ok(Json(WebhookAck { received: true }))
}
