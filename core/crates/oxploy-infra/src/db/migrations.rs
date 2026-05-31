//! Database migrations for Oxploy.
//!
//! All migrations are append-only (per project convention rule 10).
//! Uses `sea_orm_migration` for schema management.

#![allow(missing_debug_implementations, missing_docs)]

pub use sea_orm_migration::prelude::*;

mod m20250511_000001_create_enums;
mod m20250511_000002_create_auth_tables;
mod m20250511_000003_create_org_tables;
mod m20250511_000004_create_project_tables;
mod m20250511_000005_create_service_tables;
mod m20250511_000006_create_database_service_tables;
mod m20250511_000007_create_git_provider_tables;
mod m20250511_000008_create_infra_tables;
mod m20250511_000009_create_networking_tables;
mod m20250511_000010_create_notification_tables;
mod m20250511_000011_create_misc_tables;
mod m20250514_000001_add_session_fields;
mod m20250514_000002_add_updated_at_columns;
mod m20250516_000001_add_oauth_columns_to_github_bitbucket;
mod m20250516_000002_create_custom_role_table;
mod m20250531_000001_add_incremental_backup_support;
mod m20250531_000002_add_tmpfs_mount_type;

/// Ordered list of all migrations.
pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m20250511_000001_create_enums::Migration),
            Box::new(m20250511_000002_create_auth_tables::Migration),
            Box::new(m20250511_000003_create_org_tables::Migration),
            Box::new(m20250511_000004_create_project_tables::Migration),
            Box::new(m20250511_000005_create_service_tables::Migration),
            Box::new(m20250511_000006_create_database_service_tables::Migration),
            Box::new(m20250511_000007_create_git_provider_tables::Migration),
            Box::new(m20250511_000008_create_infra_tables::Migration),
            Box::new(m20250511_000009_create_networking_tables::Migration),
            Box::new(m20250511_000010_create_notification_tables::Migration),
            Box::new(m20250511_000011_create_misc_tables::Migration),
            Box::new(m20250514_000001_add_session_fields::Migration),
            Box::new(m20250514_000002_add_updated_at_columns::Migration),
            Box::new(m20250516_000001_add_oauth_columns_to_github_bitbucket::Migration),
            Box::new(m20250516_000002_create_custom_role_table::Migration),
            Box::new(m20250531_000001_add_incremental_backup_support::Migration),
            Box::new(m20250531_000002_add_tmpfs_mount_type::Migration),
        ]
    }
}
