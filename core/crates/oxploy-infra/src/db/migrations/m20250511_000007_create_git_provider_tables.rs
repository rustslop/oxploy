//! Maps to: dokploy/drizzle/schema.ts — git_provider, github, gitlab, gitea, bitbucket
//!
//! Creates git provider configuration tables for all supported Git hosts.

#![allow(clippy::doc_markdown, clippy::too_many_lines, clippy::wildcard_imports)]

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // ── git_provider ─────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(GitProvider::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("gitProviderId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(GitProvider::Name).text().not_null())
                    .col(
                        ColumnDef::new(GitProvider::ProviderType)
                            .custom(Alias::new("git_provider_type"))
                            .not_null()
                            .default("github"),
                    )
                    .col(
                        ColumnDef::new(GitProvider::CreatedAt)
                            .text()
                            .not_null()
                            .default(Expr::current_timestamp()),
                    )
                    .col(ColumnDef::new(GitProvider::OrganizationId).text().not_null())
                    .col(ColumnDef::new(GitProvider::UserId).text().not_null())
                    .col(
                        ColumnDef::new(GitProvider::SharedWithOrganization)
                            .boolean()
                            .not_null()
                            .default(false),
                    )
                    .to_owned(),
            )
            .await?;

        // ── github ───────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Github::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("githubId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Github::GithubAppName).text())
                    .col(ColumnDef::new(Github::GithubAppId).integer())
                    .col(ColumnDef::new(Github::GithubClientId).text())
                    .col(ColumnDef::new(Github::GithubClientSecret).text())
                    .col(ColumnDef::new(Github::GithubInstallationId).text())
                    .col(ColumnDef::new(Github::GithubPrivateKey).text())
                    .col(ColumnDef::new(Github::GithubWebhookSecret).text())
                    .col(
                        ColumnDef::new(Alias::new("gitProviderId"))
                            .text()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        // ── gitlab ───────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Gitlab::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("gitlabId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Gitlab::GitlabUrl)
                            .text()
                            .not_null()
                            .default("https://gitlab.com"),
                    )
                    .col(ColumnDef::new(Gitlab::GitlabInternalUrl).text())
                    .col(ColumnDef::new(Gitlab::ApplicationId).text())
                    .col(ColumnDef::new(Gitlab::RedirectUri).text())
                    .col(ColumnDef::new(Gitlab::Secret).text())
                    .col(ColumnDef::new(Gitlab::AccessToken).text())
                    .col(ColumnDef::new(Gitlab::RefreshToken).text())
                    .col(ColumnDef::new(Gitlab::GroupName).text())
                    .col(ColumnDef::new(Gitlab::ExpiresAt).integer())
                    .col(
                        ColumnDef::new(Alias::new("gitProviderId"))
                            .text()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        // ── gitea ────────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Gitea::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("giteaId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(
                        ColumnDef::new(Gitea::GiteaUrl)
                            .text()
                            .not_null()
                            .default("https://gitea.com"),
                    )
                    .col(ColumnDef::new(Gitea::GiteaInternalUrl).text())
                    .col(ColumnDef::new(Gitea::RedirectUri).text())
                    .col(ColumnDef::new(Gitea::ClientId).text())
                    .col(ColumnDef::new(Gitea::ClientSecret).text())
                    .col(
                        ColumnDef::new(Alias::new("gitProviderId"))
                            .text()
                            .not_null(),
                    )
                    .col(ColumnDef::new(Gitea::AccessToken).text())
                    .col(ColumnDef::new(Gitea::RefreshToken).text())
                    .col(ColumnDef::new(Gitea::ExpiresAt).integer())
                    .col(
                        ColumnDef::new(Gitea::Scopes)
                            .text()
                            .default("repo,repo:status,read:user,read:org"),
                    )
                    .col(ColumnDef::new(Gitea::LastAuthenticatedAt).integer())
                    .to_owned(),
            )
            .await?;

        // ── bitbucket ────────────────────────────────────────────────
        manager
            .create_table(
                Table::create()
                    .table(Bitbucket::Table)
                    .if_not_exists()
                    .col(
                        ColumnDef::new(Alias::new("bitbucketId"))
                            .text()
                            .not_null()
                            .primary_key(),
                    )
                    .col(ColumnDef::new(Bitbucket::BitbucketUsername).text())
                    .col(ColumnDef::new(Bitbucket::BitbucketEmail).text())
                    .col(ColumnDef::new(Bitbucket::AppPassword).text())
                    .col(ColumnDef::new(Bitbucket::ApiToken).text())
                    .col(ColumnDef::new(Bitbucket::BitbucketWorkspaceName).text())
                    .col(
                        ColumnDef::new(Alias::new("gitProviderId"))
                            .text()
                            .not_null(),
                    )
                    .to_owned(),
            )
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_table(Table::drop().table(Bitbucket::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Gitea::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Gitlab::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Github::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(GitProvider::Table).to_owned())
            .await?;
        Ok(())
    }
}

// ── Identifiers ─────────────────────────────────────────────────────

#[derive(DeriveIden)]
enum GitProvider {
    Table,
    Name,
    ProviderType,
    CreatedAt,
    OrganizationId,
    UserId,
    SharedWithOrganization,
}

#[derive(DeriveIden)]
enum Github {
    Table,
    GithubAppName,
    GithubAppId,
    GithubClientId,
    GithubClientSecret,
    GithubInstallationId,
    GithubPrivateKey,
    GithubWebhookSecret,
}

#[derive(DeriveIden)]
enum Gitlab {
    Table,
    GitlabUrl,
    GitlabInternalUrl,
    ApplicationId,
    RedirectUri,
    Secret,
    AccessToken,
    RefreshToken,
    GroupName,
    ExpiresAt,
}

#[derive(DeriveIden)]
enum Gitea {
    Table,
    GiteaUrl,
    GiteaInternalUrl,
    RedirectUri,
    ClientId,
    ClientSecret,
    AccessToken,
    RefreshToken,
    ExpiresAt,
    Scopes,
    LastAuthenticatedAt,
}

#[derive(DeriveIden)]
enum Bitbucket {
    Table,
    BitbucketUsername,
    BitbucketEmail,
    AppPassword,
    ApiToken,
    BitbucketWorkspaceName,
}
