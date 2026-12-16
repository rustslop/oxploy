//! A panel this one federates with (MSH-008..010, P21.S03). Grant token sealed where a data key is configured; never returned by the API.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// Row of federation_peer.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "federation_peer")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub grant_token: String,
    pub scopes: Json,
    pub last_sync_at: Option<i64>,
    pub last_sync_error: Option<String>,
    pub snapshot: Option<Json>,
    pub enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// This table relates to no other entity.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
