//! Maps to: dokploy/packages/server/src/db/schema/Destination.ts

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// S3-compatible backup destination.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "destination")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "destinationId")]
    pub destination_id: String,
    pub name: String,
    pub provider: Option<String>,
    pub access_key: String,
    pub secret_access_key: String,
    pub bucket: String,
    pub region: String,
    pub endpoint: String,
    pub additional_flags: Option<Json>,
    pub organization_id: String,
    pub created_at: DateTime,
    /// Whether this destination passed its last check or upload (BAK-015).
    pub is_usable: bool,
    /// When the destination became unusable; cleared on recovery.
    pub unusable_since: Option<TimeDateTimeWithTimeZone>,
    /// Why the last check or upload failed; cleared on recovery.
    pub last_error: Option<String>,
    /// When the destination was last tested or used.
    pub last_checked_at: Option<TimeDateTimeWithTimeZone>,
    /// When an alert was sent for the current outage; cleared on recovery.
    pub alert_sent_at: Option<TimeDateTimeWithTimeZone>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::organization::Entity",
        from = "Column::OrganizationId",
        to = "super::organization::Column::Id"
    )]
    Organization,
}

impl ActiveModelBehavior for ActiveModel {}
