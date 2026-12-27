use oxploy_infra::db::entities::enums::{
    BackupType, CertificateType, DatabaseType, MountType, PatchType, ProtocolType, PublishModeType,
    ScheduleType, ServiceType, ShellType, SourceTypeCompose,
};
use oxploy_infra::db::entities::{
    backup, compose_service_database, database_cluster, database_cluster_member, domain, env_var,
    resource_transfer,
};
use oxploy_infra::db::services::{core, infra};
use sea_orm::{ActiveModelTrait, DatabaseConnection, IntoActiveModel, Set};

use super::{AppState, add_session, add_user, create_test_db_core};

#[derive(Debug, Clone)]
pub struct Estate {
    pub tag: String,
    pub token: String,
    pub user_id: String,
    pub org: String,
    pub project: String,
    pub environment: String,
    pub application: String,
    pub compose: String,
    pub service_database: String,
    pub postgres: String,
    pub mysql: String,
    pub mariadb: String,
    pub mongo: String,
    pub redis: String,
    pub libsql: String,
    pub clickhouse: String,
    pub cluster: String,
    pub server: String,
    pub destination: String,
    pub backup: String,
    pub volume_backup: String,
    pub schedule: String,
    pub mount: String,
    pub port: String,
    pub redirect: String,
    pub security: String,
    pub domain: String,
    pub preview: String,
    pub patch: String,
    pub tag_id: String,
    pub deployment: String,
    pub rollback: String,
    pub transfer: String,
    pub variable: String,
}

impl Estate {
    pub fn databases(&self) -> [(&'static str, &str); 7] {
        [
            ("postgres", &self.postgres),
            ("mysql", &self.mysql),
            ("mariadb", &self.mariadb),
            ("mongo", &self.mongo),
            ("redis", &self.redis),
            ("libsql", &self.libsql),
            ("clickhouse", &self.clickhouse),
        ]
    }

    pub fn markers(&self) -> Vec<&str> {
        vec![
            &self.tag,
            &self.org,
            &self.project,
            &self.environment,
            &self.application,
            &self.compose,
            &self.postgres,
            &self.mysql,
            &self.mariadb,
            &self.mongo,
            &self.redis,
            &self.libsql,
            &self.clickhouse,
            &self.cluster,
            &self.server,
            &self.destination,
            &self.backup,
            &self.volume_backup,
            &self.schedule,
            &self.mount,
            &self.port,
            &self.redirect,
            &self.security,
            &self.domain,
            &self.preview,
            &self.patch,
            &self.tag_id,
            &self.deployment,
            &self.rollback,
            &self.transfer,
        ]
    }
}

pub struct Tenants {
    pub state: AppState,
    pub a: Estate,
    pub b: Estate,
}

pub async fn tenants() -> Tenants {
    let db = create_test_db_core().await;
    let a = estate(&db, "alpha", 1).await;
    let b = estate(&db, "bravo", 2).await;
    Tenants { state: AppState::new_test(db), a, b }
}

async fn estate(db: &DatabaseConnection, name: &str, n: i32) -> Estate {
    let tag = format!("{name}-tenant");
    let user_id = ulid::Ulid::new().to_string();
    let token = format!("{name}-token");
    add_user(db, &user_id, &format!("{name}@tenants.test"), "user").await;
    add_session(db, &user_id, &token).await;
    let org =
        core::create_organization(db, format!("{tag}-org"), user_id.clone()).await.unwrap().id;
    let project =
        core::create_project(db, format!("{tag}-project"), org.clone()).await.unwrap().project_id;
    let environment = core::create_environment(db, format!("{tag}-env"), project.clone())
        .await
        .unwrap()
        .environment_id;
    let application = core::create_application(
        db,
        format!("{tag}-app"),
        format!("{tag}-app"),
        environment.clone(),
    )
    .await
    .unwrap()
    .application_id;
    let compose = core::create_compose(
        db,
        format!("{tag}-compose"),
        format!("{tag}-compose"),
        environment.clone(),
        "services:\n  db:\n    image: postgres:16\n    environment:\n      POSTGRES_DB: app\n"
            .to_owned(),
        SourceTypeCompose::Raw,
    )
    .await
    .unwrap()
    .compose_id;
    let service_database = ulid::Ulid::new().to_string();
    compose_service_database::ActiveModel {
        service_database_id: Set(service_database.clone()),
        compose_id: Set(compose.clone()),
        service_name: Set("db".to_owned()),
        engine: Set("postgres".to_owned()),
        image: Set("postgres:16".to_owned()),
        database_name: Set(Some("app".to_owned())),
        database_user: Set(Some("postgres".to_owned())),
        database_password: Set(None),
        created_at: Set(chrono::Utc::now().fixed_offset()),
    }
    .insert(db)
    .await
    .unwrap();

    let dbname = |engine: &str| format!("{tag}-{engine}");
    let env = || environment.clone();
    let secret = || "not-a-real-password".to_owned();
    let image = || "image:1".to_owned();
    let user = || "app".to_owned();
    let postgres = infra::create_postgres(
        db,
        dbname("postgres"),
        dbname("postgres"),
        user(),
        user(),
        secret(),
        image(),
        env(),
    )
    .await
    .unwrap()
    .postgres_id;
    let mysql = infra::create_mysql(
        db,
        dbname("mysql"),
        dbname("mysql"),
        user(),
        user(),
        secret(),
        secret(),
        image(),
        env(),
    )
    .await
    .unwrap()
    .mysql_id;
    let mariadb = infra::create_mariadb(
        db,
        dbname("mariadb"),
        dbname("mariadb"),
        user(),
        user(),
        secret(),
        secret(),
        image(),
        env(),
    )
    .await
    .unwrap()
    .mariadb_id;
    let mongo =
        infra::create_mongo(db, dbname("mongo"), dbname("mongo"), user(), secret(), image(), env())
            .await
            .unwrap()
            .mongo_id;
    let redis = infra::create_redis(db, dbname("redis"), dbname("redis"), secret(), image(), env())
        .await
        .unwrap()
        .redis_id;
    let libsql = infra::create_libsql(
        db,
        dbname("libsql"),
        dbname("libsql"),
        user(),
        secret(),
        image(),
        env(),
    )
    .await
    .unwrap()
    .libsql_id;
    let clickhouse = infra::create_engine_database(
        db,
        "clickhouse",
        dbname("clickhouse"),
        dbname("clickhouse"),
        Some(user()),
        Some(user()),
        secret(),
        image(),
        env(),
    )
    .await
    .unwrap()
    .engine_database_id;

    let cluster = ulid::Ulid::new().to_string();
    database_cluster::ActiveModel {
        id: Set(cluster.clone()),
        name: Set(format!("{tag}-cluster")),
        postgres_id: Set(postgres.clone()),
        primary_database_id: Set(postgres.clone()),
        failover_mode: Set("manual".to_owned()),
        auto_failover_enabled: Set(false),
        status: Set("registered".to_owned()),
        created_at: Set(0),
        updated_at: Set(0),
    }
    .insert(db)
    .await
    .unwrap();
    database_cluster_member::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        cluster_id: Set(cluster.clone()),
        database_id: Set(postgres.clone()),
        server_id: Set(String::new()),
        role: Set("primary".to_owned()),
        reachable: Set(false),
        replay_lag_bytes: Set(0),
        created_at: Set(0),
        updated_at: Set(0),
    }
    .insert(db)
    .await
    .unwrap();

    let server = core::create_server(
        db,
        format!("{tag}-server"),
        format!("192.0.2.{n}"),
        22,
        "root".to_owned(),
        format!("{tag}-server"),
        org.clone(),
    )
    .await
    .unwrap()
    .server_id;
    let destination = infra::create_destination(
        db,
        format!("{tag}-destination"),
        "key".to_owned(),
        "secret".to_owned(),
        format!("{tag}-bucket"),
        "us-east-1".to_owned(),
        "http://127.0.0.1:1".to_owned(),
        org.clone(),
    )
    .await
    .unwrap()
    .destination_id;
    let row = infra::create_backup(
        db,
        format!("{tag}-postgres"),
        "0 3 * * *".to_owned(),
        "app".to_owned(),
        format!("{tag}-prefix"),
        destination.clone(),
        BackupType::Database,
        DatabaseType::Postgres,
    )
    .await
    .unwrap();
    let backup_id = row.backup_id.clone();
    let mut row: backup::ActiveModel = row.into_active_model();
    row.postgres_id = Set(Some(postgres.clone()));
    row.update(db).await.unwrap();
    let volume_backup = infra::create_volume_backup(
        db,
        format!("{tag}-volume-backup"),
        format!("{tag}-volume"),
        format!("{tag}-volumes"),
        ServiceType::Application,
        format!("{tag}-app"),
        "0 4 * * *".to_owned(),
        false,
        destination.clone(),
        Some(application.clone()),
    )
    .await
    .unwrap()
    .volume_backup_id;
    let schedule = core::create_schedule(
        db,
        format!("{tag}-schedule"),
        "0 5 * * *".to_owned(),
        "true".to_owned(),
        ShellType::Bash,
        ScheduleType::Application,
        application.clone(),
    )
    .await
    .unwrap()
    .schedule_id;
    let mount = infra::create_mount(
        db,
        MountType::Volume,
        ServiceType::Application,
        "/data".to_owned(),
        Some(application.clone()),
        None,
        None,
        Some(format!("{tag}-volume")),
        None,
        None,
    )
    .await
    .unwrap()
    .mount_id;
    let port = infra::create_port(
        db,
        8100 + n,
        80,
        ProtocolType::Tcp,
        PublishModeType::Ingress,
        application.clone(),
    )
    .await
    .unwrap()
    .port_id;
    let redirect =
        infra::create_redirect(db, format!("^/{tag}"), "/".to_owned(), false, application.clone())
            .await
            .unwrap()
            .redirect_id;
    let security = infra::create_security(db, format!("{tag}-user"), secret(), application.clone())
        .await
        .unwrap()
        .security_id;
    let row = infra::create_domain(db, format!("{tag}.example.test"), false, CertificateType::None)
        .await
        .unwrap();
    let domain_id = row.domain_id.clone();
    let mut row: domain::ActiveModel = row.into_active_model();
    row.application_id = Set(Some(application.clone()));
    row.update(db).await.unwrap();
    let preview = infra::create_preview_deployment(
        db,
        "feature".to_owned(),
        format!("{n}"),
        format!("{n}"),
        format!("https://example.test/{tag}/pull/{n}"),
        format!("{tag}-pull"),
        "0".to_owned(),
        format!("{tag}-preview"),
        application.clone(),
    )
    .await
    .unwrap()
    .preview_deployment_id;
    let patch = infra::create_patch(
        db,
        PatchType::Update,
        "Dockerfile".to_owned(),
        format!("{tag}-content"),
        true,
        Some(application.clone()),
        None,
    )
    .await
    .unwrap()
    .patch_id;
    let tag_id =
        infra::create_tag(db, format!("{tag}-label"), None, org.clone()).await.unwrap().tag_id;
    let deployment = core::create_deployment(
        db,
        format!("{tag}-deployment"),
        format!("/nonexistent/{tag}.log"),
        Some(application.clone()),
        None,
    )
    .await
    .unwrap()
    .deployment_id;
    let rollback = infra::create_rollback(db, deployment.clone(), Some(1), Some(image()), None)
        .await
        .unwrap()
        .rollback_id;
    let transfer = ulid::Ulid::new().to_string();
    let at = sea_orm::prelude::TimeDateTimeWithTimeZone::UNIX_EPOCH;
    resource_transfer::ActiveModel {
        transfer_id: Set(transfer.clone()),
        operation: Set("move".to_owned()),
        resource_type: Set("application".to_owned()),
        source_id: Set(application.clone()),
        source_app_name: Set(format!("{tag}-app")),
        source_server_id: Set(None),
        target_server_id: Set(Some(server.clone())),
        target_id: Set(None),
        target_app_name: Set(None),
        copy_volumes: Set(false),
        remove_source_data: Set(false),
        status: Set("failed".to_owned()),
        phase: Set("copy".to_owned()),
        copied_volumes: Set(None),
        log_path: Set(None),
        error: Set(None),
        original_replicas: Set(1),
        suffix: Set(format!("{n}")),
        environment_id: Set(None),
        created_at: Set(at),
        updated_at: Set(at),
    }
    .insert(db)
    .await
    .unwrap();
    let variable = ulid::Ulid::new().to_string();
    let now = chrono::Utc::now().naive_utc();
    env_var::ActiveModel {
        id: Set(variable.clone()),
        resource_type: Set("application".to_owned()),
        resource_id: Set(application.clone()),
        key: Set("TENANT".to_owned()),
        value: Set(tag.clone()),
        is_build_time: Set(false),
        is_runtime: Set(true),
        is_multiline: Set(false),
        is_literal: Set(false),
        is_preview: Set(false),
        sort_order: Set(0),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .unwrap();

    Estate {
        tag,
        token,
        user_id,
        org,
        project,
        environment,
        application,
        compose,
        service_database,
        postgres,
        mysql,
        mariadb,
        mongo,
        redis,
        libsql,
        clickhouse,
        cluster,
        server,
        destination,
        backup: backup_id,
        volume_backup,
        schedule,
        mount,
        port,
        redirect,
        security,
        domain: domain_id,
        preview,
        patch,
        tag_id,
        deployment,
        rollback,
        transfer,
        variable,
    }
}
