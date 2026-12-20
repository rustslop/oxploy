//! The env_var forward migration round-trips the old blobs (P15.S02, ENV-007).
//!
//! Against real Postgres: the schema is migrated to just before
//! m20261209_000001, application and compose rows are planted with the
//! blobs an older install held (plaintext lines, a quoted value, a repeated
//! key, a preview overlay, and one line already sealed), then the rest of
//! the migration suite runs with OXPLOY_DATA_KEY set. Each line must become
//! one env_var record, in order, sealed, reading back as the value the blob
//! held; the already-sealed line stays as its seal, never sealed twice.

#![allow(clippy::expect_used, clippy::print_stderr, clippy::unwrap_used, clippy::panic)]

use oxploy_infra::db::entities::env_var::{Column as EnvVarColumn, Entity as EnvVarEntity};
use oxploy_infra::db::migrations::Migrator;
use oxploy_test_support::db::create_empty_schema;
use oxploy_test_support::skip_without_database;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseBackend, EntityTrait, QueryFilter, QueryOrder, Statement,
};
use sea_orm_migration::MigratorTrait;

/// The migration suite as it stood before the env_var table.
struct BeforeEnvVar;

impl MigratorTrait for BeforeEnvVar {
    fn migrations() -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
        Migrator::migrations()
            .into_iter()
            .filter(|migration| migration.name() < "m20261209_000001_create_env_var")
            .collect()
    }
}

const DATA_KEY_HEX: &str = "0707070707070707070707070707070707070707070707070707070707070707";

fn open(sealed: &str) -> String {
    let key = oxploy_auth::parse_key(DATA_KEY_HEX).unwrap();
    let ciphertext = sealed.strip_prefix("enc:").expect("the value is sealed");
    oxploy_auth::decrypt(&key, ciphertext).expect("the sealed value opens")
}

async fn exec(db: &sea_orm::DatabaseConnection, sql: &str) {
    db.execute(Statement::from_string(DatabaseBackend::Postgres, sql.to_owned()))
        .await
        .expect("the planted rows insert");
}

async fn rows(
    db: &sea_orm::DatabaseConnection,
    resource_id: &str,
    preview: bool,
) -> Vec<(String, String, bool, bool, i32)> {
    EnvVarEntity::find()
        .filter(EnvVarColumn::ResourceId.eq(resource_id.to_owned()))
        .filter(EnvVarColumn::IsPreview.eq(preview))
        .order_by_asc(EnvVarColumn::SortOrder)
        .all(db)
        .await
        .unwrap()
        .into_iter()
        .map(|row| (row.key, row.value, row.is_build_time, row.is_runtime, row.sort_order))
        .collect()
}

#[tokio::test]
async fn env_var_migration_round_trips_application_and_compose_blobs() {
    if skip_without_database().await {
        return;
    }
    // The migration seals with the key the process holds, read from its
    // environment: run this with OXPLOY_DATA_KEY set to the key below, as
    // the step's verify line prescribes. Without it the migration would
    // store plaintext and this test would prove nothing, so it says why
    // and goes unrun instead (the pattern of decrypt_env_values' test).
    if std::env::var("OXPLOY_DATA_KEY").ok().as_deref() != Some(DATA_KEY_HEX) {
        eprintln!(
            "skipped: OXPLOY_DATA_KEY is not the test key; run with OXPLOY_DATA_KEY={DATA_KEY_HEX}"
        );
        return;
    }
    let key = oxploy_auth::parse_key(DATA_KEY_HEX).unwrap();
    let already_sealed = format!("enc:{}", oxploy_auth::encrypt(&key, "already-sealed").unwrap());

    let db = create_empty_schema().await;
    BeforeEnvVar::up(&db, None).await.expect("the pre-env_var schema applies");
    exec(
        &db,
        "INSERT INTO application (\"applicationId\", \"name\", \"app_name\", \"environmentId\", \"env\", \"preview_env\") \
         VALUES ('app-migration-test', 'mig-app', 'mig-app', 'env-1', \
         'FIRST=one\nSPACED=\"two words\"\nFIRST=dup-wins\nEMPTY=', 'PREVIEW_ONLY=pv')",
    )
    .await;
    exec(
        &db,
        &format!(
            "INSERT INTO compose (\"composeId\", \"name\", \"app_name\", \"environmentId\", \"env\") \
             VALUES ('compose-migration-test', 'mig-stack', 'mig-stack', 'env-1', \
             'STACK_KEY=stack-value\nSEALED_LINE={already_sealed}')"
        ),
    )
    .await;

    Migrator::up(&db, None).await.expect("the full suite upgrades the planted database");

    // Application blob: order kept, the repeated key keeps its last value,
    // the quoted value reads without quotes, every value sealed at rest.
    let app_rows = rows(&db, "app-migration-test", false).await;
    let app_plain: Vec<(String, String)> =
        app_rows.iter().map(|(k, v, _, _, _)| (k.clone(), open(v))).collect();
    assert_eq!(
        app_plain,
        [
            ("FIRST".to_owned(), "dup-wins".to_owned()),
            ("SPACED".to_owned(), "two words".to_owned()),
            ("EMPTY".to_owned(), String::new()),
        ],
        "{app_plain:?}"
    );
    assert!(app_rows.iter().all(|(_, v, _, _, _)| v.starts_with("enc:")), "{app_rows:?}");
    assert!(app_rows.iter().all(|(_, _, build, runtime, _)| *build && *runtime), "{app_rows:?}");
    assert_eq!(app_rows.iter().map(|row| row.4).collect::<Vec<_>>(), [0, 1, 2]);

    // The preview overlay becomes preview records alone.
    let preview_rows = rows(&db, "app-migration-test", true).await;
    assert_eq!(preview_rows.len(), 1, "{preview_rows:?}");
    assert_eq!(preview_rows[0].0, "PREVIEW_ONLY");
    assert_eq!(open(&preview_rows[0].1), "pv");

    // Compose blob: the plaintext line sealed, the sealed line untouched.
    let compose_rows = rows(&db, "compose-migration-test", false).await;
    assert_eq!(compose_rows.len(), 2, "{compose_rows:?}");
    assert_eq!(compose_rows[0].0, "STACK_KEY");
    assert_eq!(open(&compose_rows[0].1), "stack-value");
    assert!(!compose_rows[0].1.contains("stack-value"), "plaintext at rest: {}", compose_rows[0].1);
    assert_eq!(compose_rows[1].0, "SEALED_LINE");
    assert_eq!(compose_rows[1].1, already_sealed, "a sealed line is not sealed again");
    assert_eq!(open(&compose_rows[1].1), "already-sealed");
}
