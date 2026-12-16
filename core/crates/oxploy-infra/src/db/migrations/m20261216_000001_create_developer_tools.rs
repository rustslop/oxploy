//! The developer-tools tables (P22.S01 to P22.S06).
//!
//! Appended in one migration because the features share the audit, token
//! and group shapes: the data-editor query log, the npm registry and its
//! upstream cache, image scans, deployment screenshots, credential
//! checks, project groups, and plugins. A project group's services share
//! variables (P22.S05): a deploy reads
//! its group's variables under its own, through the member rows.
//!
//! Migrations are append-only; none of these tables is altered afterwards.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(DbQueryLog::Table)
                    .col(ColumnDef::new(DbQueryLog::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(DbQueryLog::Engine).text().not_null())
                    .col(ColumnDef::new(DbQueryLog::ResourceType).text().not_null())
                    .col(ColumnDef::new(DbQueryLog::ResourceId).text().not_null())
                    .col(ColumnDef::new(DbQueryLog::DatabaseName).text())
                    .col(ColumnDef::new(DbQueryLog::UserId).text().not_null())
                    .col(ColumnDef::new(DbQueryLog::Kind).text().not_null())
                    .col(ColumnDef::new(DbQueryLog::Command).text().not_null())
                    .col(ColumnDef::new(DbQueryLog::Access).text().not_null())
                    .col(ColumnDef::new(DbQueryLog::Status).text().not_null())
                    .col(ColumnDef::new(DbQueryLog::RowsReturned).integer())
                    .col(ColumnDef::new(DbQueryLog::RowsAffected).integer())
                    .col(ColumnDef::new(DbQueryLog::DurationMs).integer().not_null())
                    .col(ColumnDef::new(DbQueryLog::CreatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("db_query_log_resource_idx")
                    .table(DbQueryLog::Table)
                    .col(DbQueryLog::ResourceType)
                    .col(DbQueryLog::ResourceId)
                    .col(DbQueryLog::CreatedAt)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("db_query_log_user_idx")
                    .table(DbQueryLog::Table)
                    .col(DbQueryLog::UserId)
                    .col(DbQueryLog::CreatedAt)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(NpmPackage::Table)
                    .col(ColumnDef::new(NpmPackage::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(NpmPackage::Name).text().not_null())
                    .col(ColumnDef::new(NpmPackage::DistTags).text().not_null().default("{}"))
                    .col(ColumnDef::new(NpmPackage::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(NpmPackage::UpdatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("npm_package_name_idx")
                    .table(NpmPackage::Table)
                    .col(NpmPackage::Name)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(NpmPackageVersion::Table)
                    .col(ColumnDef::new(NpmPackageVersion::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(NpmPackageVersion::PackageName).text().not_null())
                    .col(ColumnDef::new(NpmPackageVersion::Version).text().not_null())
                    .col(ColumnDef::new(NpmPackageVersion::Manifest).text().not_null())
                    .col(ColumnDef::new(NpmPackageVersion::TarballPath).text().not_null())
                    .col(ColumnDef::new(NpmPackageVersion::Shasum).text().not_null())
                    .col(ColumnDef::new(NpmPackageVersion::Integrity).text().not_null())
                    .col(ColumnDef::new(NpmPackageVersion::TarballSize).big_integer().not_null())
                    .col(ColumnDef::new(NpmPackageVersion::Deprecated).text())
                    .col(ColumnDef::new(NpmPackageVersion::PublishedBy).text())
                    .col(ColumnDef::new(NpmPackageVersion::CreatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("npm_package_version_name_idx")
                    .table(NpmPackageVersion::Table)
                    .col(NpmPackageVersion::PackageName)
                    .col(NpmPackageVersion::Version)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("npm_package_version_pkg_idx")
                    .table(NpmPackageVersion::Table)
                    .col(NpmPackageVersion::PackageName)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(NpmToken::Table)
                    .col(ColumnDef::new(NpmToken::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(NpmToken::UserId).text().not_null())
                    .col(ColumnDef::new(NpmToken::Name).text().not_null())
                    .col(ColumnDef::new(NpmToken::TokenHash).text().not_null())
                    .col(ColumnDef::new(NpmToken::Access).text().not_null())
                    .col(ColumnDef::new(NpmToken::PackagePattern).text())
                    .col(ColumnDef::new(NpmToken::ExpiresAt).timestamp())
                    .col(ColumnDef::new(NpmToken::RevokedAt).timestamp())
                    .col(ColumnDef::new(NpmToken::LastUsedAt).timestamp())
                    .col(ColumnDef::new(NpmToken::CreatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("npm_token_hash_idx")
                    .table(NpmToken::Table)
                    .col(NpmToken::TokenHash)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("npm_token_user_idx")
                    .table(NpmToken::Table)
                    .col(NpmToken::UserId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(NpmUpstreamCache::Table)
                    .col(ColumnDef::new(NpmUpstreamCache::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(NpmUpstreamCache::PackageName).text().not_null())
                    .col(ColumnDef::new(NpmUpstreamCache::Version).text().not_null())
                    .col(ColumnDef::new(NpmUpstreamCache::Manifest).text())
                    .col(ColumnDef::new(NpmUpstreamCache::TarballPath).text())
                    .col(ColumnDef::new(NpmUpstreamCache::Etag).text())
                    .col(ColumnDef::new(NpmUpstreamCache::Integrity).text())
                    .col(ColumnDef::new(NpmUpstreamCache::Shasum).text())
                    .col(
                        ColumnDef::new(NpmUpstreamCache::Pinned)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(NpmUpstreamCache::TarballSize)
                            .big_integer()
                            .not_null()
                            .default(0),
                    )
                    .col(ColumnDef::new(NpmUpstreamCache::LastValidatedAt).timestamp())
                    .col(ColumnDef::new(NpmUpstreamCache::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(NpmUpstreamCache::UpdatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("npm_upstream_cache_name_idx")
                    .table(NpmUpstreamCache::Table)
                    .col(NpmUpstreamCache::PackageName)
                    .col(NpmUpstreamCache::Version)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(NpmUpstreamConfig::Table)
                    .col(ColumnDef::new(NpmUpstreamConfig::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(NpmUpstreamConfig::UpstreamUrl).text().not_null())
                    .col(
                        ColumnDef::new(NpmUpstreamConfig::Enabled)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .col(
                        ColumnDef::new(NpmUpstreamConfig::MaxCacheBytes)
                            .big_integer()
                            .not_null()
                            .default(524288000),
                    )
                    .col(
                        ColumnDef::new(NpmUpstreamConfig::PinnedVersions)
                            .text()
                            .not_null()
                            .default("[]"),
                    )
                    .col(ColumnDef::new(NpmUpstreamConfig::UpdatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(ImageScan::Table)
                    .col(ColumnDef::new(ImageScan::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(ImageScan::DeploymentId).text())
                    .col(ColumnDef::new(ImageScan::ApplicationId).text())
                    .col(ColumnDef::new(ImageScan::Image).text().not_null())
                    .col(ColumnDef::new(ImageScan::Scanner).text().not_null())
                    .col(ColumnDef::new(ImageScan::Status).text().not_null())
                    .col(ColumnDef::new(ImageScan::Summary).text())
                    .col(ColumnDef::new(ImageScan::Error).text())
                    .col(ColumnDef::new(ImageScan::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(ImageScan::FinishedAt).timestamp())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("image_scan_deployment_idx")
                    .table(ImageScan::Table)
                    .col(ImageScan::DeploymentId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("image_scan_application_idx")
                    .table(ImageScan::Table)
                    .col(ImageScan::ApplicationId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(DeploymentScreenshot::Table)
                    .col(ColumnDef::new(DeploymentScreenshot::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(DeploymentScreenshot::DeploymentId).text().not_null())
                    .col(ColumnDef::new(DeploymentScreenshot::Url).text().not_null())
                    .col(ColumnDef::new(DeploymentScreenshot::FilePath).text().not_null())
                    .col(ColumnDef::new(DeploymentScreenshot::Status).text().not_null())
                    .col(ColumnDef::new(DeploymentScreenshot::Error).text())
                    .col(ColumnDef::new(DeploymentScreenshot::CreatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("deployment_screenshot_deployment_idx")
                    .table(DeploymentScreenshot::Table)
                    .col(DeploymentScreenshot::DeploymentId)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(CredentialCheck::Table)
                    .col(ColumnDef::new(CredentialCheck::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(CredentialCheck::ResourceType).text().not_null())
                    .col(ColumnDef::new(CredentialCheck::ResourceId).text().not_null())
                    .col(ColumnDef::new(CredentialCheck::EnvKey).text().not_null())
                    .col(ColumnDef::new(CredentialCheck::Kind).text().not_null())
                    .col(ColumnDef::new(CredentialCheck::Confidence).text().not_null())
                    .col(ColumnDef::new(CredentialCheck::ValuePreview).text().not_null())
                    .col(ColumnDef::new(CredentialCheck::VerifiedStatus).text().not_null())
                    .col(ColumnDef::new(CredentialCheck::VerifiedDetail).text())
                    .col(ColumnDef::new(CredentialCheck::CheckedBy).text())
                    .col(ColumnDef::new(CredentialCheck::CheckedAt).timestamp())
                    .col(ColumnDef::new(CredentialCheck::CreatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("credential_check_resource_idx")
                    .table(CredentialCheck::Table)
                    .col(CredentialCheck::ResourceType)
                    .col(CredentialCheck::ResourceId)
                    .col(CredentialCheck::EnvKey)
                    .col(CredentialCheck::Kind)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(ProjectGroup::Table)
                    .col(ColumnDef::new(ProjectGroup::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(ProjectGroup::ProjectId).text().not_null())
                    .col(ColumnDef::new(ProjectGroup::Name).text().not_null())
                    .col(ColumnDef::new(ProjectGroup::RepositoryUrl).text())
                    .col(ColumnDef::new(ProjectGroup::Branch).text())
                    .col(ColumnDef::new(ProjectGroup::BuildPath).text())
                    .col(ColumnDef::new(ProjectGroup::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(ProjectGroup::UpdatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("project_group_project_name_idx")
                    .table(ProjectGroup::Table)
                    .col(ProjectGroup::ProjectId)
                    .col(ProjectGroup::Name)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(ProjectGroupMember::Table)
                    .col(ColumnDef::new(ProjectGroupMember::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(ProjectGroupMember::GroupId).text().not_null())
                    .col(ColumnDef::new(ProjectGroupMember::ApplicationId).text().not_null())
                    .col(ColumnDef::new(ProjectGroupMember::CreatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("project_group_member_app_idx")
                    .table(ProjectGroupMember::Table)
                    .col(ProjectGroupMember::ApplicationId)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("project_group_member_group_idx")
                    .table(ProjectGroupMember::Table)
                    .col(ProjectGroupMember::GroupId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(Plugin::Table)
                    .col(ColumnDef::new(Plugin::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(Plugin::Name).text().not_null())
                    .col(ColumnDef::new(Plugin::Version).text().not_null())
                    .col(ColumnDef::new(Plugin::Command).text().not_null())
                    .col(ColumnDef::new(Plugin::WorkingDir).text())
                    .col(ColumnDef::new(Plugin::Port).integer())
                    .col(ColumnDef::new(Plugin::Permissions).text().not_null())
                    .col(ColumnDef::new(Plugin::Routes).text().not_null())
                    .col(ColumnDef::new(Plugin::Enabled).boolean().not_null().default(false))
                    .col(ColumnDef::new(Plugin::Status).text().not_null())
                    .col(ColumnDef::new(Plugin::Error).text())
                    .col(ColumnDef::new(Plugin::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(Plugin::UpdatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("plugin_name_idx")
                    .table(Plugin::Table)
                    .col(Plugin::Name)
                    .unique()
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Plugin::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(ProjectGroupMember::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(ProjectGroup::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(CredentialCheck::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(DeploymentScreenshot::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(ImageScan::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(NpmUpstreamConfig::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(NpmUpstreamCache::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(NpmToken::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(NpmPackageVersion::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(NpmPackage::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(DbQueryLog::Table).to_owned()).await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum DbQueryLog {
    Table,
    Id,
    Engine,
    ResourceType,
    ResourceId,
    DatabaseName,
    UserId,
    Kind,
    Command,
    Access,
    Status,
    RowsReturned,
    RowsAffected,
    DurationMs,
    CreatedAt,
}

#[derive(DeriveIden)]
enum NpmPackage {
    Table,
    Id,
    Name,
    DistTags,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum NpmPackageVersion {
    Table,
    Id,
    PackageName,
    Version,
    Manifest,
    TarballPath,
    Shasum,
    Integrity,
    TarballSize,
    Deprecated,
    PublishedBy,
    CreatedAt,
}

#[derive(DeriveIden)]
enum NpmToken {
    Table,
    Id,
    UserId,
    Name,
    TokenHash,
    Access,
    PackagePattern,
    ExpiresAt,
    RevokedAt,
    LastUsedAt,
    CreatedAt,
}

#[derive(DeriveIden)]
enum NpmUpstreamCache {
    Table,
    Id,
    PackageName,
    Version,
    Manifest,
    TarballPath,
    Etag,
    Integrity,
    Shasum,
    Pinned,
    TarballSize,
    LastValidatedAt,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum NpmUpstreamConfig {
    Table,
    Id,
    UpstreamUrl,
    Enabled,
    MaxCacheBytes,
    PinnedVersions,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum ImageScan {
    Table,
    Id,
    DeploymentId,
    ApplicationId,
    Image,
    Scanner,
    Status,
    Summary,
    Error,
    CreatedAt,
    FinishedAt,
}

#[derive(DeriveIden)]
enum DeploymentScreenshot {
    Table,
    Id,
    DeploymentId,
    Url,
    FilePath,
    Status,
    Error,
    CreatedAt,
}

#[derive(DeriveIden)]
enum CredentialCheck {
    Table,
    Id,
    ResourceType,
    ResourceId,
    EnvKey,
    Kind,
    Confidence,
    ValuePreview,
    VerifiedStatus,
    VerifiedDetail,
    CheckedBy,
    CheckedAt,
    CreatedAt,
}

#[derive(DeriveIden)]
enum ProjectGroup {
    Table,
    Id,
    ProjectId,
    Name,
    RepositoryUrl,
    Branch,
    BuildPath,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum ProjectGroupMember {
    Table,
    Id,
    GroupId,
    ApplicationId,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Plugin {
    Table,
    Id,
    Name,
    Version,
    Command,
    WorkingDir,
    Port,
    Permissions,
    Routes,
    Enabled,
    Status,
    Error,
    CreatedAt,
    UpdatedAt,
}
