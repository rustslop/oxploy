//! Passkey instance toggle and short-lived WebAuthn challenge storage (P14.S08, IAM-021).
//!
//! - `web_server_settings.is_passkey_enabled`: instance-wide toggle controlling
//!   passkey registration, sign-in, and management.
//! - `passkey_challenge`: durable single-use storage for in-flight WebAuthn
//!   registration and authentication ceremonies.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .add_column(
                        ColumnDef::new(WebServerSettings::IsPasskeyEnabled)
                            .boolean()
                            .not_null()
                            .default(true),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(PasskeyChallenge::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(PasskeyChallenge::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(PasskeyChallenge::Kind).text().not_null())
                    .col(ColumnDef::new(PasskeyChallenge::UserId).text())
                    .col(ColumnDef::new(PasskeyChallenge::StateJson).text().not_null())
                    .col(ColumnDef::new(PasskeyChallenge::ExpiresAt).timestamp().not_null())
                    .col(ColumnDef::new(PasskeyChallenge::CreatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("passkey_challenge_expires_at_idx")
                    .table(PasskeyChallenge::Table)
                    .col(PasskeyChallenge::ExpiresAt)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop()
                    .name("passkey_challenge_expires_at_idx")
                    .table(PasskeyChallenge::Table)
                    .to_owned(),
            )
            .await?;

        manager.drop_table(Table::drop().table(PasskeyChallenge::Table).to_owned()).await?;

        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .drop_column(WebServerSettings::IsPasskeyEnabled)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
    IsPasskeyEnabled,
}

#[derive(DeriveIden)]
enum PasskeyChallenge {
    Table,
    Id,
    Kind,
    UserId,
    StateJson,
    ExpiresAt,
    CreatedAt,
}
