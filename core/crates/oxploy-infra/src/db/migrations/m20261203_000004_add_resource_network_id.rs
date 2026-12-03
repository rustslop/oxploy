//! Adds nullable `networkId` (FK -> `network.networkId` ON DELETE SET NULL) to
//! all deployable resource tables so each resource can select a named Docker
//! network as its deploy target (RUN-024, P04.S05).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// Deployable resource tables that can target a named Docker network.
const RESOURCE_TABLES: &[&str] = &[
    "application",
    "compose",
    "postgres",
    "mysql",
    "mariadb",
    "mongo",
    "redis",
    "libsql",
];

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in RESOURCE_TABLES {
            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new(*table))
                        .add_column(ColumnDef::new(Alias::new("networkId")).text().null())
                        .to_owned(),
                )
                .await?;

            manager
                .create_foreign_key(
                    ForeignKey::create()
                        .name(format!("fk_{table}_network_id"))
                        .from(Alias::new(*table), Alias::new("networkId"))
                        .to(Network::Table, Alias::new("networkId"))
                        .on_delete(ForeignKeyAction::SetNull)
                        .to_owned(),
                )
                .await?;
        }

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for table in RESOURCE_TABLES.iter().rev() {
            manager
                .drop_foreign_key(
                    ForeignKey::drop()
                        .name(format!("fk_{table}_network_id"))
                        .table(Alias::new(*table))
                        .to_owned(),
                )
                .await?;

            manager
                .alter_table(
                    Table::alter()
                        .table(Alias::new(*table))
                        .drop_column(Alias::new("networkId"))
                        .to_owned(),
                )
                .await?;
        }

        Ok(())
    }
}

#[derive(DeriveIden)]
enum Network {
    Table,
}
