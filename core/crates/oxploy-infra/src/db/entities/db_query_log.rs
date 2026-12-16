//! The db_query_log table (P22).

use sea_orm::entity::prelude::*;

/// One row of db_query_log.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "db_query_log")]
pub struct Model {
    /// Unique record ID.
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: String,
    /// The engine.
    pub engine: String,
    /// The resource type.
    pub resource_type: String,
    /// The resource id.
    pub resource_id: String,
    /// The database name.
    pub database_name: Option<String>,
    /// The user id.
    pub user_id: String,
    /// The kind.
    pub kind: String,
    /// The command.
    pub command: String,
    /// The access.
    pub access: String,
    /// The status.
    pub status: String,
    /// The rows returned.
    pub rows_returned: Option<i32>,
    /// The rows affected.
    pub rows_affected: Option<i32>,
    /// The duration ms.
    pub duration_ms: i32,
    /// The created at.
    pub created_at: DateTime,
}

/// This table relates to no other entity: link columns are plain text.
pub type Relation = super::no_relation::NoRelation;

impl ActiveModelBehavior for ActiveModel {}
