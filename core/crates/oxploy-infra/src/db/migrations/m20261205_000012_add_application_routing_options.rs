//! Per-application routing options (P09.S03: PRX-014, PRX-015, PRX-016,
//! PRX-022): `force_https`, `www_redirect`, `gzip` and `add_path_prefix` on
//! `application`.
//!
//! Every default leaves an application as it was routed before this
//! migration: no redirect is added, no response is compressed and no prefix
//! is put on a request path. `www_redirect` is a Postgres enum type, like the
//! rest of the schema's closed sets.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("CREATE TYPE \"www_redirect\" AS ENUM ('none', 'www', 'non_www')")
            .await?;

        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .add_column(
                        ColumnDef::new(Application::ForceHttps).boolean().not_null().default(false),
                    )
                    .add_column(
                        ColumnDef::new(Application::WwwRedirect)
                            .custom(Alias::new("www_redirect"))
                            .not_null()
                            .default("none"),
                    )
                    .add_column(
                        ColumnDef::new(Application::Gzip).boolean().not_null().default(false),
                    )
                    .add_column(ColumnDef::new(Application::AddPathPrefix).text().null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(Application::Table)
                    .drop_column(Application::AddPathPrefix)
                    .drop_column(Application::Gzip)
                    .drop_column(Application::WwwRedirect)
                    .drop_column(Application::ForceHttps)
                    .to_owned(),
            )
            .await?;
        manager.get_connection().execute_unprepared("DROP TYPE \"www_redirect\"").await?;
        Ok(())
    }
}

#[derive(DeriveIden)]
enum Application {
    Table,
    ForceHttps,
    WwwRedirect,
    Gzip,
    AddPathPrefix,
}
