//! Maps to: dokploy/packages/server/src/db/schema/Email.ts

#![allow(missing_docs, clippy::derive_partial_eq_without_eq)]

use sea_orm::entity::prelude::*;

/// Email notification provider (SMTP).
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "email")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false, column_name = "emailId")]
    pub email_id: String,
    pub smtp_server: String,
    pub smtp_port: i32,
    pub username: String,
    pub password: String,
    pub from_address: String,
    pub to_addresses: Json,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::notification::Entity",
        from = "Column::EmailId",
        to = "super::notification::Column::EmailId"
    )]
    Notification,
}

impl ActiveModelBehavior for ActiveModel {}
