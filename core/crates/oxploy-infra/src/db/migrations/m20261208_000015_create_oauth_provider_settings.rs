//! Encrypted per-provider social OAuth settings table (P14.S05, IAM-015).
//!
//! Stores one row per built-in OAuth provider (`github`, `google`, `azure`,
//! `authentik`, `clerk`, `zitadel`, `gitlab`, `bitbucket`, `discord`,
//! `infomaniak`). The full per-provider configuration (`client_id`,
//! `client_secret`, `base_url`, `tenant`, `redirect_uri`, `scopes`,
//! `custom_label`) is serialized as JSON and stored AES-256-GCM encrypted in
//! `config_encrypted` (`enc:...`) under `OXPLOY_DATA_KEY`.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(OauthProviderSetting::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(OauthProviderSetting::Id).string().not_null().primary_key())
                    .col(
                        ColumnDef::new(OauthProviderSetting::Provider)
                            .string()
                            .not_null()
                            .unique_key(),
                    )
                    .col(
                        ColumnDef::new(OauthProviderSetting::Enabled)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(OauthProviderSetting::ConfigEncrypted).text().not_null())
                    .col(ColumnDef::new(OauthProviderSetting::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(OauthProviderSetting::UpdatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(OauthProviderSetting::Table).if_exists().to_owned())
            .await
    }
}

#[derive(DeriveIden)]
enum OauthProviderSetting {
    Table,
    Id,
    Provider,
    Enabled,
    ConfigEncrypted,
    CreatedAt,
    UpdatedAt,
}
