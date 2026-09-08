//! Maps to: dokploy/drizzle/schema.ts — registry, ssh-key, destination, backup, volume_backup, mount
//!
//! Creates infrastructure tables for registries, SSH keys, backup destinations,
//! database/compose backups, volume backups, and service mounts.

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── registry ─────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Registry::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(Alias::new("registryId")).text().not_null().primary_key())
                    .col(ColumnDef::new(Registry::RegistryName).text().not_null())
                    .col(ColumnDef::new(Registry::ImagePrefix).text())
                    .col(ColumnDef::new(Registry::Username).text().not_null())
                    .col(ColumnDef::new(Registry::Password).text().not_null())
                    .col(ColumnDef::new(Registry::RegistryUrl).text().not_null().default(""))
                    .col(
                        ColumnDef::new(Registry::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(
                        ColumnDef::new(Registry::RegistryType)
                            .custom(Alias::new("registry_type"))
                            .not_null()
                            .default("cloud"),
                    )
                    .col(ColumnDef::new(Registry::OrganizationId).text().not_null())
                    .to_owned(),
            )
            .await?;

        // ── ssh-key ──────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(SshKey::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(Alias::new("sshKeyId")).text().not_null().primary_key())
                    .col(ColumnDef::new(SshKey::PrivateKey).text().not_null().default(""))
                    .col(ColumnDef::new(SshKey::PublicKey).text().not_null())
                    .col(ColumnDef::new(SshKey::Name).text().not_null())
                    .col(ColumnDef::new(SshKey::Description).text())
                    .col(
                        ColumnDef::new(SshKey::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(SshKey::LastUsedAt).text())
                    .col(ColumnDef::new(SshKey::OrganizationId).text().not_null())
                    .to_owned(),
            )
            .await?;

        // ── destination ──────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Destination::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("destinationId")).text().not_null().primary_key(),
                    )
                    .col(ColumnDef::new(Destination::Name).text().not_null())
                    .col(ColumnDef::new(Destination::Provider).text())
                    .col(ColumnDef::new(Destination::AccessKey).text().not_null())
                    .col(ColumnDef::new(Destination::SecretAccessKey).text().not_null())
                    .col(ColumnDef::new(Destination::Bucket).text().not_null())
                    .col(ColumnDef::new(Destination::Region).text().not_null())
                    .col(ColumnDef::new(Destination::Endpoint).text().not_null())
                    .col(ColumnDef::new(Destination::AdditionalFlags).json())
                    .col(ColumnDef::new(Destination::OrganizationId).text().not_null())
                    .col(
                        ColumnDef::new(Destination::CreatedAt)
                            .timestamp()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .to_owned(),
            )
            .await?;

        // ── backup ───────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Backup::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(Alias::new("backupId")).text().not_null().primary_key())
                    .col(ColumnDef::new(Backup::AppName).text().not_null().unique_key())
                    .col(ColumnDef::new(Backup::Schedule).text().not_null())
                    .col(ColumnDef::new(Backup::Enabled).boolean())
                    .col(ColumnDef::new(Backup::Database).text().not_null())
                    .col(ColumnDef::new(Backup::Prefix).text().not_null())
                    .col(ColumnDef::new(Backup::ServiceName).text())
                    .col(ColumnDef::new(Alias::new("destinationId")).text().not_null())
                    .col(ColumnDef::new(Backup::KeepLatestCount).integer())
                    .col(
                        ColumnDef::new(Backup::BackupType)
                            .custom(Alias::new("backup_type"))
                            .not_null()
                            .default("database"),
                    )
                    .col(
                        ColumnDef::new(Backup::DatabaseType)
                            .custom(Alias::new("database_type"))
                            .not_null(),
                    )
                    .col(ColumnDef::new(Alias::new("composeId")).text())
                    .col(ColumnDef::new(Alias::new("postgresId")).text())
                    .col(ColumnDef::new(Alias::new("mariadbId")).text())
                    .col(ColumnDef::new(Alias::new("mysqlId")).text())
                    .col(ColumnDef::new(Alias::new("mongoId")).text())
                    .col(ColumnDef::new(Alias::new("libsqlId")).text())
                    .col(ColumnDef::new(Alias::new("userId")).text())
                    .col(ColumnDef::new(Backup::Metadata).json_binary())
                    .to_owned(),
            )
            .await?;

        // ── volume_backup ────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(VolumeBackup::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("volumeBackupId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(VolumeBackup::Name).text().not_null())
                    .col(ColumnDef::new(VolumeBackup::VolumeName).text().not_null())
                    .col(ColumnDef::new(VolumeBackup::Prefix).text().not_null())
                    .col(
                        ColumnDef::new(VolumeBackup::ServiceType)
                            .custom(Alias::new("service_type"))
                            .not_null()
                            .default("application"),
                    )
                    .col(ColumnDef::new(VolumeBackup::AppName).text().not_null())
                    .col(ColumnDef::new(VolumeBackup::ServiceName).text())
                    .col(ColumnDef::new(VolumeBackup::TurnOff).boolean().not_null().default(false))
                    .col(ColumnDef::new(VolumeBackup::CronExpression).text().not_null())
                    .col(ColumnDef::new(VolumeBackup::KeepLatestCount).integer())
                    .col(ColumnDef::new(VolumeBackup::Enabled).boolean())
                    .col(ColumnDef::new(Alias::new("applicationId")).text())
                    .col(ColumnDef::new(Alias::new("postgresId")).text())
                    .col(ColumnDef::new(Alias::new("mariadbId")).text())
                    .col(ColumnDef::new(Alias::new("mongoId")).text())
                    .col(ColumnDef::new(Alias::new("mysqlId")).text())
                    .col(ColumnDef::new(Alias::new("redisId")).text())
                    .col(ColumnDef::new(Alias::new("libsqlId")).text())
                    .col(ColumnDef::new(Alias::new("composeId")).text())
                    .col(
                        ColumnDef::new(VolumeBackup::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(Alias::new("destinationId")).text().not_null())
                    .to_owned(),
            )
            .await?;

        // ── mount ────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Mount::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(Alias::new("mountId")).text().not_null().primary_key())
                    .col(ColumnDef::new(Mount::Type).custom(Alias::new("mount_type")).not_null())
                    .col(ColumnDef::new(Mount::HostPath).text())
                    .col(ColumnDef::new(Mount::VolumeName).text())
                    .col(ColumnDef::new(Mount::FilePath).text())
                    .col(ColumnDef::new(Mount::Content).text())
                    .col(
                        ColumnDef::new(Mount::ServiceType)
                            .custom(Alias::new("service_type"))
                            .not_null()
                            .default("application"),
                    )
                    .col(ColumnDef::new(Mount::MountPath).text().not_null())
                    .col(ColumnDef::new(Alias::new("applicationId")).text())
                    .col(ColumnDef::new(Alias::new("composeId")).text())
                    .col(ColumnDef::new(Alias::new("libsqlId")).text())
                    .col(ColumnDef::new(Alias::new("mariadbId")).text())
                    .col(ColumnDef::new(Alias::new("mongoId")).text())
                    .col(ColumnDef::new(Alias::new("mysqlId")).text())
                    .col(ColumnDef::new(Alias::new("postgresId")).text())
                    .col(ColumnDef::new(Alias::new("redisId")).text())
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(Mount::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(VolumeBackup::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(Backup::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(Destination::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(SshKey::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(Registry::Table).to_owned()).await?;
        Ok(())
    }
}

// ── Identifiers ─────────────────────────────────────────────────────

#[derive(DeriveIden)]
enum Registry {
    Table,
    RegistryName,
    ImagePrefix,
    Username,
    Password,
    RegistryUrl,
    CreatedAt,
    RegistryType,
    OrganizationId,
}

#[derive(DeriveIden)]
enum SshKey {
    Table,
    PrivateKey,
    PublicKey,
    Name,
    Description,
    CreatedAt,
    LastUsedAt,
    OrganizationId,
}

#[derive(DeriveIden)]
enum Destination {
    Table,
    Name,
    Provider,
    AccessKey,
    SecretAccessKey,
    Bucket,
    Region,
    Endpoint,
    AdditionalFlags,
    OrganizationId,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Backup {
    Table,
    AppName,
    Schedule,
    Enabled,
    Database,
    Prefix,
    ServiceName,
    KeepLatestCount,
    BackupType,
    DatabaseType,
    Metadata,
}

#[derive(DeriveIden)]
enum VolumeBackup {
    Table,
    Name,
    VolumeName,
    Prefix,
    ServiceType,
    AppName,
    ServiceName,
    TurnOff,
    CronExpression,
    KeepLatestCount,
    Enabled,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Mount {
    Table,
    #[sea_orm(iden = "mount_type")]
    Type,
    HostPath,
    VolumeName,
    FilePath,
    Content,
    ServiceType,
    MountPath,
}
