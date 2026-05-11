//! Domain entity.

use sea_orm::entity::prelude::*;

/// Domain routing configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "domains")]
pub struct Model {
    /// Unique domain ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Hostname.
    pub host: String,
    /// Port number.
    pub port: i32,
    /// Path prefix.
    pub path: Option<String>,
    /// Certificate type.
    pub certificate_type: String,
    /// Whether HTTPS is enabled.
    pub https: bool,
    /// Unique Traefik config key.
    pub unique_config_key: Option<String>,
    /// Parent service type (application, compose, preview).
    pub service_type: String,
    /// Parent service ID.
    pub service_id: String,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
