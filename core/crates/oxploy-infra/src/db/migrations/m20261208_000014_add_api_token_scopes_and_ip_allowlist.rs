//! API token scopes, expiry-warning tracking, and API IP allow-list columns
//! (P14.S04, IAM-012, IAM-013, IAM-029).
//!
//! - `apikey.scopes`: JSONB array of token scopes (`read`, `read:sensitive`,
//!   `write`, `deploy`, `root`). Existing tokens are backfilled to `["root"]`
//!   with `legacy_root_warning = true`.
//! - `apikey.legacy_root_warning`: flags pre-scope tokens granted `root` for
//!   backwards compatibility so responses and logs warn operators to narrow or
//!   rotate them.
//! - `apikey.expiration_warning_sent_at`: timestamp when the 7-day expiry
//!   warning notification (`NotificationEvent::ApiTokenExpiring`) was emitted.
//! - `web_server_settings.api_allowed_ips`: optional JSONB array of IPv4/IPv6
//!   addresses or CIDR ranges permitted to authenticate with API tokens.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Apikey::Table)
                    .add_column(ColumnDef::new(Apikey::Scopes).json_binary().null())
                    .add_column(
                        ColumnDef::new(Apikey::LegacyRootWarning)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .add_column(ColumnDef::new(Apikey::ExpirationWarningSentAt).timestamp().null())
                    .to_owned(),
            )
            .await?;

        // Existing pre-scope tokens keep full compatibility with `root` and
        // receive a warning until rotated or narrowed (IAM-012).
        manager
            .get_connection()
            .execute_unprepared(
                r#"UPDATE "apikey" SET "scopes" = '["root"]'::jsonb, "legacy_root_warning" = TRUE WHERE "scopes" IS NULL"#,
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(WebServerSettings::Table)
                    .add_column(
                        ColumnDef::new(WebServerSettings::ApiAllowedIps).json_binary().null(),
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
                    .drop_column(WebServerSettings::ApiAllowedIps)
                    .to_owned(),
            )
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Apikey::Table)
                    .drop_column(Apikey::ExpirationWarningSentAt)
                    .drop_column(Apikey::LegacyRootWarning)
                    .drop_column(Apikey::Scopes)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum Apikey {
    Table,
    Scopes,
    LegacyRootWarning,
    ExpirationWarningSentAt,
}

#[derive(DeriveIden)]
enum WebServerSettings {
    Table,
    ApiAllowedIps,
}
