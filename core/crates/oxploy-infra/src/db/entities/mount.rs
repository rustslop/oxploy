//! Mount entity.

use sea_orm::entity::prelude::*;

/// Volume/file mount configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "mounts")]
pub struct Model {
    /// Unique mount ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// Service type (application, postgres, etc.).
    pub service_type: String,
    /// Service ID.
    pub service_id: String,
    /// Mount type (bind, volume, file).
    pub mount_type: String,
    /// Host path (for bind mounts).
    pub host_path: Option<String>,
    /// Volume name (for Docker volumes).
    pub volume_name: Option<String>,
    /// File path inside container.
    pub file_path: Option<String>,
    /// File content (for file mounts).
    pub file_content: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
