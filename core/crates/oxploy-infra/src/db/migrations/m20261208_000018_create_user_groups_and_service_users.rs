//! Groups that hold permissions and capabilities, and service users (P14.S10, IAM-032 to IAM-034).
//!
//! - `user_group`: a group of an organization, with its permissions and
//!   capabilities. Each organization has one row with `is_everyone = true`.
//! - `user_group_member`: a user in a group.
//! - `service_user`: the `user` rows that are service users, which own API
//!   keys and cannot sign in.
//!
//! Every organization that exists when this runs gets its `everyone` group,
//! holding what a member could read before capabilities existed.

use oxploy_domain::groups::{EVERYONE_GROUP_NAME, default_everyone_capabilities};
use sea_orm_migration::prelude::*;
use sea_orm_migration::sea_orm::{DatabaseBackend, Statement};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(UserGroup::Table)
                    .col(ColumnDef::new(UserGroup::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(UserGroup::OrganizationId).text().not_null())
                    .col(ColumnDef::new(UserGroup::Name).text().not_null())
                    .col(ColumnDef::new(UserGroup::Description).text())
                    .col(ColumnDef::new(UserGroup::IsEveryone).boolean().not_null().default(false))
                    .col(
                        ColumnDef::new(UserGroup::Permissions)
                            .json_binary()
                            .not_null()
                            .default(Expr::val("[]")),
                    )
                    .col(
                        ColumnDef::new(UserGroup::Capabilities)
                            .json_binary()
                            .not_null()
                            .default(Expr::val("[]")),
                    )
                    .col(ColumnDef::new(UserGroup::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(UserGroup::UpdatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("user_group_organization_name_idx")
                    .table(UserGroup::Table)
                    .col(UserGroup::OrganizationId)
                    .col(UserGroup::Name)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(UserGroupMember::Table)
                    .col(ColumnDef::new(UserGroupMember::GroupId).text().not_null())
                    .col(ColumnDef::new(UserGroupMember::UserId).text().not_null())
                    .col(ColumnDef::new(UserGroupMember::CreatedAt).timestamp().not_null())
                    .primary_key(
                        Index::create().col(UserGroupMember::GroupId).col(UserGroupMember::UserId),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk_user_group_member_group")
                            .from(UserGroupMember::Table, UserGroupMember::GroupId)
                            .to(UserGroup::Table, UserGroup::Id)
                            .on_delete(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("user_group_member_user_idx")
                    .table(UserGroupMember::Table)
                    .col(UserGroupMember::UserId)
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(ServiceUser::Table)
                    .col(ColumnDef::new(ServiceUser::UserId).text().not_null().primary_key())
                    .col(ColumnDef::new(ServiceUser::OrganizationId).text().not_null())
                    .col(ColumnDef::new(ServiceUser::Description).text())
                    .col(ColumnDef::new(ServiceUser::CreatedBy).text().not_null())
                    .col(ColumnDef::new(ServiceUser::CreatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        backfill_everyone_groups(manager).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(ServiceUser::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(UserGroupMember::Table).to_owned()).await?;
        manager.drop_table(Table::drop().table(UserGroup::Table).to_owned()).await
    }
}

/// Give every organization that has none its `everyone` group. The id is
/// built from the id of the organization, so the statement can run twice.
async fn backfill_everyone_groups(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    let capabilities = default_everyone_capabilities().to_json().to_string();
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        r#"
        INSERT INTO "user_group"
            ("id", "organization_id", "name", "is_everyone", "permissions", "capabilities",
             "created_at", "updated_at")
        SELECT 'everyone:' || o."id", o."id", $1, true, '[]'::jsonb, $2::jsonb, now(), now()
        FROM "organization" o
        WHERE NOT EXISTS (
            SELECT 1 FROM "user_group" g
            WHERE g."organization_id" = o."id" AND g."is_everyone" = true
        )
        "#,
        [EVERYONE_GROUP_NAME.into(), capabilities.into()],
    );
    manager.get_connection().execute(statement).await?;
    Ok(())
}

#[derive(DeriveIden)]
enum UserGroup {
    Table,
    Id,
    OrganizationId,
    Name,
    Description,
    IsEveryone,
    Permissions,
    Capabilities,
    CreatedAt,
    UpdatedAt,
}

#[derive(DeriveIden)]
enum UserGroupMember {
    Table,
    GroupId,
    UserId,
    CreatedAt,
}

#[derive(DeriveIden)]
enum ServiceUser {
    Table,
    UserId,
    OrganizationId,
    Description,
    CreatedBy,
    CreatedAt,
}
