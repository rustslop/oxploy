//! Migration and entity/schema parity tests (P01.S01, features TST-003/TST-004).
//!
//! Every test here runs against real Postgres (shared container per test
//! binary, one schema per test) — never SQLite.
//!
//! `migrations_run_up_and_down_and_entities_match_the_live_schema` proves:
//! 1. every migration applies to an empty database,
//! 2. every migration also rolls back (`Migrator::refresh` = down all, up all),
//! 3. after that cycle, every SeaORM entity still matches the live schema.
//!
//! The entity comparison fails on drift in both directions: a column added to
//! an entity without a migration (the acceptance case for this step), a
//! migration column with no entity field, and whole tables missing on either
//! side.

#![allow(clippy::expect_used)]

use std::collections::HashMap;

use oxploy_infra::db::entities::*;
use oxploy_test_support::db::create_test_db;
use sea_orm::{ConnectionTrait, DatabaseConnection, EntityName, EntityTrait, Statement};
use sea_orm_migration::MigratorTrait;

use oxploy_infra::db::migrations::Migrator;

#[tokio::test]
async fn migrations_run_up_and_down_and_entities_match_the_live_schema() {
    // `create_test_db` starts from an empty schema and applies every
    // migration up. `refresh` then rolls every migration down and up again,
    // proving both directions of the whole suite.
    let db = create_test_db().await;
    Migrator::refresh(&db).await.expect("migrations must run down and back up");

    assert_entities_match_live_schema(&db).await;
}

/// Every live table (minus the migration bookkeeping table) must be claimed by
/// a listed entity, and every listed entity must have its table.
async fn assert_entities_match_live_schema(db: &DatabaseConnection) {
    let mut expected_tables: HashMap<String, Vec<String>> = HashMap::new();
    macro_rules! entity_columns {
        ($($module:ident :: Entity),* $(,)?) => {
            $(expected_tables.insert(
                $module::Entity.table_name().to_string(),
                entity_column_names::<$module::Entity>(),
            );)*
        };
    }
    entity_columns!(
        account::Entity,
        ai::Entity,
        api_key::Entity,
        application::Entity,
        audit_log::Entity,
        backup::Entity,
        bitbucket::Entity,
        certificate::Entity,
        compose::Entity,
        custom_notification::Entity,
        custom_role::Entity,
        deployment::Entity,
        destination::Entity,
        discord::Entity,
        dns_provider::Entity,
        domain::Entity,
        email_notification::Entity,
        environment::Entity,
        forward_auth_settings::Entity,
        git_provider::Entity,
        gitea::Entity,
        github::Entity,
        gitlab::Entity,
        gotify::Entity,
        invitation::Entity,
        lark::Entity,
        libsql::Entity,
        mariadb::Entity,
        mattermost::Entity,
        member::Entity,
        mongo::Entity,
        mount::Entity,
        mysql::Entity,
        network::Entity,
        notification::Entity,
        ntfy::Entity,
        organization::Entity,
        organization_role::Entity,
        passkey::Entity,
        patch::Entity,
        port::Entity,
        postgres::Entity,
        preview_deployment::Entity,
        project::Entity,
        project_tag::Entity,
        pushover::Entity,
        redirect::Entity,
        redis::Entity,
        registry::Entity,
        resend::Entity,
        rollback::Entity,
        schedule::Entity,
        scim_provider::Entity,
        security::Entity,
        server::Entity,
        session::Entity,
        slack::Entity,
        ssh_key::Entity,
        sso_provider::Entity,
        tag::Entity,
        teams::Entity,
        telegram::Entity,
        two_factor::Entity,
        user::Entity,
        vault_provider::Entity,
        verification::Entity,
        volume_backup::Entity,
        web_server_settings::Entity,
    );

    let live = live_columns(db).await;

    // The migration bookkeeping table is the one table with no entity.
    live.keys().filter(|table| table.as_str() != "seaql_migrations").for_each(|table| {
        assert!(
            expected_tables.contains_key(table),
            "live table {table} has no entity in the comparison list; \
                 add it to entity_columns! in migration_schema_tests.rs"
        );
    });

    for (table, entity_columns) in &expected_tables {
        assert!(
            live.contains_key(table),
            "table {table} is defined by an entity but missing from the live schema; add a migration"
        );
        let live_columns = live.get(table).expect("asserted present above");

        for column in entity_columns {
            assert!(
                live_columns.contains(column),
                "entity column {table}.{column} has no live counterpart; \
                 add it to a migration (this is the exact drift P01.S01 hunts)"
            );
        }
        for column in live_columns {
            assert!(
                entity_columns.contains(column),
                "live column {table}.{column} has no entity field; add it to the entity"
            );
        }
    }
}

/// Column names declared by an entity (deduplicated: two Model fields may map
/// to the same column via `select_as`-style duplication).
fn entity_column_names<E>() -> Vec<String>
where
    E: EntityTrait,
{
    use sea_orm::Iden;
    use sea_orm::strum::IntoEnumIterator;

    let mut names: Vec<String> = E::Column::iter().map(|column| column.to_string()).collect();
    names.sort();
    names.dedup();
    names
}

/// table -> columns from `information_schema` for the current (test) schema.
async fn live_columns(db: &DatabaseConnection) -> HashMap<String, Vec<String>> {
    let rows = db
        .query_all(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT table_name, column_name FROM information_schema.columns \
             WHERE table_schema = current_schema()",
        ))
        .await
        .expect("failed to read information_schema");

    let mut tables: HashMap<String, Vec<String>> = HashMap::new();
    for row in rows {
        let table: String = row.try_get("", "table_name").expect("table_name");
        let column: String = row.try_get("", "column_name").expect("column_name");
        tables.entry(table).or_default().push(column);
    }
    for columns in tables.values_mut() {
        columns.sort();
    }
    tables
}
