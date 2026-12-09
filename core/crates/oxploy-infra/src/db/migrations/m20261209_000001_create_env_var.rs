//! The `env_var` table: one record per environment variable (P15.S02, ENV-005 to ENV-009).
//!
//! The table comes first. Then the `env` blobs that applications and composes
//! already have: each line becomes a record of its resource, in the order of
//! the lines, with every flag as it was before this table (built with the
//! application and given to its container). The `preview_env` of an
//! application becomes the records of its preview overlay. The blob columns
//! stay, because other code reads them: a write through the variable routes
//! stores the records and writes the blob back from them.
//!
//! A value is sealed with `OXPLOY_DATA_KEY` while the process has one, and
//! stored as it is while it has none, which is what the API does with no key.
//! A value that is already sealed stays as it is. [`records`] does the reading
//! of a blob apart from any database, so the round trip can be checked on
//! blobs written before this table.

use oxploy_domain::env::parse_stored_env;
use sea_orm::{ConnectionTrait, DbBackend, DbErr, Statement};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// The prefix of a value sealed with the data key.
const ENC_PREFIX: &str = "enc:";

/// The `env` blobs that become records: the table, its key column, the blob
/// column, the `resource_type` of a record, and whether the blob is the
/// preview overlay.
const BLOBS: [(&str, &str, &str, &str, bool); 3] = [
    ("application", "applicationId", "env", "application", false),
    ("application", "applicationId", "preview_env", "application", true),
    ("compose", "composeId", "env", "compose", false),
];

/// The lines of a blob as one pair per key, in the order of the lines. A key
/// the blob names twice keeps its last value, as a deploy reads it.
fn lines(blob: &str) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for (key, value) in parse_stored_env(blob) {
        match pairs.iter().position(|(name, _)| *name == key) {
            Some(at) => pairs[at].1 = value,
            None => pairs.push((key, value)),
        }
    }
    pairs
}

/// What a blob becomes: the name, the sealed value and the place in the list
/// of each of its lines.
///
/// # Errors
///
/// [`DbErr::Custom`] when the data key cannot seal a value.
fn records(blob: &str, key: Option<&[u8]>) -> Result<Vec<(String, String, i32)>, DbErr> {
    lines(blob)
        .into_iter()
        .enumerate()
        .map(|(position, (name, value))| {
            let sealed = match key {
                Some(key) if !value.starts_with(ENC_PREFIX) => oxploy_auth::encrypt(key, &value)
                    .map(|ciphertext| format!("{ENC_PREFIX}{ciphertext}"))
                    .map_err(|e| DbErr::Custom(format!("cannot seal the value of {name}: {e}")))?,
                _ => value,
            };
            Ok((name, sealed, <i32 as TryFrom<usize>>::try_from(position).unwrap_or(i32::MAX)))
        })
        .collect()
}

/// The data key of the process that runs the migration, when it has a usable
/// one.
fn data_key() -> Option<Vec<u8>> {
    let hex = std::env::var("OXPLOY_DATA_KEY").ok()?;
    oxploy_auth::parse_key(&hex).ok().filter(|key| key.len() == 32)
}

/// Copy the blobs of [`BLOBS`] into the table. A blob that holds no variable
/// makes no record.
async fn copy_blobs(db: &impl ConnectionTrait, key: Option<&[u8]>) -> Result<(), DbErr> {
    let backend = db.get_database_backend();
    let placeholder = |number: usize| match backend {
        DbBackend::Postgres => format!("${number}"),
        _ => "?".to_owned(),
    };
    let placeholders = (1..=11).map(placeholder).collect::<Vec<_>>().join(", ");
    let insert = format!(
        r#"INSERT INTO "env_var" ("id", "resource_type", "resource_id", "key", "value", \
         "is_build_time", "is_runtime", "is_multiline", "is_literal", "is_preview", \
         "sort_order", "created_at", "updated_at") VALUES ({placeholders}, CURRENT_TIMESTAMP, \
         CURRENT_TIMESTAMP)"#
    );
    for (table, key_column, env_column, resource_type, preview) in BLOBS {
        let select = format!(
            r#"SELECT "{key_column}" AS id, "{env_column}" AS env FROM "{table}" WHERE "{env_column}" IS NOT NULL"#
        );
        let rows = db.query_all(Statement::from_string(backend, select)).await?;
        for row in rows {
            let id: String = row.try_get("", "id")?;
            let blob: String = row.try_get("", "env")?;
            for (name, value, sort_order) in records(&blob, key)? {
                let values: Vec<sea_orm::Value> = vec![
                    ulid::Ulid::new().to_string().into(),
                    resource_type.into(),
                    id.clone().into(),
                    name.into(),
                    value.into(),
                    true.into(),
                    true.into(),
                    false.into(),
                    false.into(),
                    preview.into(),
                    sort_order.into(),
                ];
                db.execute(Statement::from_sql_and_values(backend, insert.clone(), values)).await?;
            }
        }
    }
    Ok(())
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(EnvVar::Table)
                    .col(ColumnDef::new(EnvVar::Id).text().not_null().primary_key())
                    .col(ColumnDef::new(EnvVar::ResourceType).text().not_null())
                    .col(ColumnDef::new(EnvVar::ResourceId).text().not_null())
                    .col(ColumnDef::new(EnvVar::Key).text().not_null())
                    .col(ColumnDef::new(EnvVar::Value).text().not_null())
                    .col(ColumnDef::new(EnvVar::IsBuildTime).boolean().not_null().default(true))
                    .col(ColumnDef::new(EnvVar::IsRuntime).boolean().not_null().default(true))
                    .col(ColumnDef::new(EnvVar::IsMultiline).boolean().not_null().default(false))
                    .col(ColumnDef::new(EnvVar::IsLiteral).boolean().not_null().default(false))
                    .col(ColumnDef::new(EnvVar::IsPreview).boolean().not_null().default(false))
                    .col(ColumnDef::new(EnvVar::SortOrder).integer().not_null().default(0))
                    .col(ColumnDef::new(EnvVar::CreatedAt).timestamp().not_null())
                    .col(ColumnDef::new(EnvVar::UpdatedAt).timestamp().not_null())
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("env_var_resource_key_idx")
                    .table(EnvVar::Table)
                    .col(EnvVar::ResourceType)
                    .col(EnvVar::ResourceId)
                    .col(EnvVar::Key)
                    .col(EnvVar::IsPreview)
                    .unique()
                    .to_owned(),
            )
            .await?;

        manager
            .create_index(
                Index::create()
                    .name("env_var_resource_idx")
                    .table(EnvVar::Table)
                    .col(EnvVar::ResourceType)
                    .col(EnvVar::ResourceId)
                    .col(EnvVar::IsPreview)
                    .col(EnvVar::SortOrder)
                    .to_owned(),
            )
            .await?;

        let key = data_key();
        copy_blobs(manager.get_connection(), key.as_deref()).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_table(Table::drop().table(EnvVar::Table).to_owned()).await
    }
}

#[derive(DeriveIden)]
enum EnvVar {
    Table,
    Id,
    ResourceType,
    ResourceId,
    Key,
    Value,
    IsBuildTime,
    IsRuntime,
    IsMultiline,
    IsLiteral,
    IsPreview,
    SortOrder,
    CreatedAt,
    UpdatedAt,
}
