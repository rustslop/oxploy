//! Maps to: dokploy/drizzle/schema.ts — schedule, patch, rollback, audit_log,
//! ai, tag, project_tag, webServerSettings
//!
//! Creates miscellaneous tables for cron schedules, file patches, rollback
//! snapshots, audit logging, AI configuration, tagging, and global settings.

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── schedule ─────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Schedule::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Schedule::ScheduleId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Schedule::Name).text().not_null())
                    .col(ColumnDef::new(Schedule::Description).text())
                    .col(
                        ColumnDef::new(Schedule::CronExpression)
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Schedule::AppName).text().not_null())
                    .col(ColumnDef::new(Schedule::ServiceName).text())
                    .col(
                        ColumnDef::new(Schedule::ShellType)
                            .custom(Alias::new("shell_type"))
                            .not_null()
                            .default("bash"),
                    )
                    .col(
                        ColumnDef::new(Schedule::ScheduleType)
                            .custom(Alias::new("schedule_type"))
                            .not_null()
                            .default("application"),
                    )
                    .col(ColumnDef::new(Schedule::Command).text().not_null())
                    .col(ColumnDef::new(Schedule::Script).text())
                    .col(ColumnDef::new(Schedule::ApplicationId).text())
                    .col(ColumnDef::new(Schedule::ComposeId).text())
                    .col(ColumnDef::new(Schedule::ServerId).text())
                    .col(ColumnDef::new(Schedule::UserId).text())
                    .col(
                        ColumnDef::new(Schedule::Enabled)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(ColumnDef::new(Schedule::Timezone).text())
                    .col(
                        ColumnDef::new(Schedule::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;

        // ── patch ────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Patch::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Patch::PatchId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Patch::Type)
                            .custom(Alias::new("patch_type"))
                            .not_null()
                            .default("update"),
                    )
                    .col(ColumnDef::new(Patch::FilePath).text().not_null())
                    .col(
                        ColumnDef::new(Patch::Enabled)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(ColumnDef::new(Patch::Content).text().not_null())
                    .col(
                        ColumnDef::new(Patch::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(Patch::UpdatedAt).text())
                    .col(ColumnDef::new(Patch::ApplicationId).text())
                    .col(ColumnDef::new(Patch::ComposeId).text())
                    .to_owned(),
            )
            .await?;

        // Unique: (filePath, applicationId)
        manager
            .create_index(
                Index::create()
                    .name("patch_filePath_applicationId_key")
                    .table(Patch::Table)
                    .col(Patch::FilePath)
                    .col(Patch::ApplicationId)
                    .unique()
                    .to_owned(),
            )
            .await?;

        // Unique: (filePath, composeId)
        manager
            .create_index(
                Index::create()
                    .name("patch_filePath_composeId_key")
                    .table(Patch::Table)
                    .col(Patch::FilePath)
                    .col(Patch::ComposeId)
                    .unique()
                    .to_owned(),
            )
            .await?;

        // ── rollback ─────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Rollback::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Rollback::RollbackId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Rollback::DeploymentId).text().not_null())
                    .col(ColumnDef::new(Rollback::Version).integer().auto_increment())
                    .col(ColumnDef::new(Rollback::Image).text())
                    .col(
                        ColumnDef::new(Rollback::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(Rollback::FullContext)
                            .json_binary(),
                    )
                    .to_owned(),
            )
            .await?;

        // ── audit_log ────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(AuditLog::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(AuditLog::Id)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(AuditLog::OrganizationId).text())
                    .col(ColumnDef::new(AuditLog::UserId).text())
                    .col(
                        ColumnDef::new(AuditLog::UserEmail)
                            .text()
                            .not_null(),
                    )
                    .col(
                        ColumnDef::new(AuditLog::UserRole)
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(AuditLog::Action).text().not_null())
                    .col(
                        ColumnDef::new(AuditLog::ResourceType)
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(AuditLog::ResourceId).text())
                    .col(ColumnDef::new(AuditLog::ResourceName).text())
                    .col(ColumnDef::new(AuditLog::Metadata).text())
                    .col(
                        ColumnDef::new(AuditLog::CreatedAt)
                            .timestamp()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;

        // Indexes for audit_log
        manager
            .create_index(
                Index::create()
                    .name("auditLog_organizationId_idx")
                    .table(AuditLog::Table)
                    .col(AuditLog::OrganizationId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("auditLog_userId_idx")
                    .table(AuditLog::Table)
                    .col(AuditLog::UserId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("auditLog_createdAt_idx")
                    .table(AuditLog::Table)
                    .col(AuditLog::CreatedAt)
                    .to_owned(),
            )
            .await?;

        // ── ai ───────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Ai::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Ai::AiId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Ai::Name).text().not_null())
                    .col(ColumnDef::new(Ai::ApiUrl).text().not_null())
                    .col(ColumnDef::new(Ai::ApiKey).text().not_null())
                    .col(ColumnDef::new(Ai::Model).text().not_null())
                    .col(
                        ColumnDef::new(Ai::IsEnabled)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(ColumnDef::new(Ai::OrganizationId).text().not_null())
                    .col(
                        ColumnDef::new(Ai::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;

        // ── tag ──────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Tag::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Tag::TagId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Tag::Name).text().not_null())
                    .col(ColumnDef::new(Tag::Color).text())
                    .col(
                        ColumnDef::new(Tag::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(Tag::OrganizationId).text().not_null())
                    .to_owned(),
            )
            .await?;

        // Unique: (organizationId, name)
        manager
            .create_index(
                Index::create()
                    .name("tag_organizationId_name_key")
                    .table(Tag::Table)
                    .col(Tag::OrganizationId)
                    .col(Tag::Name)
                    .unique()
                    .to_owned(),
            )
            .await?;

        // ── project_tag ──────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(ProjectTag::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(ProjectTag::Id)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(ProjectTag::ProjectId).text().not_null())
                    .col(ColumnDef::new(ProjectTag::TagId).text().not_null())
                    .to_owned(),
            )
            .await?;

        // Unique: (projectId, tagId)
        manager
            .create_index(
                Index::create()
                    .name("project_tag_projectId_tagId_key")
                    .table(ProjectTag::Table)
                    .col(ProjectTag::ProjectId)
                    .col(ProjectTag::TagId)
                    .unique()
                    .to_owned(),
            )
            .await?;

        // ── webServerSettings ────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(WebServerSettings::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(WebServerSettings::Id)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(WebServerSettings::ServerIp).text())
                    .col(
                        ColumnDef::new(WebServerSettings::CertificateType)
                            .custom(Alias::new("certificate_type"))
                            .not_null()
                            .default("none"),
                    )
                    .col(
                        ColumnDef::new(WebServerSettings::Https)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(WebServerSettings::Host).text())
                    .col(ColumnDef::new(WebServerSettings::LetsEncryptEmail).text())
                    .col(ColumnDef::new(WebServerSettings::SshPrivateKey).text())
                    .col(
                        ColumnDef::new(WebServerSettings::EnableDockerCleanup)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(
                        ColumnDef::new(WebServerSettings::LogCleanupCron)
                            .text()
                            .default("0 0 * * *"),
                    )
                    .col(
                        ColumnDef::new(WebServerSettings::MetricsConfig)
                            .json_binary(),
                    )
                    .col(
                        ColumnDef::new(WebServerSettings::WhitelabelingConfig)
                            .json_binary(),
                    )
                    .col(
                        ColumnDef::new(WebServerSettings::CleanupCacheApplications)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(WebServerSettings::CleanupCacheOnPreviews)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(WebServerSettings::CleanupCacheOnCompose)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(WebServerSettings::CreatedAt)
                            .timestamp()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(WebServerSettings::UpdatedAt)
                            .timestamp()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(WebServerSettings::Table).to_owned())
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .name("project_tag_projectId_tagId_key")
                    .table(ProjectTag::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table(ProjectTag::Table).to_owned())
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .name("tag_organizationId_name_key")
                    .table(Tag::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table(Tag::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Ai::Table).to_owned())
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .name("auditLog_createdAt_idx")
                    .table(AuditLog::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .name("auditLog_userId_idx")
                    .table(AuditLog::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .name("auditLog_organizationId_idx")
                    .table(AuditLog::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table(AuditLog::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Rollback::Table).to_owned())
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .name("patch_filePath_composeId_key")
                    .table(Patch::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_index(
                Index::drop()
                    .name("patch_filePath_applicationId_key")
                    .table(Patch::Table)
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table(Patch::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Schedule::Table).to_owned())
            .await?;
        Ok(())
    }
}

// ── Identifiers ─────────────────────────────────────────────────────

#[derive(DeriveIden)]
enum Schedule {
    Table,
    ScheduleId,
    Name,
    Description,
    CronExpression,
    AppName,
    ServiceName,
    ShellType,
    ScheduleType,
    Command,
    Script,
    ApplicationId,
    ComposeId,
    ServerId,
    UserId,
    Enabled,
    Timezone,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Patch {
    Table,
    PatchId,
    Type,
    FilePath,
    Enabled,
    Content,
    CreatedAt,
    UpdatedAt,
    ApplicationId,
    ComposeId,
}

#[derive(DeriveIden)]
enum Rollback {
    Table,
    RollbackId,
    DeploymentId,
    Version,
    Image,
    CreatedAt,
    FullContext,
}

#[derive(DeriveIden)]
enum AuditLog {
    Table,
    Id,
    OrganizationId,
    UserId,
    UserEmail,
    UserRole,
    Action,
    ResourceType,
    ResourceId,
    ResourceName,
    Metadata,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Ai {
    Table,
    AiId,
    Name,
    ApiUrl,
    ApiKey,
    Model,
    IsEnabled,
    OrganizationId,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Tag {
    Table,
    TagId,
    Name,
    Color,
    CreatedAt,
    OrganizationId,
}

#[derive(DeriveIden)]
enum ProjectTag {
    Table,
    Id,
    ProjectId,
    TagId,
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
    Id,
    ServerIp,
    CertificateType,
    Https,
    Host,
    LetsEncryptEmail,
    SshPrivateKey,
    EnableDockerCleanup,
    LogCleanupCron,
    MetricsConfig,
    WhitelabelingConfig,
    CleanupCacheApplications,
    CleanupCacheOnPreviews,
    CleanupCacheOnCompose,
    CreatedAt,
    UpdatedAt,
}
