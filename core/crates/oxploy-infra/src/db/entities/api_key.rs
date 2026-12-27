//! Maps to: dokploy/packages/server/src/db/schema/account.ts (apikey table)

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// API key model.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "apikey")]
pub struct Model {
    /// Unique API key ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Human-readable name for the key.
    pub name: Option<String>,
    /// Key start prefix.
    pub start: Option<String>,
    /// Key prefix used for identification.
    pub prefix: Option<String>,
    /// The full API key value.
    pub key: String,
    /// Configuration ID (defaults to "default").
    #[sea_orm(column_name = "config_id")]
    pub config_id: String,
    /// Reference to the owning user.
    #[sea_orm(column_name = "reference_id")]
    pub reference_id: String,
    /// Refill interval in seconds.
    #[sea_orm(column_name = "refill_interval")]
    pub refill_interval: Option<i32>,
    /// Number of tokens to refill per interval.
    #[sea_orm(column_name = "refill_amount")]
    pub refill_amount: Option<i32>,
    /// When the key was last refilled.
    #[sea_orm(column_name = "last_refill_at")]
    pub last_refill_at: Option<DateTime>,
    /// Whether the key is enabled.
    pub enabled: Option<bool>,
    /// Whether rate limiting is enabled.
    #[sea_orm(column_name = "rate_limit_enabled")]
    pub rate_limit_enabled: Option<bool>,
    /// Rate limit time window in seconds.
    #[sea_orm(column_name = "rate_limit_time_window")]
    pub rate_limit_time_window: Option<i32>,
    /// Rate limit maximum requests per window.
    #[sea_orm(column_name = "rate_limit_max")]
    pub rate_limit_max: Option<i32>,
    /// Total request count.
    #[sea_orm(column_name = "request_count")]
    pub request_count: Option<i32>,
    /// Remaining requests in current window.
    pub remaining: Option<i32>,
    /// Timestamp of the last request.
    #[sea_orm(column_name = "last_request")]
    pub last_request: Option<DateTime>,
    /// When the key expires.
    #[sea_orm(column_name = "expires_at")]
    pub expires_at: Option<DateTime>,
    /// Creation timestamp.
    #[sea_orm(column_name = "created_at")]
    pub created_at: DateTime,
    /// Last update timestamp.
    #[sea_orm(column_name = "updated_at")]
    pub updated_at: DateTime,
    /// Permissions assigned to this key.
    pub permissions: Option<String>,
    /// Metadata associated with this key.
    pub metadata: Option<String>,
    /// Capability scopes assigned to this key (`read`, `read:sensitive`,
    /// `write`, `deploy`, `root`) (IAM-012, P14.S04). `None` represents a
    /// pre-scope token treated as `["root"]` with a warning.
    pub scopes: Option<Json>,
    /// Set on legacy tokens backfilled with `root` scope during migration so
    /// API responses and logs warn operators to narrow or rotate them.
    #[sea_orm(column_name = "legacy_root_warning")]
    pub legacy_root_warning: bool,
    /// When the 7-day expiry warning notification was sent (IAM-013, P14.S04).
    #[sea_orm(column_name = "expiration_warning_sent_at")]
    pub expiration_warning_sent_at: Option<DateTime>,
    pub limit_projects: Option<Json>,
    pub limit_services: Option<Json>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::user::Entity",
        from = "Column::ReferenceId",
        to = "super::user::Column::Id"
    )]
    User,
}

impl ActiveModelBehavior for ActiveModel {}
