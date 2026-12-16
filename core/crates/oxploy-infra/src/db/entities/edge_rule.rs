//! Edge rules of a project (P25.S01, EDG-001): one row per rule, its
//! match expression and action as JSON in the domain wire format
//! (`oxploy_domain::edge`).

use sea_orm::entity::prelude::*;

/// An edge rule.
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "edge_rule")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    /// The edge rule id.
    pub edge_rule_id: String,
    /// The project id.
    pub project_id: String,
    /// The environment the rule applies to; `None` for every environment.
    pub environment_id: Option<String>,
    /// The name.
    pub name: String,
    /// The enabled.
    pub enabled: bool,
    /// `enforce` or `log_only`.
    pub mode: String,
    /// The match expression (a root group), JSON.
    pub expression: Json,
    /// The action, JSON.
    pub action: Json,
    /// Evaluation order within the project (lower runs first).
    pub position: i32,
    /// The created at.
    pub created_at: String,
    /// The updated at.
    pub updated_at: String,
}

/// Relations of the entity.
#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::project::Entity",
        from = "Column::ProjectId",
        to = "super::project::Column::ProjectId"
    )]
    /// The project the row belongs to.
    Project,
}

impl ActiveModelBehavior for ActiveModel {}
