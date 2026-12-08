//! Account lifecycle columns on `user` and `web_server_settings` (P14.S03, IAM-026, IAM-027).
//!
//! - `user.force_password_reset`: when true, the user cannot access other API
//!   endpoints until they change their password.
//! - `web_server_settings.is_registration_enabled`: when false, public
//!   self-registration is rejected with 403 while first-admin setup and
//!   invitations still succeed.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(User::Table)
                    .add_column(
                        ColumnDef::new(User::ForcePasswordReset)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .add_column(
                        ColumnDef::new(WebServerSettings::IsRegistrationEnabled)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .drop_column(WebServerSettings::IsRegistrationEnabled)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter().table(User::Table).drop_column(User::ForcePasswordReset).to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum User {
    Table,
    ForcePasswordReset,
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
    IsRegistrationEnabled,
}
