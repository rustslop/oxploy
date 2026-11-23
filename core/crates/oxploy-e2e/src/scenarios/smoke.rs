//! The checks of `scripts/smoke.sh`, in one clean environment.
//!
//! Five product bugs are reported on purpose and do not fail the run: each
//! line names the plan step that fixes it. When one of them is gone the line
//! says so, and the check it should become is named with it.

use std::collections::BTreeMap;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::future::BoxFuture;
use serde_json::json;

use crate::Failure;
use crate::api::{ApiClient, DeploymentKind::Application as ApplicationDeployments};
use crate::api::{
    ApplicationAction, CreateApplication, CreateBackup, CreateCompose, CreateDatabase,
    CreateDestination, CreateDomain, CreateServer, DatabaseKind, DeploymentKind, OrEmpty,
    SaveGitProvider, Source, UpdateCompose,
};
use crate::env::{Env, route_once};

/// An image that answers every request with its headers: small, and it needs no build.
const WHOAMI: &str = "traefik/whoami:v1.10";

/// The password of every database the scenario deploys.
const DB_PASSWORD: &str = "S3cretPw1";

/// How long a request that deploys a database may take: it pulls an image.
const DATABASE_DEPLOY: Duration = Duration::from_secs(120);

/// What the sections hand on to each other.
#[derive(Debug, Default)]
struct State {
    project: String,
    app: String,
    git_app: String,
    environment_id: String,
    organization: String,
    notification: String,
}

/// Wait until a command in the container named `name` exits 0; the check passes when it does.
async fn command_works(
    env: &mut Env,
    label: &str,
    name: &str,
    cmd: &[&str],
) -> Result<(), Failure> {
    let variables = Vec::new();
    let works = env
        .wait_for(60, Duration::from_secs(3), || async {
            env.exec_in(name, &variables, cmd).await.is_ok_and(|result| result.succeeded())
        })
        .await;
    env.is(label, works, || format!("the command in {name} did not exit 0 within 3 minutes"));
    Ok(())
}

/// The check passes when the command does not exit 0: the server refused it.
async fn command_refused(
    env: &mut Env,
    label: &str,
    name: &str,
    cmd: &[&str],
) -> Result<(), Failure> {
    let variables = Vec::new();
    let outcome = env.exec_in(name, &variables, cmd).await;
    let refused = matches!(&outcome, Ok(result) if !result.succeeded());
    // The command line carries a password, so a failure says what went wrong without repeating it.
    let detail = match &outcome {
        Err(error) => format!("the command could not be run: {error}"),
        Ok(result) => format!(
            "exit code {}",
            result.exit_code.map_or_else(|| String::from("none"), |code| code.to_string())
        ),
    };
    env.is(label, refused, || detail);
    Ok(())
}

/// `psql` inside the application's Postgres, as its user: what the query prints.
async fn psql(env: &Env, sql: &str) -> Result<String, Failure> {
    let result = env
        .exec_in(
            "pg1",
            &[format!("PGPASSWORD={DB_PASSWORD}")],
            &["psql", "-U", "app", "-d", "app", "-Atc", sql],
        )
        .await?;
    Ok(result.stdout.trim_end().to_owned())
}

async fn pg_ready(env: &Env) -> bool {
    env.exec_in("pg1", &[], &["pg_isready", "-U", "app"])
        .await
        .is_ok_and(|result| result.succeeded())
}

/// Create a managed database and deploy it.
async fn deploy_database(
    env: &Env,
    api: &ApiClient,
    kind: DatabaseKind,
    request: &CreateDatabase,
) -> Result<String, Failure> {
    let id = env.need_id(
        &format!("{} id", kind.as_str()),
        api.create_database(kind, request).await.map(|answer| answer.id),
    )?;
    let _ = api.deploy_database(kind, &id, Duration::from_secs(300)).await;
    Ok(id)
}

/// Ask the LibSQL database from inside the shared network, with or without credentials.
async fn sqlcall(env: &Env, authorization: Option<&str>) -> String {
    const STATEMENT: &str = r#"--post-data={"requests":[{"type":"execute","stmt":{"sql":"select 1"}},{"type":"close"}]}"#;
    let mut cmd =
        vec!["wget", "-q", "-S", "-O-", STATEMENT, "--header", "Content-Type: application/json"];
    let authorized = authorization.map(|value| format!("Authorization: {value}"));
    if let Some(header) = &authorized {
        cmd.extend(["--header", header.as_str()]);
    }
    cmd.push("http://li1:8080/v2/pipeline");
    env.run_once("oxploy-network", "alpine:3", &cmd, &[]).await.unwrap_or_default()
}

/// Every check, in the order the smoke script ran them.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project =
            env.need_id("project id", api.create_project("smoke").await.map(|answer| answer.id))?;
        let mut state = State { project, ..State::default() };

        image_app(env, &api, &mut state).await?;
        lifecycle(env, &api, &state).await?;
        settings(env, &api, &state).await?;
        failing_containers(env, &api, &state).await?;
        git_build(env, &api, &mut state).await?;
        compose(env, &api, &state).await?;
        backup_and_restore(env, &api, &mut state).await?;
        notifications(env, &api, &state).await?;
        access_control(env, &api, &state).await?;
        database_credentials(env, &api, &state).await?;
        multi_server(env, &api, &state).await?;
        api_document(env, &api).await?;
        delete(env, &api, &state).await?;
        Ok(())
    })
}

async fn image_app(env: &mut Env, api: &ApiClient, state: &mut State) -> Result<(), Failure> {
    env.section("Application from a Docker image");
    let app = env.need_id(
        "application id",
        api.create_application(&CreateApplication {
            name: "whoami".to_owned(),
            project_id: state.project.clone(),
            source_type: Some(Source::Docker),
            docker_image: Some(WHOAMI.to_owned()),
            ..CreateApplication::default()
        })
        .await
        .map(|application| application.id),
    )?;
    state.app.clone_from(&app);
    let _ = api
        .create_domain(&CreateDomain {
            host: "whoami.smoke.test".to_owned(),
            https: false,
            port: Some(80),
            certificate_type: "none".to_owned(),
            application_id: Some(app.clone()),
            ..CreateDomain::default()
        })
        .await;
    let _ = api.application(&app, ApplicationAction::Deploy).await;
    let status = env.wait_deploy(ApplicationDeployments, &app, 30).await?;
    env.eq("image app deploys on a clean install", status.as_str(), "done");
    // A task takes a few seconds to start.
    let _ = env.wait_service("oxploy-whoami", "1/1", 15).await?;
    let replicas = env.service_replicas("oxploy-whoami").await?;
    env.eq("service reaches 1 replica", replicas.as_str(), "1/1");
    tokio::time::sleep(Duration::from_secs(4)).await;
    let code = env.route("whoami.smoke.test").await;
    env.eq("application domain routes through Traefik", code, 200);
    Ok(())
}

async fn lifecycle(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Zero downtime and lifecycle");
    // Forty requests, half a second apart, while the application is redeployed.
    let proxy = env.traefik().ok_or_else(|| Failure::new("the proxy published no port"))?;
    let http = env.http();
    let app = state.app.clone();
    let requests = tokio::spawn(async move {
        let mut failures = 0_usize;
        for _ in 0..40 {
            if route_once(&http, proxy, "whoami.smoke.test").await != 200 {
                failures += 1;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        failures
    });
    tokio::time::sleep(Duration::from_secs(2)).await;
    let _ = api.application(&app, ApplicationAction::Redeploy).await;
    let failures = requests
        .await
        .map_err(|error| Failure::new(format!("the request loop stopped: {error}")))?;
    env.eq("no failed requests during a redeploy", failures, 0);
    let _ = env.wait_deploy(ApplicationDeployments, &app, 30).await?;
    let _ = api.application(&app, ApplicationAction::Stop).await;
    // A task takes a while to shut down, and shows as 1/0 until it has.
    let _ = env.wait_service("oxploy-whoami", "0/0", 15).await?;
    let replicas = env.service_replicas("oxploy-whoami").await?;
    env.eq("stop scales to zero", replicas.as_str(), "0/0");
    let _ = api.application(&app, ApplicationAction::Start).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    let code = env.route("whoami.smoke.test").await;
    env.eq("start restores service", code, 200);
    Ok(())
}

async fn settings(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Settings that must reach the container");
    let service = env.service("oxploy-whoami").await?;
    let has_limits = service.is_some_and(|service| service.has_limits());
    env.known_bug(
        || String::from("CPU and memory limits are never applied"),
        "P04.S01",
        !has_limits,
        "resource limits",
    );
    let _ = api
        .save_environment(&state.app, BTreeMap::from([("FOO".to_owned(), "bar".to_owned())]))
        .await;
    let _ = api.application(&state.app, ApplicationAction::Deploy).await;
    let _ = env.wait_deploy(ApplicationDeployments, &state.app, 30).await?;
    let variables = env.service("oxploy-whoami").await?.map_or_default(|service| service.env);
    let reached = variables.iter().any(|variable| variable.contains("FOO=bar"));
    // The environment may hold secrets, so a failure does not print it.
    env.is("env vars saved the way the admin sends them reach the container", reached, || {
        format!("FOO=bar is not among the {} variables of the service", variables.len())
    });
    let saved = api.environment(&state.app).await?.env;
    env.eq("saved env vars can be read back", saved.as_str(), "FOO=bar");
    // A field the request does not know is rejected, never ignored.
    let response = api.patch_application_raw(&state.app, json!({ "descriptionn": "x" })).await?;
    env.eq("a typo in a request field is rejected", response.code(), 422);
    Ok(())
}

async fn failing_containers(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Failed containers");
    // alpine exits at once, so this service can never stay up.
    let crashes = env.need_id(
        "crash application id",
        api.create_application(&CreateApplication {
            name: "crashes".to_owned(),
            project_id: state.project.clone(),
            source_type: Some(Source::Docker),
            docker_image: Some("alpine:3".to_owned()),
            ..CreateApplication::default()
        })
        .await
        .map(|application| application.id),
    )?;
    let _ = api.application(&crashes, ApplicationAction::Deploy).await;
    let status = env.wait_deploy(ApplicationDeployments, &crashes, 20).await?;
    tokio::time::sleep(Duration::from_secs(10)).await;
    let replicas = env.service_replicas("oxploy-crashes").await?;
    let reported = replicas.clone();
    env.known_bug(
        || format!("a crash-looping container reports deployment 'done' (replicas {reported})"),
        "P04.S03",
        status == "done",
        "failed deploy detection",
    );
    let _ = api.delete_application(&crashes).await;
    Ok(())
}

async fn git_build(env: &mut Env, api: &ApiClient, state: &mut State) -> Result<(), Failure> {
    env.section("Build from Git");
    let git_app = env.need_id(
        "git application id",
        api.create_application(&CreateApplication {
            name: "gitapp".to_owned(),
            project_id: state.project.clone(),
            build_type: Some("dockerfile".to_owned()),
            source_type: Some(Source::Git),
            ..CreateApplication::default()
        })
        .await
        .map(|application| application.id),
    )?;
    state.git_app.clone_from(&git_app);
    let _ = api
        .save_git_provider(
            &git_app,
            &SaveGitProvider {
                custom_git_url: env.git_url(),
                custom_git_branch: "main".to_owned(),
                custom_git_build_path: "/".to_owned(),
            },
        )
        .await;
    let _ = api.application(&git_app, ApplicationAction::Deploy).await;
    let status = env.wait_deploy(ApplicationDeployments, &git_app, 60).await?;
    env.eq("Dockerfile from a custom Git URL builds and deploys", status.as_str(), "done");
    Ok(())
}

async fn compose(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Compose");
    let stack = env.need_id(
        "compose id",
        api.create_compose(&CreateCompose {
            name: "stack1".to_owned(),
            project_id: state.project.clone(),
            compose_source_type: Some("raw".to_owned()),
        })
        .await
        .map(|answer| answer.id),
    )?;
    let _ = api
        .update_compose(
            &stack,
            &UpdateCompose {
                compose_content: "services:\n  web:\n    image: traefik/whoami:v1.10\n".to_owned(),
            },
        )
        .await;
    let _ = api
        .create_domain(&CreateDomain {
            host: "stack.smoke.test".to_owned(),
            https: false,
            port: Some(80),
            certificate_type: "none".to_owned(),
            compose_id: Some(stack.clone()),
            service_name: Some("web".to_owned()),
            ..CreateDomain::default()
        })
        .await;
    let _ = api.deploy_compose(&stack).await;
    let status = env.wait_deploy(DeploymentKind::Compose, &stack, 30).await?;
    env.eq("raw compose deploys", status.as_str(), "done");
    tokio::time::sleep(Duration::from_secs(4)).await;
    let code = env.route("stack.smoke.test").await;
    env.eq("compose domain routes through labels", code, 200);
    Ok(())
}

async fn backup_and_restore(
    env: &mut Env,
    api: &ApiClient,
    state: &mut State,
) -> Result<(), Failure> {
    env.section("Database, backup and restore");
    state.environment_id = api.get_application(&state.app).await?.environment_id;
    let pg = env.need_id(
        "postgres id",
        api.create_database(
            DatabaseKind::Postgres,
            &CreateDatabase {
                name: "pg1".to_owned(),
                app_name: "pg1".to_owned(),
                database_name: Some("app".to_owned()),
                database_user: Some("app".to_owned()),
                database_password: DB_PASSWORD.to_owned(),
                environment_id: state.environment_id.clone(),
                ..CreateDatabase::default()
            },
        )
        .await
        .map(|answer| answer.id),
    )?;
    let _ = api.deploy_database(DatabaseKind::Postgres, &pg, DATABASE_DEPLOY).await;
    // The database takes a while to accept connections the first time.
    let _ = env.wait_for(40, Duration::from_secs(3), || pg_ready(env)).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let _ = psql(env, "create table t(x int); insert into t values (42);").await;
    let _ = api.rebuild_postgres(&pg, DATABASE_DEPLOY).await;
    tokio::time::sleep(Duration::from_secs(12)).await;
    let _ = env.wait_for(30, Duration::from_secs(3), || pg_ready(env)).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let value = psql(env, "select x from t").await?;
    env.eq("Postgres data survives a rebuild", value.as_str(), "42");

    let s3 = env.s3_url();
    let http = env.http();
    let _ = env.wait_for(20, Duration::from_secs(2), || s3_answers(&http, &s3)).await;
    let _ = http.put(format!("{s3}/smoke-bucket")).timeout(Duration::from_secs(5)).send().await;
    state.organization = api
        .list_projects()
        .await
        .or_empty()
        .data
        .into_iter()
        .next()
        .map_or_default(|project| project.organization_id);
    let destination = env.need_id(
        "destination id",
        api.create_destination(&CreateDestination {
            name: "s3".to_owned(),
            access_key: "any".to_owned(),
            secret_access_key: "any".to_owned(),
            bucket: "smoke-bucket".to_owned(),
            region: "us-east-1".to_owned(),
            endpoint: env.s3_url(),
            organization_id: state.organization.clone(),
        })
        .await
        .map(|answer| answer.id),
    )?;
    let response = api.test_destination(&destination).await?;
    env.eq("S3 destination test", response.code(), 200);
    let backup = env.need_id(
        "backup id",
        api.create_backup(&CreateBackup {
            service_type: "postgres".to_owned(),
            service_id: pg.clone(),
            database: Some("app".to_owned()),
            schedule: Some("0 3 * * *".to_owned()),
            retention: Some(3),
            destination_id: Some(destination.clone()),
        })
        .await
        .map(|answer| answer.id),
    )?;
    let notification = env.need_id(
        "notification id",
        api.create_custom_notification("sink", &format!("{}/hook", env.sink_url()))
            .await
            .map(|answer| answer.notification_id),
    )?;
    state.notification.clone_from(&notification);
    let channel = api.get_notification(&notification).await?;
    env.eq("a new channel receives events by default", channel.app_deploy, true);
    let _ = api.run_postgres_backup(&backup, Duration::from_secs(60)).await;
    tokio::time::sleep(Duration::from_secs(12)).await;
    let listed = api.backup_files(&backup).await;
    let listed_once = listed.as_ref().is_ok_and(|files| files.total == 1);
    env.is("backup file is listed", listed_once, || match &listed {
        Err(error) => format!("the answer was not a file list: {error}"),
        Ok(files) => format!("expected '1', got '{}'", files.total),
    });
    let _ = psql(env, "delete from t").await;
    let _ = api.restore_backup(&backup, DATABASE_DEPLOY).await;
    tokio::time::sleep(Duration::from_secs(15)).await;
    let value = psql(env, "select x from t").await?;
    env.eq("restore brings the data back", value.as_str(), "42");
    env.eq("backup event reaches the webhook", env.sink_count("database_backup"), 1);
    Ok(())
}

async fn s3_answers(http: &reqwest::Client, s3: &str) -> bool {
    http.get(format!("{s3}/")).timeout(Duration::from_secs(2)).send().await.is_ok()
}

async fn notifications(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Notifications");
    let _ = api.application(&state.app, ApplicationAction::Redeploy).await;
    let _ = env.wait_deploy(ApplicationDeployments, &state.app, 30).await?;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let arrived = env.sink_count("app_deploy");
    env.is("deploy event reaches the webhook", arrived >= 1, || {
        format!("{arrived} events named app_deploy; at least 1 was expected")
    });
    let response = api.test_notification(&state.notification).await?;
    env.eq("generic notification test sends", response.code(), 200);
    // Port 9 answers nothing, so sending to it fails.
    let dead = api
        .create_custom_notification("dead", "http://127.0.0.1:9/hook")
        .await
        .or_empty()
        .notification_id;
    let response = api.test_notification(&dead).await?;
    env.eq("a failed notification test returns a failure status", response.code(), 502);
    Ok(())
}

async fn access_control(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Access control");
    let _ = api.create_user("member@example.com", env.admin_password()).await;
    let member = env
        .need("member login cookie", env.login("member@example.com", env.admin_password()).await)?;
    let response = member.post("projects", json!({ "name": "x" })).await?;
    env.eq("member cannot create a project", response.code(), 403);
    let response = member.get(&format!("applications/{}", state.app)).await?;
    env.known_bug(
        || String::from("a member with no project access can read an app by id"),
        "P14.S01",
        response.code() == 200,
        "resource-level access",
    );
    Ok(())
}

// `{listDatabases:1}` is a MongoDB shell command, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
async fn database_credentials(
    env: &mut Env,
    api: &ApiClient,
    state: &State,
) -> Result<(), Failure> {
    env.section("Database credentials are enforced");
    let environment_id = state.environment_id.clone();

    let redis = deploy_database(
        env,
        api,
        DatabaseKind::Redis,
        &CreateDatabase {
            name: "rd1".to_owned(),
            app_name: "rd1".to_owned(),
            database_password: DB_PASSWORD.to_owned(),
            environment_id: environment_id.clone(),
            ..CreateDatabase::default()
        },
    )
    .await?;
    command_works(
        env,
        "Redis accepts its password",
        "rd1",
        &["env", &format!("REDISCLI_AUTH={DB_PASSWORD}"), "redis-cli", "ping"],
    )
    .await?;
    let answer = env.exec_in("rd1", &[], &["redis-cli", "ping"]).await.unwrap_or_default().output();
    let first: String = answer.chars().take(6).collect();
    env.eq("Redis refuses a client with no password", first.as_str(), "NOAUTH");
    let _ = api.change_redis_password(&redis, "N3wPassw0rd1").await;
    let answer = env
        .exec_in("rd1", &["REDISCLI_AUTH=N3wPassw0rd1".to_owned()], &["redis-cli", "ping"])
        .await
        .unwrap_or_default()
        .output();
    env.eq("Redis password change applies to the running server", answer.trim_end(), "PONG");

    deploy_database(
        env,
        api,
        DatabaseKind::Mysql,
        &CreateDatabase {
            name: "my1".to_owned(),
            app_name: "my1".to_owned(),
            database_name: Some("app".to_owned()),
            database_user: Some("app".to_owned()),
            database_password: DB_PASSWORD.to_owned(),
            database_root_password: Some("R00tPw123".to_owned()),
            environment_id: environment_id.clone(),
        },
    )
    .await?;
    let password = format!("-p{DB_PASSWORD}");
    command_works(
        env,
        "MySQL accepts its password",
        "my1",
        &["mysql", "-h127.0.0.1", "-uapp", &password, "app", "-e", "select 1"],
    )
    .await?;
    command_refused(
        env,
        "MySQL refuses a wrong password",
        "my1",
        &["mysql", "-h127.0.0.1", "-uapp", "-pwrong", "app", "-e", "select 1"],
    )
    .await?;
    command_refused(
        env,
        "MySQL refuses root with no password",
        "my1",
        &["mysql", "-h127.0.0.1", "-uroot", "-e", "select 1"],
    )
    .await?;

    deploy_database(
        env,
        api,
        DatabaseKind::Mariadb,
        &CreateDatabase {
            name: "ma1".to_owned(),
            app_name: "ma1".to_owned(),
            database_name: Some("app".to_owned()),
            database_user: Some("app".to_owned()),
            database_password: DB_PASSWORD.to_owned(),
            database_root_password: Some("R00tPw123".to_owned()),
            environment_id: environment_id.clone(),
        },
    )
    .await?;
    command_works(
        env,
        "MariaDB accepts its password",
        "ma1",
        &["mariadb", "-h127.0.0.1", "-uapp", &password, "app", "-e", "select 1"],
    )
    .await?;
    command_refused(
        env,
        "MariaDB refuses a wrong password",
        "ma1",
        &["mariadb", "-h127.0.0.1", "-uapp", "-pwrong", "app", "-e", "select 1"],
    )
    .await?;
    command_refused(
        env,
        "MariaDB refuses root with no password",
        "ma1",
        &["mariadb", "-h127.0.0.1", "-uroot", "-e", "select 1"],
    )
    .await?;

    deploy_database(
        env,
        api,
        DatabaseKind::Mongo,
        &CreateDatabase {
            name: "mo1".to_owned(),
            app_name: "mo1".to_owned(),
            database_user: Some("app".to_owned()),
            database_password: DB_PASSWORD.to_owned(),
            environment_id: environment_id.clone(),
            ..CreateDatabase::default()
        },
    )
    .await?;
    command_works(
        env,
        "MongoDB accepts its password",
        "mo1",
        &[
            "mongosh",
            "--quiet",
            "-u",
            "app",
            "-p",
            DB_PASSWORD,
            "--authenticationDatabase",
            "admin",
            "--eval",
            "db.adminCommand({listDatabases:1})",
        ],
    )
    .await?;
    command_refused(
        env,
        "MongoDB refuses a client with no password",
        "mo1",
        &["mongosh", "--quiet", "--eval", "db.adminCommand({listDatabases:1})"],
    )
    .await?;

    deploy_database(
        env,
        api,
        DatabaseKind::Libsql,
        &CreateDatabase {
            name: "li1".to_owned(),
            app_name: "li1".to_owned(),
            database_user: Some("app".to_owned()),
            database_password: DB_PASSWORD.to_owned(),
            environment_id,
            ..CreateDatabase::default()
        },
    )
    .await?;
    let basic = format!("Basic {}", BASE64.encode(format!("app:{DB_PASSWORD}")));
    env.wait_for(30, Duration::from_secs(3), || {
        let basic = basic.clone();
        let env: &Env = env;
        async move { sqlcall(env, Some(&basic)).await.contains(" 200 ") }
    })
    .await;
    let answer = sqlcall(env, Some(&basic)).await;
    env.is("LibSQL accepts its credentials", answer.contains(" 200 "), || {
        String::from("no ` 200 ` in the answer")
    });
    let answer = sqlcall(env, None).await;
    env.is("LibSQL refuses a client with no credentials", answer.contains(" 401 "), || {
        String::from("no ` 401 ` in the answer")
    });
    Ok(())
}

async fn multi_server(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Multi-server");
    let server = env.need_id(
        "server id",
        api.create_server(&CreateServer {
            name: "remote".to_owned(),
            ip_address: "203.0.113.10".to_owned(),
            port: Some(22),
            username: "root".to_owned(),
            organization_id: state.organization.clone(),
        })
        .await
        .map(|answer| answer.id),
    )?;
    let remote = env.need_id(
        "remote application id",
        api.create_application(&CreateApplication {
            name: "remoteapp".to_owned(),
            project_id: state.project.clone(),
            server_id: Some(server),
            source_type: Some(Source::Docker),
            docker_image: Some(WHOAMI.to_owned()),
            ..CreateApplication::default()
        })
        .await
        .map(|application| application.id),
    )?;
    let _ = api.application(&remote, ApplicationAction::Deploy).await;
    tokio::time::sleep(Duration::from_secs(14)).await;
    let services = env.service_names().await?;
    let deployed_here = services.iter().any(|name| name.contains("remoteapp"));
    env.known_bug(
        || String::from("an app assigned to a remote server deploys to the local host"),
        "P03.S02",
        deployed_here,
        "remote server routing",
    );
    Ok(())
}

async fn api_document(env: &mut Env, api: &ApiClient) -> Result<(), Failure> {
    env.section("API document");
    let document = api.openapi().await.or_empty();
    let paths = document
        .get("paths")
        .and_then(serde_json::Value::as_object)
        .map_or(0, serde_json::Map::len);
    env.known_bug(
        || String::from("OpenAPI document has 0 paths"),
        "P16.S01",
        paths == 0,
        "OpenAPI",
    );
    Ok(())
}

async fn delete(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Delete");
    let response = api.delete_application(&state.git_app).await?;
    env.eq("application delete", response.code(), 200);
    tokio::time::sleep(Duration::from_secs(6)).await;
    let services = env.service_names().await?;
    let left = services.iter().filter(|name| name.contains("gitapp")).count();
    env.eq("delete removes the service", left, 0);
    Ok(())
}
