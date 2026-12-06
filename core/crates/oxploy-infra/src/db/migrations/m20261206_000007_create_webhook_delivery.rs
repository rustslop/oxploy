//! The webhook delivery history (P10.S05, GIT-019): the `webhook_delivery`
//! table and its two enums.
//!
//! One row for each delivery the public Git webhook routes of the API get.
//! A row says which host sent it, the event, and the repository, the branch
//! and the commit it named; how Oxploy took it (`webhook_delivery_status`:
//! carried out, rejected as not trusted, invalid, or failed on the side of
//! Oxploy), what it did (`webhook_delivery_outcome`) and the status Oxploy
//! answered. A delivery that no configured secret signed is recorded as well,
//! so that a push which deployed nothing is a thing a member can read.
//!
//! No body is kept: only what a row above names, cut short, of an
//! untrusted payload. The rows are kept within a retention limit that is
//! applied when a delivery is recorded.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TYPE \"webhook_delivery_status\" AS ENUM \
                 ('success', 'rejected', 'invalid', 'failed')",
            )
            .await?;
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TYPE \"webhook_delivery_outcome\" AS ENUM \
                 ('triggered', 'skipped', 'ignored', 'closed', 'pong', 'none')",
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(WebhookDelivery::Table)
                    .col(ColumnDef::new(WebhookDelivery::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(WebhookDelivery::Provider).text().not_null())
                    .col(ColumnDef::new(WebhookDelivery::Event).text().not_null())
                    .col(ColumnDef::new(WebhookDelivery::Repository).text())
                    .col(ColumnDef::new(WebhookDelivery::Branch).text())
                    .col(ColumnDef::new(WebhookDelivery::CommitSha).text())
                    .col(ColumnDef::new(WebhookDelivery::CommitMessage).text())
                    .col(
                        ColumnDef::new(WebhookDelivery::Status)
                            .custom(Alias::new("webhook_delivery_status"))
                            .not_null(),
                    )
                    .col(ColumnDef::new(WebhookDelivery::StatusCode).integer().not_null())
                    .col(
                        ColumnDef::new(WebhookDelivery::Outcome)
                            .custom(Alias::new("webhook_delivery_outcome"))
                            .not_null(),
                    )
                    .col(ColumnDef::new(WebhookDelivery::Deployed).integer().not_null().default(0))
                    .col(ColumnDef::new(WebhookDelivery::Message).text())
                    .col(
                        ColumnDef::new(WebhookDelivery::DeliveredAt)
                            .timestamp_with_time_zone()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("idx_webhook_delivery_delivered_at")
                    .table(WebhookDelivery::Table)
                    .col(WebhookDelivery::DeliveredAt)
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(WebhookDelivery::Table).to_owned()).await?;
        manager
            .get_connection()
            .execute_unprepared("DROP TYPE \"webhook_delivery_outcome\"")
            .await?;
        manager
            .get_connection()
            .execute_unprepared("DROP TYPE \"webhook_delivery_status\"")
            .await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum WebhookDelivery {
    Table,
    Id,
    Provider,
    Event,
    Repository,
    Branch,
    CommitSha,
    CommitMessage,
    Status,
    StatusCode,
    Outcome,
    Deployed,
    Message,
    DeliveredAt,
}
