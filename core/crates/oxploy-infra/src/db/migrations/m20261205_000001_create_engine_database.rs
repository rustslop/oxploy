//! The `engine_database` table (P07.S02): the engines the shared engine path added, which are
//! KeyDB, Dragonfly, ClickHouse and SQLite, in one table told apart by `engine`.
//!
//! It also carries what a backup of one of them needs: the `clickhouse` and `sqlite` values of
//! the `database_type` enum, and a `backup` row's link to such a database. As the header of
//! `m20261124_000001_create_job_table` says, PostgreSQL allows a new enum value in the
//! transaction a migration runs in but not its use there, so nothing here uses them.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(EngineDatabase::Table)
                    .col(
                        ColumnDef::new(EngineDatabase::EngineDatabaseId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(EngineDatabase::Engine).text().not_null())
                    .col(ColumnDef::new(EngineDatabase::Name).text().not_null())
                    .col(ColumnDef::new(EngineDatabase::AppName).text().not_null().unique_key())
                    .col(ColumnDef::new(EngineDatabase::DatabaseName).text())
                    .col(ColumnDef::new(EngineDatabase::DatabaseUser).text())
                    .col(ColumnDef::new(EngineDatabase::DatabasePassword).text().not_null())
                    .col(ColumnDef::new(EngineDatabase::Description).text())
                    .col(ColumnDef::new(EngineDatabase::DockerImage).text().not_null())
                    .col(ColumnDef::new(EngineDatabase::Command).text())
                    .col(ColumnDef::new(EngineDatabase::Args).json())
                    .col(ColumnDef::new(EngineDatabase::Env).text())
                    .col(ColumnDef::new(EngineDatabase::MemoryReservation).text())
                    .col(ColumnDef::new(EngineDatabase::ExternalPort).integer())
                    .col(ColumnDef::new(EngineDatabase::MemoryLimit).text())
                    .col(ColumnDef::new(EngineDatabase::CpuReservation).text())
                    .col(ColumnDef::new(EngineDatabase::CpuLimit).text())
                    .col(
                        ColumnDef::new(EngineDatabase::ApplicationStatus)
                            .custom(Alias::new("application_status"))
                            .not_null()
                            .default("idle"),
                    )
                    .col(ColumnDef::new(EngineDatabase::CreatedAt).text().not_null())
                    .col(ColumnDef::new(Alias::new("environmentId")).text().not_null())
                    .col(ColumnDef::new(Alias::new("serverId")).text())
                    .col(ColumnDef::new(Alias::new("networkId")).text())
                    .to_owned(),
            )
            .await?;

        // The same target network column every deployable resource has (RUN-024).
        manager
            .create_foreign_key(
                ForeignKey::create()
                    .name("fk_engine_database_network_id")
                    .from(EngineDatabase::Table, Alias::new("networkId"))
                    .to(Alias::new("network"), Alias::new("networkId"))
                    .on_delete(ForeignKeyAction::SetNull)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("backup"))
                    .add_column(ColumnDef::new(Alias::new("engineDatabaseId")).text())
                    .to_owned(),
            )
            .await?;

        let db = manager.get_connection();
        db.execute_unprepared("ALTER TYPE \"database_type\" ADD VALUE IF NOT EXISTS 'clickhouse'")
            .await?;
        db.execute_unprepared("ALTER TYPE \"database_type\" ADD VALUE IF NOT EXISTS 'sqlite'")
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Alias::new("backup"))
                    .drop_column(Alias::new("engineDatabaseId"))
                    .to_owned(),
            )
            .await?;
        // PostgreSQL does not support dropping an enum value in place;
        // migrations are forward-only (D-16).
        manager.drop_table(Table::drop().table(EngineDatabase::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum EngineDatabase {
    Table,
    #[sea_orm(iden = "engineDatabaseId")]
    EngineDatabaseId,
    Engine,
    Name,
    AppName,
    DatabaseName,
    DatabaseUser,
    DatabasePassword,
    Description,
    DockerImage,
    Command,
    Args,
    Env,
    MemoryReservation,
    ExternalPort,
    MemoryLimit,
    CpuReservation,
    CpuLimit,
    ApplicationStatus,
    CreatedAt,
}
