//! Enforces one `two_factor` row per user (J-1 fix, run 6).
//!
//! `enroll_2fa` used to blind-insert a second row on re-enrollment and the
//! lookup used `.one()` without ORDER BY, so BOTH generations (old TOTP
//! secret + old recovery codes and the new ones) stayed valid after a
//! disable → re-enroll rotation. This migration:
//! 1. deduplicates existing rows (keeps the newest per user — ULIDs are
//!    time-ordered, so `max(id)` is the latest generation), and
//! 2. adds a unique constraint on `user_id` so a duplicate insert now fails
//!    loudly instead of silently resurrecting dead credentials.
//!
//! No upstream drizzle counterpart: upstream keeps at most one row per user
//! by construction; the constraint just pins that invariant in the schema.

#![allow(clippy::doc_markdown, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Fix-forward dedupe: drop every superseded generation per user.
        manager
            .get_connection()
            .execute_unprepared(
                r#"DELETE FROM "two_factor" AS old
                   USING "two_factor" AS newest
                   WHERE old."user_id" = newest."user_id"
                     AND old."id" < newest."id""#,
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("two_factor_user_id_unique")
                    .table(TwoFactor::Table)
                    .col(TwoFactor::UserId)
                    .unique()
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(
                Index::drop().name("two_factor_user_id_unique").table(TwoFactor::Table).to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum TwoFactor {
    Table,
    UserId,
}
