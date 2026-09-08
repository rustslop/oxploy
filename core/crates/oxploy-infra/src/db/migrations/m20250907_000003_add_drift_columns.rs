//! Schema drift columns (batch C of the schema-parity plan).
//!
//! Maps to: dokploy/packages/server/src/db/schema/{WebServerSettings,Server,
//! domains,backup,account(user,twoFactor),compose,github,Organization,Schedule,
//! Libsql}.ts
//!
//! Mirrors upstream drizzle migrations 0167_remoteServersOnly, 0168_enforceSSO,
//! 0169_schedule org-scoping (userId → organizationId), 0172_buildsConcurrency,
//! 0173 two_factor lockout columns, 0174_includeEncryptionKey, 0176_compose icon,
//! 0179_githubUrl, 0180_createEnvFile, 0182_default_role, 0183_domain enabled,
//! 0190_onboardingCompletedAt — folded into one append-only migration.
//! (Upstream 0166 schedule.description already exists in oxploy since
//! m20250511_000011; upstream 0187 role-permission backfill is out of plan
//! scope — oxploy models permissions differently.)

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── web_server_settings (upstream 0167 + 0168 + 0172) ────────
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .add_column(
                        ColumnDef::new(Alias::new("remoteServersOnly"))
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Alias::new("enforceSSO"))
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(
                        ColumnDef::new(Alias::new("buildsConcurrency"))
                            .integer()
                            .not_null()
                            .default(1),
                    )
                    .to_owned(),
            )
            .await?;

        // ── server (upstream 0172) ───────────────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .add_column(
                        ColumnDef::new(Alias::new("buildsConcurrency"))
                            .integer()
                            .not_null()
                            .default(1),
                    )
                    .to_owned(),
            )
            .await?;

        // ── domain (upstream 0183 + 0170) ────────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Domain::Table)
                    .add_column(
                        ColumnDef::new(Alias::new("enabled")).boolean().not_null().default(true),
                    )
                    .add_column(
                        ColumnDef::new(Alias::new("forwardAuthEnabled"))
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await?;

        // ── backup (upstream 0174) ───────────────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Backup::Table)
                    .add_column(
                        ColumnDef::new(Alias::new("includeEncryptionKey"))
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .to_owned(),
            )
            .await?;

        // ── two_factor (upstream 0173) ───────────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(TwoFactor::Table)
                    .add_column(
                        ColumnDef::new(Alias::new("verified")).boolean().not_null().default(true),
                    )
                    .add_column(
                        ColumnDef::new(Alias::new("failed_verification_count"))
                            .integer()
                            .not_null()
                            .default(0),
                    )
                    .add_column(ColumnDef::new(Alias::new("locked_until")).timestamp())
                    .to_owned(),
            )
            .await?;

        // ── compose (upstream 0176 + 0180) ───────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Compose::Table)
                    .add_column(ColumnDef::new(Alias::new("icon")).text())
                    .add_column(
                        ColumnDef::new(Alias::new("createEnvFile"))
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .to_owned(),
            )
            .await?;

        // ── github (upstream 0179) ───────────────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Github::Table)
                    .add_column(
                        ColumnDef::new(Alias::new("githubUrl"))
                            .text()
                            .not_null()
                            .default("https://github.com"),
                    )
                    .to_owned(),
            )
            .await?;

        // ── organization (upstream 0182) ─────────────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Organization::Table)
                    .add_column(ColumnDef::new(Alias::new("default_role")).text())
                    .to_owned(),
            )
            .await?;

        // ── user (upstream 0190, incl. backfill-only update) ─────────
        manager
            .alter_table(
                Table::alter()
                    .table(User::Table)
                    .add_column(ColumnDef::new(Alias::new("onboardingCompletedAt")).timestamp())
                    .to_owned(),
            )
            .await?;
        // Backfill only: existing users shouldn't see the onboarding wizard;
        // new users keep NULL so the wizard still shows (upstream comment).
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE \"user\" SET \"onboardingCompletedAt\" = now() \
                 WHERE \"onboardingCompletedAt\" IS NULL",
            )
            .await?;

        // ── libsql.description ───────────────────────────────────────
        // Upstream 0191 adds `description` to libsql, but oxploy's base
        // create (m20250511_000006) already provides the identical column
        // (nullable text) — re-adding it breaks fresh-DB runs, so the add
        // is intentionally omitted here.

        // ── schedule org-scoping (upstream 0169) ─────────────────────
        manager
            .alter_table(
                Table::alter()
                    .table(Schedule::Table)
                    .add_column(ColumnDef::new(Alias::new("organizationId")).text())
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Schedule::Table)
                    .add_foreign_key(
                        &TableForeignKey::new()
                            .name("schedule_organizationId_organization_id_fk")
                            .from_tbl(Schedule::Table)
                            .from_col(Alias::new("organizationId"))
                            .to_tbl(Organization::Table)
                            .to_col(Organization::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .to_owned(),
                    )
                    .to_owned(),
            )
            .await?;
        // Backfill: dokploy-server schedules get their owner's organization.
        // (Adapted from upstream 0169 to oxploy's `schedule_type` column name.)
        manager
            .get_connection()
            .execute_unprepared(
                "UPDATE \"schedule\" s SET \"organizationId\" = m.\"organization_id\" \
                 FROM \"member\" m \
                 WHERE s.\"schedule_type\" = 'dokploy-server' \
                 AND s.\"userId\" = m.\"user_id\" AND m.\"role\" = 'owner'",
            )
            .await?;
        manager
            .alter_table(
                Table::alter().table(Schedule::Table).drop_column(Alias::new("userId")).to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Drop in reverse creation order. NOTE: down() restores the raw
        // columns but cannot restore the `schedule.userId` DATA destroyed by
        // up() — that loss is intentional and mirrors upstream migration
        // 0169 (userId is superseded by organizationId, backfilled from
        // member owners above before the drop).
        manager
            .alter_table(
                Table::alter()
                    .table(Schedule::Table)
                    .add_column(ColumnDef::new(Alias::new("userId")).text())
                    .drop_column(Alias::new("organizationId"))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(User::Table)
                    .drop_column(Alias::new("onboardingCompletedAt"))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Organization::Table)
                    .drop_column(Alias::new("default_role"))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter().table(Github::Table).drop_column(Alias::new("githubUrl")).to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Compose::Table)
                    .drop_column(Alias::new("icon"))
                    .drop_column(Alias::new("createEnvFile"))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(TwoFactor::Table)
                    .drop_column(Alias::new("verified"))
                    .drop_column(Alias::new("failed_verification_count"))
                    .drop_column(Alias::new("locked_until"))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Backup::Table)
                    .drop_column(Alias::new("includeEncryptionKey"))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Domain::Table)
                    .drop_column(Alias::new("enabled"))
                    .drop_column(Alias::new("forwardAuthEnabled"))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(Server::Table)
                    .drop_column(Alias::new("buildsConcurrency"))
                    .to_owned(),
            )
            .await?;
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .drop_column(Alias::new("remoteServersOnly"))
                    .drop_column(Alias::new("enforceSSO"))
                    .drop_column(Alias::new("buildsConcurrency"))
                    .to_owned(),
            )
            .await?;
        Ok(())
    }
}

// ── Identifiers ─────────────────────────────────────────────────────
// Column names are upstream-verbatim (camelCase for service tables,
// snake_case for the better-auth-style auth tables) — multi-word only.

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
}

#[derive(DeriveIden)]
enum Server {
    Table,
}

#[derive(DeriveIden)]
enum Domain {
    Table,
}

#[derive(DeriveIden)]
enum Backup {
    Table,
}

#[derive(DeriveIden)]
enum TwoFactor {
    Table,
}

#[derive(DeriveIden)]
enum Compose {
    Table,
}

#[derive(DeriveIden)]
enum Github {
    Table,
}

/// Reference to the `organization` table (created in m20250511_000003).
#[derive(DeriveIden)]
enum Organization {
    Table,
    Id,
}

#[derive(DeriveIden)]
enum User {
    Table,
}

#[derive(DeriveIden)]
enum Schedule {
    Table,
}
