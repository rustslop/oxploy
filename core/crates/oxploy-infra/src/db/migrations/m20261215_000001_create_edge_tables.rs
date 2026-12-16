//! The edge tables (P25.S01–S04): `edge_rule` (one row per project rule,
//! expression and action as JSON), `edge_settings` (one row per project:
//! fail-open choice, attack mode, signature mode, GeoIP file, asset
//! cache), `access_gate` (one sign-in gate per application) and
//! `edge_hit` (recorded matches: log-only rules, signatures, challenges,
//! gate denials, cache purges).

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(EdgeRule::Table)
                    .col(ColumnDef::new(EdgeRule::EdgeRuleId).text().not_null().primary_key())
                    .col(ColumnDef::new(EdgeRule::ProjectId).text().not_null())
                    .col(ColumnDef::new(EdgeRule::EnvironmentId).text())
                    .col(ColumnDef::new(EdgeRule::Name).text().not_null())
                    .col(ColumnDef::new(EdgeRule::Enabled).boolean().not_null().default(true))
                    .col(ColumnDef::new(EdgeRule::Mode).text().not_null().default("enforce"))
                    .col(ColumnDef::new(EdgeRule::Expression).json().not_null())
                    .col(ColumnDef::new(EdgeRule::Action).json().not_null())
                    .col(ColumnDef::new(EdgeRule::Position).integer().not_null().default(0))
                    .col(ColumnDef::new(EdgeRule::CreatedAt).text().not_null())
                    .col(ColumnDef::new(EdgeRule::UpdatedAt).text().not_null())
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("edge_rule_project_position_idx")
                    .table(EdgeRule::Table)
                    .col(EdgeRule::ProjectId)
                    .col(EdgeRule::Position)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(EdgeSettings::Table)
                    .col(
                        ColumnDef::new(EdgeSettings::EdgeSettingsId)
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(EdgeSettings::ProjectId).text().not_null())
                    .col(ColumnDef::new(EdgeSettings::FailOpen).boolean().not_null().default(true))
                    .col(
                        ColumnDef::new(EdgeSettings::AttackModeEnabled)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(EdgeSettings::AttackDifficulty)
                            .integer()
                            .not_null()
                            .default(14),
                    )
                    .col(
                        ColumnDef::new(EdgeSettings::SignatureMode)
                            .text()
                            .not_null()
                            .default("off"),
                    )
                    .col(ColumnDef::new(EdgeSettings::GeoipPath).text())
                    .col(
                        ColumnDef::new(EdgeSettings::CacheEnabled)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .col(
                        ColumnDef::new(EdgeSettings::CacheTtlSecs)
                            .integer()
                            .not_null()
                            .default(3600),
                    )
                    .col(
                        ColumnDef::new(EdgeSettings::CacheVersion)
                            .big_integer()
                            .not_null()
                            .default(0),
                    )
                    .col(ColumnDef::new(EdgeSettings::CreatedAt).text().not_null())
                    .col(ColumnDef::new(EdgeSettings::UpdatedAt).text().not_null())
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("edge_settings_project_idx")
                    .table(EdgeSettings::Table)
                    .col(EdgeSettings::ProjectId)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(AccessGate::Table)
                    .col(ColumnDef::new(AccessGate::AccessGateId).text().not_null().primary_key())
                    .col(ColumnDef::new(AccessGate::ApplicationId).text().not_null())
                    .col(ColumnDef::new(AccessGate::Enabled).boolean().not_null().default(true))
                    .col(ColumnDef::new(AccessGate::Mode).text().not_null().default("panel"))
                    .col(ColumnDef::new(AccessGate::ProviderId).text())
                    .col(ColumnDef::new(AccessGate::TeamDomain).text())
                    .col(ColumnDef::new(AccessGate::Audience).text())
                    .col(ColumnDef::new(AccessGate::AllowEmails).json().not_null())
                    .col(ColumnDef::new(AccessGate::AllowGroups).json().not_null())
                    .col(ColumnDef::new(AccessGate::CreatedAt).text().not_null())
                    .col(ColumnDef::new(AccessGate::UpdatedAt).text().not_null())
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("access_gate_application_idx")
                    .table(AccessGate::Table)
                    .col(AccessGate::ApplicationId)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(EdgeHit::Table)
                    .col(ColumnDef::new(EdgeHit::EdgeHitId).text().not_null().primary_key())
                    .col(ColumnDef::new(EdgeHit::ProjectId).text())
                    .col(ColumnDef::new(EdgeHit::ApplicationId).text())
                    .col(ColumnDef::new(EdgeHit::Kind).text().not_null())
                    .col(ColumnDef::new(EdgeHit::Name).text().not_null())
                    .col(ColumnDef::new(EdgeHit::Host).text())
                    .col(ColumnDef::new(EdgeHit::Path).text())
                    .col(ColumnDef::new(EdgeHit::ClientIp).text())
                    .col(ColumnDef::new(EdgeHit::Decision).text().not_null())
                    .col(ColumnDef::new(EdgeHit::CreatedAt).text().not_null())
                    .to_owned(),
            )
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("edge_hit_project_created_idx")
                    .table(EdgeHit::Table)
                    .col(EdgeHit::ProjectId)
                    .col(EdgeHit::CreatedAt)
                    .to_owned(),
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(EdgeRule::Table).if_exists().to_owned()).await?;
        manager.drop_table(Table::drop().table(EdgeSettings::Table).if_exists().to_owned()).await?;
        manager.drop_table(Table::drop().table(AccessGate::Table).if_exists().to_owned()).await?;
        manager.drop_table(Table::drop().table(EdgeHit::Table).if_exists().to_owned()).await
    }
}

#[derive(DeriveIden)]
enum EdgeRule {
    Table,
    EdgeRuleId,
    ProjectId,
    EnvironmentId,
    Name,
    Enabled,
    Mode,
    Expression,
    Action,
    Position,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum EdgeSettings {
    Table,
    EdgeSettingsId,
    ProjectId,
    FailOpen,
    AttackModeEnabled,
    AttackDifficulty,
    SignatureMode,
    GeoipPath,
    CacheEnabled,
    CacheTtlSecs,
    CacheVersion,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum AccessGate {
    Table,
    AccessGateId,
    ApplicationId,
    Enabled,
    Mode,
    ProviderId,
    TeamDomain,
    Audience,
    AllowEmails,
    AllowGroups,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum EdgeHit {
    Table,
    EdgeHitId,
    ProjectId,
    ApplicationId,
    Kind,
    Name,
    Host,
    Path,
    ClientIp,
    Decision,
    CreatedAt,
}
