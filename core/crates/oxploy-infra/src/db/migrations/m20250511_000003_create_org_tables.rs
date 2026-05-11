//! Create organization-related tables: organization, organization_role, member, invitation.
//!
//! Maps to: dokploy/packages/server/src/db/schema/Organization.ts (organization table),
//!          dokploy/packages/server/src/db/schema/OrganizationRole.ts (organization_role table),
//!          dokploy/packages/server/src/db/schema/Member.ts (member table),
//!          dokploy/packages/server/src/db/schema/Invitation.ts (invitation table).

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;
use sea_orm_migration::schema::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── organization ──────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Organization::Table)
                    .if_not_exists()
                    .col(text(Organization::Id).primary_key())
                    .col(text(Organization::Name).not_null())
                    .col(ColumnDef::new(Organization::Slug).text().unique_key())
                    .col(ColumnDef::new(Organization::Logo).text())
                    .col(timestamp(Organization::CreatedAt).not_null())
                    .col(ColumnDef::new(Organization::Metadata).text())
                    .col(text(Organization::OwnerId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Organization::Table, Organization::OwnerId)
                            .to(User::Table, User::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        // ── organization_role ─────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(OrganizationRole::Table)
                    .if_not_exists()
                    .col(text(OrganizationRole::Id).primary_key())
                    .col(text(OrganizationRole::OrganizationId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(
                                OrganizationRole::Table,
                                OrganizationRole::OrganizationId,
                            )
                            .to(Organization::Table, Organization::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(text(OrganizationRole::Role).not_null())
                    .col(text(OrganizationRole::Permission).not_null())
                    .col(
                        timestamp(OrganizationRole::CreatedAt)
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(OrganizationRole::UpdatedAt).timestamp())
                    .to_owned(),
            )
            .await?;

        // Indexes on organization_role
        manager
            .create_index(
                Index::create()
                    .name("organizationRole_organizationId_idx")
                    .table(OrganizationRole::Table)
                    .col(OrganizationRole::OrganizationId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("organizationRole_role_idx")
                    .table(OrganizationRole::Table)
                    .col(OrganizationRole::Role)
                    .to_owned(),
            )
            .await?;

        // ── member ────────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Member::Table)
                    .if_not_exists()
                    .col(text(Member::Id).primary_key())
                    .col(text(Member::OrganizationId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Member::Table, Member::OrganizationId)
                            .to(Organization::Table, Organization::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(text(Member::UserId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Member::Table, Member::UserId)
                            .to(User::Table, User::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(text(Member::Role).not_null())
                    .col(timestamp(Member::CreatedAt).not_null())
                    .col(ColumnDef::new(Member::TeamId).text())
                    .col(
                        boolean(Member::IsDefault)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Member::CanCreateProjects)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Member::CanAccessToSSHKeys)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Member::CanCreateServices)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Member::CanDeleteProjects)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Member::CanDeleteServices)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Member::CanAccessToDocker)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Member::CanAccessToAPI)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Member::CanAccessToGitProviders)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Member::CanAccessToTraefikFiles)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Member::CanDeleteEnvironments)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        boolean(Member::CanCreateEnvironments)
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(Alias::new("accessedProjects"))
                            .array(ColumnType::String(StringLen::None)),
                    )
                    .col(
                        ColumnDef::new(Alias::new("accessedEnvironments"))
                            .array(ColumnType::String(StringLen::None)),
                    )
                    .col(
                        ColumnDef::new(Alias::new("accessedServices"))
                            .array(ColumnType::String(StringLen::None)),
                    )
                    .col(
                        ColumnDef::new(Alias::new("accessedGitProviders"))
                            .array(ColumnType::String(StringLen::None)),
                    )
                    .col(
                        ColumnDef::new(Alias::new("accessedServers"))
                            .array(ColumnType::String(StringLen::None)),
                    )
                    .to_owned(),
            )
            .await?;

        // ── invitation ────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Invitation::Table)
                    .if_not_exists()
                    .col(text(Invitation::Id).primary_key())
                    .col(text(Invitation::OrganizationId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Invitation::Table, Invitation::OrganizationId)
                            .to(Organization::Table, Organization::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(text(Invitation::Email).not_null())
                    .col(ColumnDef::new(Invitation::Role).text())
                    .col(text(Invitation::Status).not_null())
                    .col(timestamp(Invitation::ExpiresAt).not_null())
                    .col(text(Invitation::InviterId).not_null())
                    .foreign_key(
                        ForeignKey::create()
                            .from(Invitation::Table, Invitation::InviterId)
                            .to(User::Table, User::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .col(ColumnDef::new(Invitation::TeamId).text())
                    .col(
                        timestamp(Invitation::CreatedAt)
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Drop indexes first (some databases require this explicitly).
        manager
            .drop_index(
                Index::drop()
                    .name("organizationRole_role_idx")
                    .table(OrganizationRole::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .name("organizationRole_organizationId_idx")
                    .table(OrganizationRole::Table)
                    .to_owned(),
            )
            .await?;

        // Drop in reverse creation order.
        manager
            .drop_table(Table::drop().table(Invitation::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Member::Table).to_owned())
            .await?;
        manager
            .drop_table(
                Table::drop()
                    .table(OrganizationRole::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table(Organization::Table).to_owned())
            .await?;
        Ok(())
    }
}

// ── Helper modules for table/column identifiers ──────────────────────────

/// Reference to the `user` table (created in m20250511_000002).
#[derive(DeriveIden)]
enum User {
    Table,
    Id,
}

#[derive(DeriveIden)]
enum Organization {
    Table,
    Id,
    Name,
    Slug,
    Logo,
    CreatedAt,
    Metadata,
    OwnerId,
}

#[derive(DeriveIden)]
enum OrganizationRole {
    Table,
    Id,
    OrganizationId,
    Role,
    Permission,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum Member {
    Table,
    Id,
    OrganizationId,
    UserId,
    Role,
    CreatedAt,
    TeamId,
    IsDefault,
    CanCreateProjects,
    CanAccessToSSHKeys,
    CanCreateServices,
    CanDeleteProjects,
    CanDeleteServices,
    CanAccessToDocker,
    CanAccessToAPI,
    CanAccessToGitProviders,
    CanAccessToTraefikFiles,
    CanDeleteEnvironments,
    CanCreateEnvironments,
}

#[derive(DeriveIden)]
enum Invitation {
    Table,
    Id,
    OrganizationId,
    Email,
    Role,
    Status,
    ExpiresAt,
    InviterId,
    TeamId,
    CreatedAt,
}
