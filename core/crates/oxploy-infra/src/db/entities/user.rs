//! Maps to: dokploy/packages/server/src/db/schema/user.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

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
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::account::Entity",
        from = "Column::Id",
        to = "super::account::Column::UserId"
    )]
    Account,
    #[sea_orm(
        belongs_to = "super::api_key::Entity",
        from = "Column::Id",
        to = "super::api_key::Column::ReferenceId"
    )]
    ApiKey,
    #[sea_orm(
        belongs_to = "super::session::Entity",
        from = "Column::Id",
        to = "super::session::Column::UserId"
    )]
    Session,
    #[sea_orm(
        belongs_to = "super::two_factor::Entity",
        from = "Column::Id",
        to = "super::two_factor::Column::UserId"
    )]
    TwoFactor,
    #[sea_orm(
        belongs_to = "super::sso_provider::Entity",
        from = "Column::Id",
        to = "super::sso_provider::Column::UserId"
    )]
    SsoProvider,
    #[sea_orm(
        belongs_to = "super::member::Entity",
        from = "Column::Id",
        to = "super::member::Column::UserId"
    )]
    Member,
    #[sea_orm(
        belongs_to = "super::git_provider::Entity",
        from = "Column::Id",
        to = "super::git_provider::Column::UserId"
    )]
    GitProvider,
}

impl Related<super::account::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Account.def()
    }
}

impl Related<super::api_key::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::ApiKey.def()
    }
}

impl Related<super::session::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Session.def()
    }
}

impl Related<super::two_factor::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::TwoFactor.def()
    }
}

impl Related<super::sso_provider::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::SsoProvider.def()
    }
}

impl Related<super::member::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Member.def()
    }
}

impl Related<super::git_provider::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::GitProvider.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
