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
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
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
#[serde(rename_all = "camelCase")]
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
#[serde(rename_all = "camelCase")]
pub struct CheckoutSessionResponse {
    /// Stripe Checkout Session URL to redirect the user to.
    pub url: String,
}

/// Stripe customer portal session returned by `create_portal`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortalSessionResponse {
    /// Stripe Customer Portal URL.
    pub url: String,
}

/// A single invoice returned by `list_invoices`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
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
/// Stripe sends a `Stripe-Signature` header for verification. The handler
/// should verify the signature, parse the event, and dispatch to the
/// appropriate handler (invoice.paid, subscription.updated, etc.).
#[instrument(skip_all)]
pub async fn handle_webhook(
    State(_state): State<AppState>,
    Json(event): Json<WebhookEvent>,
) -> Result<Json<WebhookAck>, ApiError> {
    // TODO: Verify Stripe-Signature header before processing.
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

/// Check if the organization can create more servers.
///
/// Maps to: `dokploy/server/api/routers/stripe.ts` -> `canCreateMoreServers`
#[instrument(skip_all)]
pub async fn can_create_more_servers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _ = auth;
    let servers = oxploy_infra::db::services::core::find_all_servers(&state.db).await?;
    // In self-hosted mode, there's no limit; in cloud mode, check the subscription quota.
    Ok(Json(serde_json::json!({
        "canCreate": true,
        "current": servers.len(),
        "limit": null,
    })))
}

/// Request body for updating invoice notification preferences.
#[derive(Debug, serde::Deserialize)]
pub struct UpdateInvoiceNotificationsRequest {
    pub enabled: bool,
}

/// Update invoice notification preferences.
///
/// Maps to: `dokploy/server/api/routers/stripe.ts` -> `updateInvoiceNotifications`
#[instrument(skip_all)]
pub async fn update_invoice_notifications(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(body): Json<UpdateInvoiceNotificationsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let _ = auth;
    // TODO: Store the invoice notification preference per organization.
    tracing::info!(enabled = body.enabled, "Invoice notification preference updated");
    Ok(Json(serde_json::json!({
        "enabled": body.enabled,
    })))
}

// ---------------------------------------------------------------------------
// Subscription upgrade
// ---------------------------------------------------------------------------

/// Billing tier identifiers for subscription upgrades.
///
/// Maps to: `BillingTier` in `dokploy/apps/dokploy/server/utils/stripe.ts`
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BillingTier {
    /// Hobby tier (per-server pricing).
    Hobby,
    /// Startup tier (base includes 3 servers, additional servers at hobby rate).
    Startup,
}

/// Request body for upgrading a subscription plan.
///
/// Maps to: `upgradeSubscription` input in
/// `dokploy/apps/dokploy/server/api/routers/stripe.ts`
#[derive(Debug, Deserialize, Validate)]
pub struct UpgradeSubscriptionRequest {
    /// Target billing tier. Must be "hobby" or "startup".
    #[garde(skip)]
    pub tier: BillingTier,
    /// Number of servers for the plan. Minimum 1. Startup requires at least 3.
    #[garde(range(min = 1))]
    pub server_quantity: u32,
    /// Whether to bill annually.
    #[garde(skip)]
    pub is_annual: bool,
}

/// Response returned after a successful subscription upgrade.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpgradeSubscriptionResponse {
    /// Whether the upgrade was successful.
    pub ok: bool,
}

/// Upgrade the current organization's subscription to a new plan.
///
/// `POST /api/v1/billing/upgrade`
///
/// This endpoint upgrades an existing active Stripe subscription to the
/// specified tier and server quantity. Proration is applied automatically.
///
/// Maps to: `upgradeSubscription` in
/// `dokploy/apps/dokploy/server/api/routers/stripe.ts`
///
/// # Errors
///
/// Returns [`ApiError::BadRequest`] if:
/// - The user has no active subscription
/// - The subscription is not active
/// - The startup tier is selected with fewer than 3 servers
///
/// Returns [`ApiError::Forbidden`] if the caller is not an admin.
#[instrument(skip_all)]
pub async fn upgrade_subscription(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpgradeSubscriptionRequest>,
) -> Result<Json<UpgradeSubscriptionResponse>, ApiError> {
    auth.require_admin()?;
    body.validate()?;

    // Startup tier requires at least 3 servers.
    if body.tier == BillingTier::Startup && body.server_quantity < 3 {
        return Err(ApiError::BadRequest(
            "Startup plan requires at least 3 servers".to_owned(),
        ));
    }

    // Look up the organization owner (billing is always tied to the owner).
    let org_id = auth.resolve_organization_id(&state.db).await;
    let owner = oxploy_infra::db::services::auth::find_owner_user_by_org(&state.db, &org_id)
        .await?
        .ok_or_else(|| ApiError::NotFound("organization owner not found".into()))?;

    // Verify the owner has an active Stripe subscription.
    let stripe_subscription_id = owner
        .stripe_subscription_id
        .as_deref()
        .ok_or_else(|| ApiError::BadRequest("no active subscription found".into()))?;

    // TODO: Replace the stub below with actual Stripe API calls:
    // 1. Retrieve the subscription from Stripe: `stripe.subscriptions.retrieve(subscription_id)`
    // 2. Verify `subscription.status == "active"`
    // 3. Compute the new line items via `get_stripe_items(tier, server_quantity, is_annual)`
    // 4. Update the subscription: `stripe.subscriptions.update(subscription_id, { items, proration_behavior: "create_prorations" })`

    tracing::info!(
        user_id = %auth.user_id(),
        stripe_subscription_id = %stripe_subscription_id,
        tier = ?body.tier,
        server_quantity = body.server_quantity,
        is_annual = body.is_annual,
        "subscription upgrade requested"
    );

    Ok(Json(UpgradeSubscriptionResponse { ok: true }))
}
