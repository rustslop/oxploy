//! The `instance_variable` table: the variables of the whole instance
//! (P15.S06, ENV-011).
//!
//! A variable is a name, a value and whether the value is a secret. A deploy
//! puts the value in place of `[[NAME]]` in what it deploys. The name is one
//! variable's alone.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(InstanceVariable::Table)
                    .col(ColumnDef::new(InstanceVariable::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(InstanceVariable::Name).text().not_null())
                    .col(ColumnDef::new(InstanceVariable::Value).text().not_null())
                    .col(ColumnDef::new(InstanceVariable::IsSecret).boolean().not_null())
                    .col(ColumnDef::new(InstanceVariable::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(InstanceVariable::UpdatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("instance_variable_name_idx")
                    .table(InstanceVariable::Table)
                    .col(InstanceVariable::Name)
                    .unique()
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(InstanceVariable::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum InstanceVariable {
    Table,
    Id,
    Name,
    Value,
    IsSecret,
    CreatedAt,
    UpdatedAt,
}
