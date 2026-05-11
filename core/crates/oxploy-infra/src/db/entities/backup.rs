//! Backup entity.

use sea_orm::entity::prelude::*;

/// Database backup configuration.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "backups")]
pub struct Model {
    /// Unique backup ID (ULID).
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// S3 destination ID.
    pub destination_id: Option<String>,
    /// Service type (postgres, mysql, mongo, etc.).
    pub service_type: String,
    /// Service ID.
    pub service_id: String,
    /// Database name to backup.
    pub database: Option<String>,
    /// Schedule (cron expression).
    pub schedule: Option<String>,
    /// Retention count.
    pub retention: Option<i32>,
    /// Backup file prefix.
    pub prefix: Option<String>,
    /// Whether backup is enabled.
    pub enabled: bool,
    /// S3 bucket name.
    pub bucket: Option<String>,
    /// S3 access key.
    pub access_key: Option<String>,
    /// S3 secret key.
    pub secret_key: Option<String>,
    /// S3 endpoint URL.
    pub endpoint: Option<String>,
    /// S3 region.
    pub region: Option<String>,
    /// Creation timestamp.
    pub created_at: DateTime,
    /// Last update timestamp.
    pub updated_at: DateTime,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
