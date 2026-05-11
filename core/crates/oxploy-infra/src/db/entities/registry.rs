//! Container registry entity.

use sea_orm::entity::prelude::*;

/// Docker container registry configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "registries")]
pub struct Model {
    /// Unique registry ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Registry name.
    pub name: String,
    /// Registry URL.
    pub registry_url: String,
    /// Username for authentication.
    pub username: Option<String>,
    /// Password for authentication.
    pub password: Option<String>,
    /// Image name prefix.
    pub image_prefix: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
