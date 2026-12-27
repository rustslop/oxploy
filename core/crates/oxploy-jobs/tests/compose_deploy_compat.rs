//! An upgrade leaves a compose stack running the way it did: routes its
//! images bring stay, and only services that clearly run for good get a
//! restart policy. Docker is a fake daemon and a fake CLI, so the test runs
//! the deploy in a child process that sees both.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic, clippy::large_futures)]

use std::os::unix::fs::PermissionsExt;

use oxploy_infra::db::entities::enums::SourceTypeCompose;
use oxploy_infra::db::services::core;
use oxploy_jobs::cancel::CancelScope;
use oxploy_jobs::job::ComposeDeployJob;
use oxploy_test_support::containers::shared_database_url;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, Set};
use serde_json::{Value, json};
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

const CHILD: &str = "OXPLOY_TEST_COMPOSE_CHILD";

const FILE: &str = r#"services:
  web:
    image: a
    ports: ["8080:80"]
  imaged:
    image: nginx
  migrate:
    image: a
    command: migrate
  seed:
    image: alpine
  shared:
    extends:
      service: web
  once:
    image: a
    restart: "no"
"#;

const SERVICES: [&str; 6] = ["web", "imaged", "migrate", "seed", "shared", "once"];

async fn fake_daemon() -> MockServer {
    let server = MockServer::start().await;
    let list: Vec<Value> = SERVICES
        .iter()
        .map(|s| json!({"Id": format!("c-{s}"), "Labels": {"com.docker.compose.service": s}}))
        .collect();
    Mock::given(method("GET"))
        .and(path_regex("/containers/json$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(list))
        .mount(&server)
        .await;
    for service in SERVICES {
        let exposed = if service == "seed" { json!({}) } else { json!({"80/tcp": {}}) };
        Mock::given(method("GET"))
            .and(path_regex(format!("/containers/c-{service}/json$")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "State": {"Running": true},
                "HostConfig": {"RestartPolicy": {"Name": "no"}},
                "Config": {"ExposedPorts": exposed},
            })))
            .mount(&server)
            .await;
    }
    server
}

async fn add_owner(db: &sea_orm::DatabaseConnection) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set("owner".to_owned()),
        first_name: Set("Owner".to_owned()),
        last_name: Set("Test".to_owned()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_owned()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        email: Set("owner@compat.test".to_owned()),
        email_verified: Set(true),
        updated_at: Set(now),
        role: Set("admin".to_owned()),
        enable_paid_features: Set(false),
        allow_impersonation: Set(false),
        enable_enterprise_features: Set(false),
        is_valid_enterprise_license: Set(false),
        servers_quantity: Set(0),
        send_invoice_notifications: Set(false),
        is_enterprise_cloud: Set(false),
        force_password_reset: Set(false),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_redeploy_leaves_image_routes_and_one_off_services_alone() {
    let name = "a_redeploy_leaves_image_routes_and_one_off_services_alone";
    if std::env::var_os(CHILD).is_none() {
        if skip_without_database().await {
            return;
        }
        let daemon = fake_daemon().await;
        let dir = tempfile::tempdir().unwrap();
        let docker = dir.path().join("docker");
        std::fs::write(&docker, "#!/bin/sh\necho \"$@\" >> \"$FAKE_DOCKER_LOG\"\n").unwrap();
        std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
        let status = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--nocapture"])
            .env(CHILD, dir.path())
            .env("FAKE_DOCKER_LOG", dir.path().join("calls"))
            .env("DOCKER_HOST", format!("tcp://{}", daemon.address()))
            .env("OXPLOY_TEST_DATABASE_URL", shared_database_url().await)
            .env("PATH", format!("{}:{}", dir.path().display(), std::env::var("PATH").unwrap()))
            .status()
            .await
            .unwrap();
        assert!(status.success());
        return;
    }
    let dir = std::path::PathBuf::from(std::env::var_os(CHILD).unwrap());
    let db = create_test_db_core().await;
    add_owner(&db).await;
    let org = core::create_organization(&db, "Org".to_owned(), "owner".to_owned()).await.unwrap();
    let project = core::create_project(&db, "P".to_owned(), org.id).await.unwrap();
    let environment =
        core::create_environment(&db, "E".to_owned(), project.project_id).await.unwrap();
    let compose = core::create_compose(
        &db,
        "stack".to_owned(),
        "stack-app".to_owned(),
        environment.environment_id.clone(),
        FILE.to_owned(),
        SourceTypeCompose::Raw,
    )
    .await
    .unwrap();
    let log = dir.join("deploy.log");
    let job: ComposeDeployJob = serde_json::from_value(json!({
        "deployment_id": "dep-1",
        "compose_id": compose.compose_id,
        "environment_id": environment.environment_id,
        "app_name": "stack-app",
        "randomize": false,
        "suffix": "",
        "compose_type": "docker-compose",
        "isolated_deployment": false,
        "isolated_deployments_volume": false,
        "server_id": null,
        "log_path": log.to_string_lossy(),
        "fresh_volumes": false,
        "data_dir": dir.join("data").to_string_lossy(),
    }))
    .unwrap();

    let result = oxploy_jobs::deploy::run_compose_deploy(&db, job, &CancelScope::new()).await;
    let written = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(result.is_ok(), "{:?}\n{written}", result.err());

    let file = std::fs::read_to_string(dir.join("data/compose/stack-app/code/docker-compose.yml"))
        .unwrap();
    assert!(!file.contains("traefik.enable"), "{file}");

    let calls = std::fs::read_to_string(dir.join("calls")).unwrap();
    let update = calls.lines().find(|line| line.starts_with("update ")).unwrap_or_default();
    assert_eq!(update, "update --restart unless-stopped c-web c-imaged", "{calls}\n{written}");
    let note = written
        .lines()
        .find(|line| line.contains("restart: unless-stopped"))
        .unwrap_or_else(|| panic!("no note:\n{written}"));
    for left in ["migrate", "seed", "shared"] {
        assert!(note.contains(left), "{note}");
    }
    assert!(!note.contains("once") && !note.contains("web"), "{note}");
}
