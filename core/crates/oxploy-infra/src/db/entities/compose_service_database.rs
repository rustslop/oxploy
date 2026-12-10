//! Maps to: no upstream table (P06.S05, TPL-008)
//!
//! One row is a database service that a compose file declares; see the
//! migration that creates the table.

#![allow(missing_docs)]

use sea_orm::entity::prelude::*;

/// A database service of a compose, found by its image.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "compose_service_database")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "serviceDatabaseId")]
    pub service_database_id: String,
    #[sea_orm(column_name = "composeId")]
    pub compose_id: String,
    /// The key of the service in the compose file, as written.
    #[sea_orm(column_name = "serviceName")]
    pub service_name: String,
    /// The engine's slug, as [`crate::databases::Engine::slug`] writes it.
    pub engine: String,
    /// The image as the file names it, tag and registry included.
    pub image: String,
    #[sea_orm(column_name = "databaseName")]
    pub database_name: Option<String>,
    #[sea_orm(column_name = "databaseUser")]
    pub database_user: Option<String>,
    /// Encrypted under the data key, by the `enc:` prefix, when one is configured.
    #[sea_orm(column_name = "databasePassword")]
    pub database_password: Option<String>,
    #[sea_orm(column_name = "createdAt")]
    pub created_at: DateTimeWithTimeZone,
}

// The table has no foreign key, so nothing is joined through the relation;
// `DeriveRelation` still needs the enum.
#[allow(clippy::empty_enums)]
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
