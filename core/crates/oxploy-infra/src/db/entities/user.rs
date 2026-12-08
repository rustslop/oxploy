//! Maps to: dokploy/packages/server/src/db/schema/user.ts

use sea_orm::entity::prelude::*;

/// User model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "user")]
pub struct Model {
    /// Unique user ID (nanoid).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// User first name.
    #[sea_orm(column_name = "firstName")]
    pub first_name: String,
    /// User last name.
    #[sea_orm(column_name = "lastName")]
    pub last_name: String,
    /// Whether the user has completed registration.
    #[sea_orm(column_name = "isRegistered")]
    pub is_registered: bool,
    /// Expiration date (ISO text).
    #[sea_orm(column_name = "expirationDate")]
    pub expiration_date: String,
    /// Created-at ISO text (stored as text in DB).
    #[sea_orm(column_name = "createdAt")]
    pub created_at_text: String,
    /// Created-at timestamp (stored as timestamp in DB).
    #[sea_orm(column_name = "created_at")]
    pub created_at_ts: DateTime,
    /// Whether two-factor authentication is enabled.
    #[sea_orm(column_name = "two_factor_enabled")]
    pub two_factor_enabled: Option<bool>,
    /// User email address (unique).
    pub email: String,
    /// Whether the email has been verified.
    #[sea_orm(column_name = "email_verified")]
    pub email_verified: bool,
    /// User avatar URL.
    pub image: Option<String>,
    /// Whether the user is banned.
    pub banned: Option<bool>,
    /// Reason for the ban.
    #[sea_orm(column_name = "ban_reason")]
    pub ban_reason: Option<String>,
    /// When the ban expires.
    #[sea_orm(column_name = "ban_expires")]
    pub ban_expires: Option<DateTime>,
    /// Last update timestamp.
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: DateTime,
    /// User role (e.g. "admin", "user").
    pub role: String,
    /// Whether paid features are enabled.
    #[sea_orm(column_name = "enablePaidFeatures")]
    pub enable_paid_features: bool,
    /// Whether impersonation is allowed.
    #[sea_orm(column_name = "allowImpersonation")]
    pub allow_impersonation: bool,
    /// Whether enterprise features are enabled.
    #[sea_orm(column_name = "enableEnterpriseFeatures")]
    pub enable_enterprise_features: bool,
    /// Enterprise license key.
    #[sea_orm(column_name = "licenseKey")]
    pub license_key: Option<String>,
    /// Whether the enterprise license is valid.
    #[sea_orm(column_name = "isValidEnterpriseLicense")]
    pub is_valid_enterprise_license: bool,
    /// Stripe customer ID.
    #[sea_orm(column_name = "stripeCustomerId")]
    pub stripe_customer_id: Option<String>,
    /// Stripe subscription ID.
    #[sea_orm(column_name = "stripeSubscriptionId")]
    pub stripe_subscription_id: Option<String>,
    /// Number of servers allowed.
    #[sea_orm(column_name = "serversQuantity")]
    pub servers_quantity: i32,
    /// Whether to send invoice notifications.
    #[sea_orm(column_name = "sendInvoiceNotifications")]
    pub send_invoice_notifications: bool,
    /// Whether this is an enterprise cloud user.
    #[sea_orm(column_name = "isEnterpriseCloud")]
    pub is_enterprise_cloud: bool,
    /// Trusted origins (JSON array of strings).
    #[sea_orm(column_name = "trustedOrigins")]
    pub trusted_origins: Option<Json>,
    /// Bookmarked templates (JSON array of strings).
    #[sea_orm(column_name = "bookmarkedTemplates")]
    pub bookmarked_templates: Option<Json>,
    /// When the onboarding wizard was completed (NULL keeps it visible).
    #[sea_orm(column_name = "onboardingCompletedAt")]
    pub onboarding_completed_at: Option<DateTime>,
    /// When true, the user must change their password before accessing other endpoints (IAM-027).
    pub force_password_reset: bool,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
