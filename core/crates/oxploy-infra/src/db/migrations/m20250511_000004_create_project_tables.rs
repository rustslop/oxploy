//! Create project-related tables: project, environment.
//!
//! Maps to: dokploy/packages/server/src/db/schema/Project.ts (project table),
//!          dokploy/packages/server/src/db/schema/Environment.ts (environment table).

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── project ───────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Project::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("projectId"))
                            .text()
                            .primary_key(),
                    )
                    .col(text(Project::Name).not_null())
                    .col(ColumnDef::new(Project::Description).text())
                    .col(
                        text(Project::CreatedAt)
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(text(Project::OrganizationId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Project::Table, Project::OrganizationId)
                            .to(Organization::Table, Organization::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(text(Project::Env).not_null().default(""))
                    .to_owned(),
            )
            .await?;

        // ── environment ───────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Environment::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("environmentId"))
                            .text()
                            .primary_key(),
                    )
                    .col(text(Environment::Name).not_null())
                    .col(ColumnDef::new(Environment::Description).text())
                    .col(
                        text(Environment::CreatedAt)
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(text(Environment::Env).not_null().default(""))
                    .col(text(Environment::ProjectId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Environment::Table, Environment::ProjectId)
                            .to(Project::Table, Alias::new("projectId"))
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(
                        boolean(Environment::IsDefault)
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Drop in reverse creation order.
        manager
            .drop_table(Table::drop().table(Environment::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Project::Table).to_owned())
            .await?;
        Ok(())
    }
}

// ── Helper modules for table/column identifiers ──────────────────────────

/// Reference to the `organization` table (created in m20250511_000003).
#[derive(DeriveIden)]
enum Organization {
    Table,
    Id,
}

#[derive(DeriveIden)]
#[allow(dead_code)]
enum Project {
    Table,
    ProjectId,
    Name,
    Description,
    CreatedAt,
    OrganizationId,
    Env,
}

#[derive(DeriveIden)]
enum Environment {
    Table,
    #[allow(dead_code)]
    EnvironmentId,
    Name,
    Description,
    CreatedAt,
    Env,
    ProjectId,
    IsDefault,
}
