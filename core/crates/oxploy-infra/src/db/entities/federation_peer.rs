//! A panel this one federates with (MSH-008..010, P21.S03). Grant token sealed where a data key is configured; never returned by the API.

use sea_orm::entity::prelude::*;

/// Row of federation_peer.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "federation_peer")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// Unique id.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Base URL of the other panel.
    pub base_url: String,
    /// The grant token presented to the peer, sealed where a data key is configured; never returned by the API.
    pub grant_token: String,
    /// Scopes carried, as a JSON array of strings.
    pub scopes: Json,
    /// When the peer snapshot was last synced, seconds since the epoch.
    pub last_sync_at: Option<i64>,
    /// Why the last sync failed, where it did.
    pub last_sync_error: Option<String>,
    /// The cached snapshot of the peer, as JSON.
    pub snapshot: Option<Json>,
    /// Whether this is enabled.
    pub enabled: bool,
    /// When the row was created, seconds since the epoch.
    pub created_at: i64,
    /// When the row was last written, seconds since the epoch.
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
