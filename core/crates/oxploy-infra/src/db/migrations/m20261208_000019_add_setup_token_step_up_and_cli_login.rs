//! The first-run setup token, step-up confirmation and CLI sign-in requests (P14.S11, IAM-035 to IAM-037).
//!
//! - `web_server_settings.is_step_up_required`: whether a session must confirm
//!   again before a destructive request.
//! - `setup_token`: the one token a fresh panel shows once, by its hash.
//! - `step_up_grant`: the short-lived grants of a confirmation.
//! - `cli_login_request`: one `oxploy login` run, waiting for the browser.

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
                        ColumnDef::new(WebServerSettings::IsStepUpRequired)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(SetupToken::Table)
                    .col(ColumnDef::new(SetupToken::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(SetupToken::TokenHash).text().not_null())
                    .col(ColumnDef::new(SetupToken::CreatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(StepUpGrant::Table)
                    .col(ColumnDef::new(StepUpGrant::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(StepUpGrant::UserId).text().not_null())
                    .col(ColumnDef::new(StepUpGrant::TokenHash).text().not_null())
                    .col(ColumnDef::new(StepUpGrant::ExpiresAt).timestamp().not_null())
                    .col(ColumnDef::new(StepUpGrant::CreatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("step_up_grant_token_hash_idx")
                    .table(StepUpGrant::Table)
                    .col(StepUpGrant::TokenHash)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("step_up_grant_expires_at_idx")
                    .table(StepUpGrant::Table)
                    .col(StepUpGrant::ExpiresAt)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(CliLoginRequest::Table)
                    .col(ColumnDef::new(CliLoginRequest::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(CliLoginRequest::UserCode).text().not_null())
                    .col(ColumnDef::new(CliLoginRequest::DeviceCodeHash).text().not_null())
                    .col(ColumnDef::new(CliLoginRequest::DeviceName).text().not_null())
                    .col(
                        ColumnDef::new(CliLoginRequest::Scopes)
                            .json_binary()
                            .not_null()
                            .default(Expr::val("[]")),
                    )
                    .col(ColumnDef::new(CliLoginRequest::ExpiresInDays).integer())
                    .col(
                        ColumnDef::new(CliLoginRequest::Status)
                            .text()
                            .not_null()
                            .default("pending"),
                    )
                    .col(ColumnDef::new(CliLoginRequest::ApprovedBy).text())
                    .col(ColumnDef::new(CliLoginRequest::ApiKeyId).text())
                    .col(ColumnDef::new(CliLoginRequest::ClientIp).text())
                    .col(ColumnDef::new(CliLoginRequest::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(CliLoginRequest::ExpiresAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("cli_login_request_device_code_hash_idx")
                    .table(CliLoginRequest::Table)
                    .col(CliLoginRequest::DeviceCodeHash)
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("cli_login_request_expires_at_idx")
                    .table(CliLoginRequest::Table)
                    .col(CliLoginRequest::ExpiresAt)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(CliLoginRequest::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(StepUpGrant::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(SetupToken::Table).to_owned()).await?;
        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .drop_column(WebServerSettings::IsStepUpRequired)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
    IsStepUpRequired,
}

#[derive(DeriveIden)]
enum SetupToken {
    Table,
    Id,
    TokenHash,
    CreatedAt,
}

#[derive(DeriveIden)]
enum StepUpGrant {
    Table,
    Id,
    UserId,
    TokenHash,
    ExpiresAt,
    CreatedAt,
}

#[derive(DeriveIden)]
enum CliLoginRequest {
    Table,
    Id,
    UserCode,
    DeviceCodeHash,
    DeviceName,
    Scopes,
    ExpiresInDays,
    Status,
    ApprovedBy,
    ApiKeyId,
    ClientIp,
    CreatedAt,
    ExpiresAt,
}
