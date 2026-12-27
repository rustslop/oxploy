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
//! `a_database_created_from_master_upgrades_to_the_current_schema` proves the
//! append-only rule's other half: a database that already applied the
//! pre-branch migrations (recorded by name in `seaql_migrations`) upgrades to
//! the current schema through the forward migrations alone — the exact path a
//! rewritten-in-place migration would silently break.
//!
//! The entity comparison fails on drift in both directions: a column added to
//! an entity without a migration (the acceptance case for this step), a
//! migration column with no entity field, and whole tables missing on either
//! side.

#![allow(clippy::expect_used)]

use std::collections::HashMap;

use oxploy_infra::db::entities::*;
use oxploy_test_support::db::{create_empty_schema, create_test_db};
use sea_orm::{ConnectionTrait, DatabaseConnection, EntityName, EntityTrait, Statement};
use sea_orm_migration::MigratorTrait;

use oxploy_infra::db::migrations::Migrator;
use oxploy_test_support::skip_without_database;

#[tokio::test]
async fn migrations_run_up_and_down_and_entities_match_the_live_schema() {
    if skip_without_database().await {
        return;
    }
    // `create_test_db` starts from an empty schema and applies every
    // migration up. `refresh` then rolls every migration down and up again,
    // proving both directions of the whole suite.
    let db = create_test_db().await;
    Migrator::refresh(&db).await.expect("migrations must run down and back up");

    assert_entities_match_live_schema(&db).await;
}

/// The migration-set boundary of `master` at the branch point: everything
/// dated before 2026-11-07. The freeze ledger
/// (`oxploy-infra/tests/migrations-append-only.txt`) pins those files
/// byte-for-byte, so applying this subset produces exactly the database a
/// `master`-era install had — including the dokploy-era identifiers that
/// `m20261107_000002` renames.
const MASTER_CUTOFF: &str = "m20261107";

/// The pre-branch migration set, as a migrator in its own right.
struct MasterBaseline;

impl MigratorTrait for MasterBaseline {
    fn migrations() -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
        Migrator::migrations()
            .into_iter()
            .filter(|migration| migration.name() < MASTER_CUTOFF)
            .collect()
    }
}

#[tokio::test]
async fn a_database_created_from_master_upgrades_to_the_current_schema() {
    if skip_without_database().await {
        return;
    }
    let db = create_empty_schema().await;

    // A database as master left it. The assertions first prove the baseline
    // really carries the old identifiers, so what follows is an upgrade, not
    // a fresh install wearing one.
    MasterBaseline::up(&db, None).await.expect("master-era migrations must apply");
    let baseline = live_columns(&db).await;
    for (table, old) in [
        ("notification", "dokploy_restart"),
        ("notification", "dokploy_backup"),
        ("application", "detachDokployNetwork"),
        ("redis", "detachDokployNetwork"),
    ] {
        assert!(
            baseline[table].contains(&old.to_string()),
            "baseline sanity: {table}.{old} must exist on a master-era database"
        );
    }
    assert_eq!(
        schedule_type_values(&db).await,
        ["application", "compose", "server", "dokploy-server"],
        "baseline sanity: the schedule_type enum keeps its master-era value"
    );

    // The upgrade: the full suite sees 22 applied migration names and must
    // bring the schema to the entities' expectations through the remaining
    // forward migrations alone.
    Migrator::up(&db, None).await.expect("the full suite must upgrade a master-era database");

    let upgraded = live_columns(&db).await;
    for (table, column) in [
        ("notification", "server_restart"),
        ("notification", "server_backup"),
        ("application", "detachDefaultNetwork"),
        ("redis", "detachDefaultNetwork"),
    ] {
        assert!(
            upgraded[table].contains(&column.to_string()),
            "{table}.{column} must exist after the upgrade"
        );
    }
    for (table, old) in [
        ("notification", "dokploy_restart"),
        ("notification", "dokploy_backup"),
        ("application", "detachDokployNetwork"),
        ("redis", "detachDokployNetwork"),
    ] {
        assert!(
            !upgraded[table].contains(&old.to_string()),
            "{table}.{old} must be gone after the upgrade"
        );
    }
    assert_eq!(
        schedule_type_values(&db).await,
        ["application", "compose", "server", "local-server"],
        "the schedule_type enum value must be renamed by the upgrade"
    );

    assert_entities_match_live_schema(&db).await;
}

/// The labels of the `schedule_type` enum, in declared order.
///
/// `pg_type`/`pg_enum` are cluster-global catalogs: the query must be scoped
/// to `current_schema()`, or it returns the enum of every test schema this
/// Postgres has ever seen.
async fn schedule_type_values(db: &DatabaseConnection) -> Vec<String> {
    let rows = db
        .query_all(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT e.enumlabel AS enumlabel FROM pg_catalog.pg_enum e \
             JOIN pg_catalog.pg_type t ON t.oid = e.enumtypid \
             JOIN pg_catalog.pg_namespace n ON n.oid = t.typnamespace \
             WHERE t.typname = 'schedule_type' AND n.nspname = current_schema() \
             ORDER BY e.enumsortorder",
        ))
        .await
        .expect("failed to read pg_enum");

    rows.iter().map(|row| row.try_get("", "enumlabel").expect("enumlabel")).collect()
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
        access_gate::Entity,
        account::Entity,
        agent_onboarding_key::Entity,
        ai::Entity,
        alert_history::Entity,
        api_key::Entity,
        application::Entity,
        application_health_monitor::Entity,
        application_health_result::Entity,
        application_server::Entity,
        app_scale_config::Entity,
        audit_log::Entity,
        automation_action::Entity,
        automation_procedure::Entity,
        automation_repo::Entity,
        automation_run::Entity,
        automation_schedule::Entity,
        automation_webhook::Entity,
        azure_devops::Entity,
        backup::Entity,
        backup_execution::Entity,
        volume_backup_execution::Entity,
        bitbucket::Entity,
        build::Entity,
        builder::Entity,
        certificate::Entity,
        ci_token::Entity,
        cli_login_request::Entity,
        cluster_enrollment_token::Entity,
        cloud_builder_instance::Entity,
        cloud_init_script::Entity,
        cloud_provider_token::Entity,
        compose::Entity,
        compose_policy::Entity,
        compose_service_database::Entity,
        credential_check::Entity,
        cron_entry::Entity,
        custom_notification::Entity,
        custom_role::Entity,
        db_query_log::Entity,
        database_cluster::Entity,
        database_cluster_member::Entity,
        deployment::Entity,
        deployment_screenshot::Entity,
        destination::Entity,
        discord::Entity,
        dns_provider::Entity,
        dns_provider_zone::Entity,
        docker_cleanup_execution::Entity,
        domain::Entity,
        edge_hit::Entity,
        edge_rule::Entity,
        edge_settings::Entity,
        email_notification::Entity,
        engine_database::Entity,
        env_var::Entity,
        environment::Entity,
        federation_grant::Entity,
        federation_peer::Entity,
        forward_auth_settings::Entity,
        git_provider::Entity,
        gitea::Entity,
        github::Entity,
        gitlab::Entity,
        gotify::Entity,
        image_scan::Entity,
        instance_signing_key::Entity,
        instance_variable::Entity,
        invitation::Entity,
        job::Entity,
        lark::Entity,
        libsql::Entity,
        managed_dns_record::Entity,
        managed_dns_record_reference::Entity,
        mariadb::Entity,
        mattermost::Entity,
        member::Entity,
        mongo::Entity,
        mount::Entity,
        mysql::Entity,
        network::Entity,
        network_policy::Entity,
        notification::Entity,
        notification_digest_settings::Entity,
        notification_route::Entity,
        notification_route_channel::Entity,
        notification_throttle::Entity,
        npm_package::Entity,
        npm_package_version::Entity,
        npm_token::Entity,
        npm_upstream_cache::Entity,
        npm_upstream_config::Entity,
        ntfy::Entity,
        oauth_provider_setting::Entity,
        organization::Entity,
        organization_role::Entity,
        passkey::Entity,
        passkey_challenge::Entity,
        patch::Entity,
        plugin::Entity,
        port::Entity,
        postgres::Entity,
        preview_deployment::Entity,
        project::Entity,
        project_group::Entity,
        project_group_member::Entity,
        project_tag::Entity,
        pushover::Entity,
        redirect::Entity,
        redis::Entity,
        registry::Entity,
        resend::Entity,
        resource_status::Entity,
        resource_sync::Entity,
        resource_transfer::Entity,
        rollback::Entity,
        saml_pending_request::Entity,
        saml_replay_entry::Entity,
        schedule::Entity,
        schedule_execution::Entity,
        scim_provider::Entity,
        secret_manager_link::Entity,
        security::Entity,
        server::Entity,
        server_certificate::Entity,
        server_health::Entity,
        server_import::Entity,
        server_registry::Entity,
        server_traffic::Entity,
        server_transfer::Entity,
        service_dependency::Entity,
        service_placement::Entity,
        service_user::Entity,
        session::Entity,
        setup_token::Entity,
        slack::Entity,
        ssh_key::Entity,
        sso_email_match::Entity,
        sso_provider::Entity,
        step_up_grant::Entity,
        tag::Entity,
        task_template::Entity,
        teams::Entity,
        telegram::Entity,
        telemetry_provider::Entity,
        traffic_rollup::Entity,
        two_factor::Entity,
        user::Entity,
        user_group::Entity,
        user_group_member::Entity,
        vault_provider::Entity,
        verification::Entity,
        volume_backup::Entity,
        volume_backup_hold::Entity,
        web_server_settings::Entity,
        webhook_delivery::Entity,
        alarm::Entity,
        analytics_event::Entity,
        cron_monitor::Entity,
        error_alert_rule::Entity,
        error_event::Entity,
        error_group::Entity,
        obs_dashboard::Entity,
        obs_request_log::Entity,
        obs_settings::Entity,
        otel_log::Entity,
        otel_metric::Entity,
        otel_span::Entity,
        revenue_event::Entity,
        session_replay::Entity,
        status_incident::Entity,
        status_page::Entity,
        uptime_check::Entity,
        uptime_monitor::Entity,
        wireguard_mesh::Entity,
        ai_agent_run::Entity,
        ai_agent_workflow::Entity,
        ai_gateway_key::Entity,
        ai_gateway_provider::Entity,
        ai_gateway_request::Entity,
        ai_gateway_usage::Entity,
        ai_mcp_server::Entity,
        ai_pending_action::Entity,
        ai_skill::Entity,
        sandbox::Entity,
        sandbox_preview::Entity,
        app_blob_object::Entity,
        app_email_event::Entity,
        app_email_message::Entity,
        email_sns_receipt::Entity,
        email_suppression::Entity,
        app_feature_flag::Entity,
        app_kv_entry::Entity,
        app_service_settings::Entity,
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
