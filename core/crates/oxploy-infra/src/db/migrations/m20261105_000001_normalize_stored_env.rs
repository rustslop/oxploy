//! Rewrites stored `env` columns as `KEY=VALUE` lines.
//!
//! `save-environment` stored the request body as raw JSON, which the deploy
//! parser could not read, so env vars saved from the admin never reached a
//! container. Compose template imports stored a JSON array. The API now stores
//! lines only. This converts rows written before that, and leaves others alone.

#![allow(clippy::doc_markdown)]

use oxploy_domain::env::{normalize_env_input, parse_stored_env};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

/// The lines to store for a row, or `None` when it is already lines.
fn converted(stored: &str) -> Option<String> {
    let trimmed = stored.trim();
    if !trimmed.starts_with(['{', '[', '"'])
        || serde_json::from_str::<serde_json::Value>(trimmed).is_err()
    {
        return None;
    }
    let object: serde_json::Map<String, serde_json::Value> = parse_stored_env(trimmed)
        .into_iter()
        .map(|(key, value)| (key, serde_json::Value::String(value)))
        .collect();
    normalize_env_input(&serde_json::Value::Object(object)).ok()
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let backend = db.get_database_backend();
        for (table, key) in [("application", "applicationId"), ("compose", "composeId")] {
            let select = format!(
                r#"SELECT "{key}" AS id, "env" AS env FROM "{table}" WHERE "env" IS NOT NULL"#
            );
            let rows = db.query_all(Statement::from_string(backend, select)).await?;
            for row in rows {
                let id: String = row.try_get("", "id")?;
                let env: String = row.try_get("", "env")?;
                let Some(lines) = converted(&env) else { continue };
                let (sql, values) = match backend {
                    DbBackend::Postgres => (
                        format!(r#"UPDATE "{table}" SET "env" = $1 WHERE "{key}" = $2"#),
                        vec![lines.into(), id.into()],
                    ),
                    _ => (
                        format!(r#"UPDATE "{table}" SET "env" = ? WHERE "{key}" = ?"#),
                        vec![lines.into(), id.into()],
                    ),
                };
                db.execute(Statement::from_sql_and_values(backend, sql, values)).await?;
            }
        }
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        // Forward-only (D-16). Lines are valid input, so nothing needs undoing.
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::converted;

    #[test]
    fn converts_each_json_shape() {
        assert_eq!(converted(r#"{"FOO":"bar"}"#).as_deref(), Some("FOO=bar"));
        assert_eq!(converted(r#""A=1\nB=2""#).as_deref(), Some("A=1\nB=2"));
        assert_eq!(converted(r#"[{"name":"A","value":"1"}]"#).as_deref(), Some("A=1"));
    }

    #[test]
    fn leaves_lines_alone() {
        assert_eq!(converted("FOO=bar\nB=2"), None);
        assert_eq!(converted(""), None);
        // Starts like JSON, but is a normal value that does not parse.
        assert_eq!(converted("{not json=1"), None);
    }
}
