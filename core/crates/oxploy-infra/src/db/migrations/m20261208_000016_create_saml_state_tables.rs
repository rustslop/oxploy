//! SAML 2.0 pending AuthnRequest and replay cache tables (P14.S06, IAM-017).
//!
//! - `saml_pending_request`: stores SP-initiated `AuthnRequest` correlation
//!   state (request ID, opaque <= 80-byte `RelayState`, expected IdP entity ID,
//!   ACS endpoint metadata, optional authenticated link user ID) with atomic
//!   single-use `consumed_at` marking.
//! - `saml_replay_entry`: durable SAML replay cache keyed by
//!   `"{provider_id}:{replay_key}"` retaining every consumed `ResponseId` and
//!   `AssertionId` until its `NotOnOrAfter` + clock-skew deadline.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(SamlPendingRequest::Table)
                    .if_not_exists()
                    .col(ColumnDef::new(SamlPendingRequest::Id).string().not_null().primary_key())
                    .col(ColumnDef::new(SamlPendingRequest::ProviderId).string().not_null())
                    .col(
                        ColumnDef::new(SamlPendingRequest::RequestId)
                            .string()
                            .not_null()
                            .unique_key(),
                    )
                    .col(
                        ColumnDef::new(SamlPendingRequest::RelayState)
                            .string()
                            .not_null()
                            .unique_key(),
                    )
                    .col(ColumnDef::new(SamlPendingRequest::IdpEntityId).text().not_null())
                    .col(ColumnDef::new(SamlPendingRequest::AcsUrl).text().not_null())
                    .col(ColumnDef::new(SamlPendingRequest::AcsBinding).string().not_null())
                    .col(ColumnDef::new(SamlPendingRequest::ExpectedBinding).string().not_null())
                    .col(ColumnDef::new(SamlPendingRequest::RequestBinding).string().null())
                    .col(ColumnDef::new(SamlPendingRequest::AcsIndex).integer().null())
                    .col(
                        ColumnDef::new(SamlPendingRequest::AcsIsDefault)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(ColumnDef::new(SamlPendingRequest::LinkUserId).string().null())
                    .col(ColumnDef::new(SamlPendingRequest::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(SamlPendingRequest::ExpiresAt).timestamp().not_null())
                    .col(ColumnDef::new(SamlPendingRequest::ConsumedAt).timestamp().null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_saml_pending_request_provider_expires")
                    .table(SamlPendingRequest::Table)
                    .col(SamlPendingRequest::ProviderId)
                    .col(SamlPendingRequest::ExpiresAt)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(SamlReplayEntry::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(SamlReplayEntry::CacheKey).string().not_null().primary_key(),
                    )
                    .col(ColumnDef::new(SamlReplayEntry::ProviderId).string().not_null())
                    .col(ColumnDef::new(SamlReplayEntry::ExpiresAt).timestamp().not_null())
                    .col(ColumnDef::new(SamlReplayEntry::CreatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .if_not_exists()
                    .name("idx_saml_replay_entry_expires_at")
                    .table(SamlReplayEntry::Table)
                    .col(SamlReplayEntry::ExpiresAt)
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(SamlReplayEntry::Table).if_exists().to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(SamlPendingRequest::Table).if_exists().to_owned())
            .await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum SamlPendingRequest {
    Table,
    Id,
    ProviderId,
    RequestId,
    RelayState,
    IdpEntityId,
    AcsUrl,
    AcsBinding,
    ExpectedBinding,
    RequestBinding,
    AcsIndex,
    AcsIsDefault,
    LinkUserId,
    CreatedAt,
    ExpiresAt,
    ConsumedAt,
}

#[derive(DeriveIden)]
enum SamlReplayEntry {
    Table,
    CacheKey,
    ProviderId,
    ExpiresAt,
    CreatedAt,
}
