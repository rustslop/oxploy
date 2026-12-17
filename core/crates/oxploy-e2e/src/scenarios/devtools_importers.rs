//! Live panel importers (P22.S05 / DEV-009): each of CapRover, Kamal,
//! Portainer, Kubernetes and plain Docker shows a plan and imports its
//! fixture, listing unsupported settings rather than dropping them.

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::steps::project;
use crate::Failure;
use crate::api::ApiClient;
use crate::env::Env;

const KAMAL: &str = "service: myapp\nimage: registry.example.com/myapp:latest\nenv:\n  clear:\n    - RAILS_ENV=production\n  secret:\n    - SECRET_KEY_BASE\naccessories:\n  - label: db\n    image: postgres:16\n    env:\n      clear:\n        - POSTGRES_DB=appdb\n        - POSTGRES_USER=app\n";
const K8S: &str = "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: k8s-web-config\n  namespace: prod\ndata:\n  MODE: prod\n---\napiVersion: apps/v1\nkind: Deployment\nmetadata:\n  name: k8s-web\n  namespace: prod\nspec:\n  template:\n    metadata:\n      labels:\n        app: k8s-web\n    spec:\n      containers:\n        - name: k8s-web\n          image: example/web:3\n          envFrom:\n            - configMapRef:\n                name: k8s-web-config\n---\napiVersion: v1\nkind: PersistentVolumeClaim\nmetadata:\n  name: data\n  namespace: prod\n";
const DOCKER_COMPOSE: &str = "services:\n  docker-web:\n    image: nginx:1.27\n    environment:\n      - MODE=prod\n    build:\n      context: .\n  docker-db:\n    image: postgres:16\n    environment:\n      POSTGRES_DB: dockerdb\n      POSTGRES_PASSWORD: pw123\nvolumes:\n  data:\n";
const PORTAINER_COMPOSE: &str = "services:\n  portainer-web:\n    image: nginx:1.27\n    environment:\n      - MODE=prod\n  portainer-db:\n    image: postgres:16\n    environment:\n      POSTGRES_PASSWORD: pw123\n";

async fn start_fake() -> Result<(u16, tokio::task::JoinHandle<()>), Failure> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| Failure::new(format!("fake importer server: {e}")))?;
    let port = listener.local_addr().map_err(|e| Failure::new(e.to_string()))?.port();
    let app = axum::Router::new()
        .route(
            "/api/v2/user/apps",
            axum::routing::get(|| async {
                axum::Json(json!({
                    "status": 200,
                    "data": {"appList": [{
                        "appName": "blog",
                        "imageName": "ghost:5",
                        "hasPersistentData": true,
                        "envVars": [{"key": "URL", "value": "https://blog.example.com"}],
                        "volumes": [{"volumeName": "data"}],
                        "dependsOn": ["db"]
                    }, {"appName": "cache", "imageName": "redis:7"}]}
                }))
            }),
        )
        .route(
            "/api/stacks",
            axum::routing::get(|| async {
                axum::Json(json!([
                    {"Id": 7, "Name": "shop", "Type": 1, "EndpointId": 1},
                    {"Id": 8, "Name": "swarmy", "Type": 2, "EndpointId": 1}
                ]))
            }),
        )
        .route(
            "/api/stacks/7/file",
            axum::routing::get(|| async { axum::Json(json!({"content": PORTAINER_COMPOSE})) }),
        );
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Ok((port, handle))
}

async fn check_import(
    env: &mut Env,
    api: &ApiClient,
    label: &str,
    body: &Value,
    expected_project: &str,
    expected_apps: usize,
    expected_databases: usize,
    skipped_needle: &str,
) -> Result<(), Failure> {
    let preview = api.post("imports/preview", body.clone()).await?;
    env.eq(&format!("{label}: preview answers 200"), &preview.code(), &200);
    let plan: Value = preview.decode().unwrap_or(Value::Null);
    env.is(
        &format!("{label}: the preview shows the project, applications and databases"),
        plan["projects"].as_array().is_some_and(|projects| {
            projects.iter().any(|project| {
                project["name"] == expected_project
                    && project["applications"].as_array().is_some_and(|a| a.len() == expected_apps)
                    && project["databases"]
                        .as_array()
                        .is_some_and(|d| d.len() == expected_databases)
            })
        }),
        || format!("preview: {plan}"),
    );
    env.is(
        &format!("{label}: unsupported settings are listed in the preview"),
        plan["skipped"].as_array().is_some_and(|items| {
            items.iter().any(|item| item.to_string().contains(skipped_needle))
        }),
        || format!("preview skipped: {}", plan["skipped"]),
    );
    let imported = api.post("imports", body.clone()).await?;
    env.eq(&format!("{label}: import answers 200"), &imported.code(), &200);
    let result: Value = imported.decode().unwrap_or(Value::Null);
    env.is(
        &format!("{label}: import creates the project, applications and databases"),
        result["projects"].as_array().is_some_and(|p| p.len() == 1)
            && result["applications"].as_array().is_some_and(|a| a.len() == expected_apps)
            && result["databases"].as_array().is_some_and(|d| d.len() == expected_databases)
            && result["failures"].as_array().is_some_and(Vec::is_empty),
        || format!("import: {result}"),
    );
    env.is(
        &format!("{label}: import lists unsupported settings rather than dropping them"),
        result["skipped"].as_array().is_some_and(|items| {
            items.iter().any(|item| item.to_string().contains(skipped_needle))
        }),
        || format!("import skipped: {}", result["skipped"]),
    );
    Ok(())
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let _project = project(env, &api, "importers").await?;
        let (port, fake) = start_fake().await?;
        let fake_url = format!("http://127.0.0.1:{port}");

        env.section("Kamal fixture");
        check_import(
            env,
            &api,
            "kamal",
            &json!({"source_type": "kamal", "base_url": "", "token": "", "deploy": false, "content": KAMAL}),
            "myapp",
            1,
            1,
            "SECRET_KEY_BASE",
        )
        .await?;
        env.section("Kubernetes fixture");
        check_import(
            env,
            &api,
            "kubernetes",
            &json!({"source_type": "kubernetes", "base_url": "", "token": "", "deploy": false, "content": K8S}),
            "prod",
            1,
            0,
            "PersistentVolumeClaim",
        )
        .await?;
        env.section("Plain Docker fixture");
        check_import(
            env,
            &api,
            "docker",
            &json!({"source_type": "docker", "base_url": "", "token": "", "deploy": false, "content": DOCKER_COMPOSE}),
            "docker-import",
            1,
            1,
            "docker-web/build",
        )
        .await?;
        env.section("CapRover fixture through a fake API");
        check_import(
            env,
            &api,
            "caprover",
            &json!({"source_type": "caprover", "base_url": fake_url, "token": "test-token", "deploy": false, "content": null}),
            "caprover-import",
            1,
            1,
            "hasPersistentData",
        )
        .await?;
        env.section("Portainer fixture through a fake API");
        check_import(
            env,
            &api,
            "portainer",
            &json!({"source_type": "portainer", "base_url": fake_url, "token": "test-token", "deploy": false, "content": null}),
            "shop",
            1,
            1,
            "swarmy",
        )
        .await?;
        fake.abort();
        Ok(())
    })
}
