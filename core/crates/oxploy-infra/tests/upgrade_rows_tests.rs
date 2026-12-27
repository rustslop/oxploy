#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use oxploy_infra::db::entities::user;
use oxploy_infra::db::migrations::Migrator;
use oxploy_test_support::db::create_empty_schema;
use oxploy_test_support::fixtures::seed_user_org;
use oxploy_test_support::skip_without_database;
use sea_orm::{
    ActiveModelTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait,
    IntoActiveModel, Set, Statement,
};
use sea_orm_migration::MigratorTrait;

struct Released;

impl MigratorTrait for Released {
    fn migrations() -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
        Migrator::migrations()
            .into_iter()
            .filter(|migration| migration.name() < "m20261225_000001")
            .collect()
    }
}

async fn exec(db: &DatabaseConnection, sql: &str) {
    db.execute_unprepared(sql).await.unwrap_or_else(|e| panic!("{sql}: {e}"));
}

async fn texts(db: &DatabaseConnection, sql: &str) -> Vec<String> {
    db.query_all(Statement::from_string(DatabaseBackend::Postgres, sql.to_owned()))
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.try_get_by_index::<String>(0).unwrap())
        .collect()
}

async fn another_user(db: &DatabaseConnection, id: &str) {
    let mut row = user::Entity::find().one(db).await.unwrap().unwrap().into_active_model();
    row.id = Set(id.to_owned());
    row.email = Set(format!("{id}@test.invalid"));
    row.role = Set("user".to_owned());
    row.insert(db).await.unwrap();
}

async fn plant(db: &DatabaseConnection) {
    exec(
        db,
        r#"INSERT INTO git_provider ("gitProviderId", name, provider_type, created_at,
            organization_id, user_id)
        VALUES ('git', 'git', 'github', '2026', 'default', 'owner')"#,
    )
    .await;
    exec(
        db,
        "INSERT INTO destination (\"destinationId\", name, access_key, secret_access_key, bucket, \
         region, endpoint, organization_id) VALUES ('s3', 's3', 'k', 's', 'b', 'r', 'e', 'default')",
    )
    .await;
    exec(
        db,
        r#"INSERT INTO tag ("tagId", name, "organizationId") VALUES
        ('old-live', 'live', 'default'), ('old-prod', 'prod', 'default'),
        ('kept-prod', 'prod', 'org-a')"#,
    )
    .await;
    exec(
        db,
        r#"INSERT INTO project_tag (id, "projectId", "tagId") VALUES
        ('1', 'p1', 'old-prod'), ('2', 'p2', 'old-prod'), ('3', 'p2', 'kept-prod'),
        ('4', 'p1', 'old-live')"#,
    )
    .await;
}

#[tokio::test]
async fn rows_of_the_placeholder_organization_are_adopted() {
    if skip_without_database().await {
        return;
    }
    let db = create_empty_schema().await;
    Released::up(&db, None).await.unwrap();
    seed_user_org(&db, "owner", "org-a").await.unwrap();
    plant(&db).await;

    Migrator::up(&db, None).await.unwrap();

    assert_eq!(texts(&db, "SELECT organization_id FROM git_provider").await, ["org-a"]);
    assert_eq!(texts(&db, "SELECT organization_id FROM destination").await, ["org-a"]);
    assert_eq!(
        texts(&db, r#"SELECT "tagId" FROM tag WHERE "organizationId" = 'org-a' ORDER BY 1"#).await,
        ["kept-prod", "old-live"]
    );
    assert_eq!(
        texts(&db, r#"SELECT "tagId" FROM tag WHERE "organizationId" = 'default'"#).await,
        [] as [String; 0]
    );
    assert_eq!(
        texts(&db, r#"SELECT "projectId" || ' ' || "tagId" FROM project_tag ORDER BY 1"#).await,
        ["p1 kept-prod", "p1 old-live", "p2 kept-prod"]
    );
}

#[tokio::test]
async fn an_upgrade_keeps_accounts_without_a_membership_working() {
    if skip_without_database().await {
        return;
    }
    let db = create_empty_schema().await;
    Released::up(&db, None).await.unwrap();
    seed_user_org(&db, "owner", "org-a").await.unwrap();
    another_user(&db, "colleague").await;
    another_user(&db, "robot").await;
    exec(
        &db,
        "INSERT INTO service_user (user_id, organization_id, created_by, created_at) \
         VALUES ('robot', 'org-a', 'owner', now())",
    )
    .await;
    exec(
        &db,
        "INSERT INTO sso_provider (id, issuer, provider_id, domain, created_at) \
         VALUES ('sso', 'https://idp.invalid', 'sso', 'test.invalid', now())",
    )
    .await;

    Migrator::up(&db, None).await.unwrap();

    assert_eq!(
        texts(&db, "SELECT user_id || ' ' || organization_id || ' ' || role FROM member").await,
        ["colleague org-a member"]
    );
    assert_eq!(
        texts(&db, "SELECT user_id FROM sso_email_match ORDER BY 1").await,
        ["colleague", "owner"]
    );
}

#[tokio::test]
async fn an_upgrade_guesses_no_membership_among_several_organizations() {
    if skip_without_database().await {
        return;
    }
    let db = create_empty_schema().await;
    Released::up(&db, None).await.unwrap();
    seed_user_org(&db, "owner", "org-a").await.unwrap();
    another_user(&db, "colleague").await;
    exec(
        &db,
        "INSERT INTO organization (id, name, created_at, owner_id) \
         VALUES ('org-b', 'b', now(), 'owner')",
    )
    .await;

    Migrator::up(&db, None).await.unwrap();

    assert_eq!(texts(&db, "SELECT user_id FROM member").await, [] as [String; 0]);
    assert_eq!(texts(&db, "SELECT user_id FROM sso_email_match").await, [] as [String; 0]);
}
