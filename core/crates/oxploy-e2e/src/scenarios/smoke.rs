//! The checks of the old smoke script, in one clean environment.
//!
//! That script was P00.S09's, which the runner replaced and P01.S07 deleted.
//! Other comments here and in the client say where a check or a helper came
//! from in it.
//!
//! Five product bugs are reported on purpose and do not fail the run: each
//! line names the plan step that fixes it. When one of them is gone the line
//! says so, and the check it should become is named with it. A check that
//! could not judge, because the product never did what the bug would have
//! shown in, fails under that name instead, and its line says why.

use std::collections::BTreeMap;
use std::time::Duration;

use super::steps::{
    DATABASE_DEPLOY, DB_PASSWORD, WHOAMI, WatchedDeploy, accepted, command_refused, command_works,
    deploy_database, deploy_watched, kept_serving, pg_ready, psql, redeploy_under_requests,
    s3_answers, why_not_accepted,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use crate::E2eError;
use crate::Failure;
use crate::api::{ApiClient, DeploymentKind::Application as ApplicationDeployments};
use crate::api::{
    ApplicationAction, CreateApplication, CreateBackup, CreateCompose, CreateDatabase,
    CreateDestination, CreateDomain, CreateServer, DatabaseKind, DeploymentKind, OrEmpty, Response,
    SaveGitProvider, Source, UpdateApplication, UpdateCompose,
};
use crate::checks::Bug;
use crate::docker::ServiceDetails;
use crate::env::Env;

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
    env.eq("application domain routes through Traefik", &code, &200);
    Ok(())
}

async fn lifecycle(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Zero downtime and lifecycle");
    let redeploy =
        redeploy_under_requests(env, api, &state.app, "whoami.smoke.test", "oxploy-whoami").await?;
    kept_serving(env, "no failed requests during a redeploy", &redeploy);
    let stop = api.application(&state.app, ApplicationAction::Stop).await;
    // A task takes a while to shut down, and shows as 1/0 until it has.
    let _ = env.wait_service("oxploy-whoami", "0/0", 15).await?;
    let replicas = env.service_replicas("oxploy-whoami").await?;
    let stopped = scaled_to_zero(env, &stop, &replicas);
    let start = api.application(&state.app, ApplicationAction::Start).await;
    tokio::time::sleep(Duration::from_secs(10)).await;
    let code = env.route("whoami.smoke.test").await;
    restored(env, &start, stopped, code);
    Ok(())
}

/// Record the stop check from the server's `answer` to the stop and the
/// service's `replicas` afterwards. It passes only when the server took the
/// stop and the service is at 0/0. What came short is in the line: a 500 the
/// server gave the stop once failed here as `expected '0/0', got '1/1'`, with
/// no word of the 500. Says whether the service was seen at 0/0.
fn scaled_to_zero(env: &mut Env, answer: &Result<Response, E2eError>, replicas: &str) -> bool {
    if let Some(reason) = why_not_accepted("stop", answer) {
        env.fail("stop scales to zero", reason);
        return false;
    }
    env.eq("stop scales to zero", replicas, "0/0");
    replicas == "0/0"
}

/// Record the start check from the server's `answer` to the start and the
/// proxy's `code` afterwards. It passes only when the service had been seen
/// at 0/0, the server took the start and the application answers again: what
/// answers after a stop that did not happen is what went on serving.
fn restored(env: &mut Env, answer: &Result<Response, E2eError>, stopped: bool, code: u16) {
    if let Some(reason) = why_not_accepted("start", answer) {
        env.fail("start restores service", reason);
    } else if !stopped {
        env.fail(
            "start restores service",
            "the service was never seen at 0/0, so there was nothing to restore",
        );
    } else {
        env.eq("start restores service", &code, &200);
    }
}

async fn settings(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Settings that must reach the container");
    // P04.S01: save limits on the whoami app, redeploy it, and read the
    // limits back off the running task (Swarm) or container (standalone).
    // This was the smoke's BUG line for P04.S01; it is a real check now.
    let saved_limits = api
        .patch_application(
            &state.app,
            &UpdateApplication {
                cpu_limit: Some("0.5".to_owned()),
                memory_limit: Some("256".to_owned()),
            },
        )
        .await?;
    env.is(
        "CPU and memory limits are saved on the application",
        saved_limits.cpu_limit.as_deref() == Some("0.5")
            && saved_limits.memory_limit.as_deref() == Some("256"),
        || {
            format!(
                "saved as {:?} CPU and {:?} megabytes",
                saved_limits.cpu_limit, saved_limits.memory_limit
            )
        },
    );
    let _ = api.application(&state.app, ApplicationAction::Deploy).await;
    let limits_deploy = env.wait_deploy(ApplicationDeployments, &state.app, 30).await?;
    env.eq("the application redeploys with limits", limits_deploy.as_str(), "done");
    let _ = env.wait_service("oxploy-whoami", "1/1", 15).await?;
    let limits_applied = env
        .wait_for(10, Duration::from_secs(2), || async {
            limits_on_running(&env.service("oxploy-whoami").await.ok().flatten())
                || env
                    .container_details("oxploy-whoami")
                    .await
                    .ok()
                    .flatten()
                    .is_some_and(|c| c.nano_cpus == 500_000_000 && c.memory == 268_435_456)
        })
        .await;
    env.is("CPU and memory limits appear on the running task", limits_applied, || {
        String::from(
            "the running task or container does not carry 500000000 NanoCPUs and 268435456 bytes",
        )
    });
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
    env.eq("a typo in a request field is rejected", &response.code(), &422);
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
    let deploy = deploy_watched(env, api, &crashes, 20).await?;
    tokio::time::sleep(Duration::from_secs(10)).await;
    let replicas = env.service_replicas("oxploy-crashes").await?;
    // P04.S03: this was the smoke's BUG line for a crash-looping
    // container reporting done; it is a real check now.
    match crash_loop_verdict(&deploy) {
        Bug::Gone => env.pass("a crash-looping container reports error, never done"),
        Bug::Present => env
            .fail("a crash-looping container reports error, never done", crash_loop_bug(&replicas)),
        Bug::Inconclusive(why) => env.fail("failed deploy detection", why),
    }
    let _ = api.delete_application(&crashes).await;
    Ok(())
}

/// The bug of P04.S03 as its line names it: with what the service showed,
/// when there was a service to read.
fn crash_loop_bug(replicas: &str) -> String {
    if replicas.is_empty() {
        String::from("a crash-looping container reports deployment 'done'")
    } else {
        format!("a crash-looping container reports deployment 'done' (replicas {replicas})")
    }
}

/// Whether a container that exits at once is reported `done` (P04.S03).
/// Only a deploy the server took, whose deployment then ended `done`, says
/// so.
fn crash_loop_verdict(deploy: &WatchedDeploy) -> Bug {
    match deploy.why_not_ran() {
        Some(why) => Bug::Inconclusive(why),
        None if deploy.ended.as_deref() == Some("done") => Bug::Present,
        None => Bug::Gone,
    }
}

/// Whether the saved whoami limits (0.5 cores, 256 MiB: P04.S01) are on
/// every running task of the service.
fn limits_on_running(service: &Option<ServiceDetails>) -> bool {
    let expected = bollard::models::Limit {
        nano_cpus: Some(500_000_000),
        memory_bytes: Some(268_435_456),
        pids: None,
    };
    service.as_ref().is_some_and(|s| s.running_tasks_have_limits(&expected).is_ok())
}

/// Whether a member with no access to a project can read one of its
/// applications by id (P14.S01), from what the server answered the admin and
/// that member for the same path. Only a refusal for an application the admin
/// can read says the bug is gone: 403, and the 404 that P14.S01 promises for
/// what is not the member's. If the admin cannot read it, a 404 says nothing
/// about access control; any other answer to the member is neither.
fn access_verdict(as_admin: &Response, as_member: &Response) -> Bug {
    if as_admin.code() != 200 {
        return Bug::Inconclusive(format!(
            "the admin could not read the application: {}",
            as_admin.problem()
        ));
    }
    match as_member.code() {
        200 => Bug::Present,
        403 | 404 => Bug::Gone,
        _ => Bug::Inconclusive(format!(
            "the server answered {}, neither with the application nor with a refusal",
            as_member.problem()
        )),
    }
}

/// Whether an application assigned to a remote server was deployed to the
/// local host (P03.S02), from what became of its deploy and whether its
/// service is here. A service that is here says the bug is there, whatever
/// became of the deployment's row; one that is not says it is gone only
/// after a deploy that ran to its end.
fn routing_verdict(deploy: &WatchedDeploy, deployed_here: bool) -> Bug {
    if deployed_here {
        return Bug::Present;
    }
    deploy.why_not_ran().map_or(Bug::Gone, Bug::Inconclusive)
}

/// Whether the OpenAPI document has no paths (P16.S01), from the server's
/// answer to a request for it. Only a document can be counted: an answer
/// that is none, or no answer, says nothing about the bug.
fn openapi_verdict(answer: Result<Response, E2eError>) -> Bug {
    let response = match answer {
        Err(error) => {
            return Bug::Inconclusive(format!(
                "the server could not be asked for the document: {error}"
            ));
        }
        Ok(response) => response,
    };
    if !(200..300).contains(&response.code()) {
        return Bug::Inconclusive(format!(
            "the server answered {}, which is no document",
            response.problem()
        ));
    }
    match response.decode::<Value>() {
        Ok(document) => {
            let paths =
                document.get("paths").and_then(Value::as_object).map_or(0, serde_json::Map::len);
            if paths == 0 { Bug::Present } else { Bug::Gone }
        }
        Err(error) => Bug::Inconclusive(format!(
            "the server answered {} with a body that is not JSON: {error}",
            response.status
        )),
    }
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
            ..CreateCompose::default()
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
    env.eq("compose domain routes through labels", &code, &200);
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
    let response = api.deploy_database(DatabaseKind::Postgres, &pg, DATABASE_DEPLOY).await?;
    accepted("deploy of postgres", &response)?;
    // The database takes a while to accept connections the first time.
    let _ = env.wait_for(40, Duration::from_secs(3), || pg_ready(env, "pg1")).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let _ = psql(env, "pg1", "create table t(x int); insert into t values (42);").await;
    let _ = api.rebuild_postgres(&pg, DATABASE_DEPLOY).await;
    tokio::time::sleep(Duration::from_secs(12)).await;
    let _ = env.wait_for(30, Duration::from_secs(3), || pg_ready(env, "pg1")).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let value = psql(env, "pg1", "select x from t").await?;
    env.eq("Postgres data survives a rebuild", value.stdout.trim_end(), "42");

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
            ..CreateDestination::default()
        })
        .await
        .map(|answer| answer.id),
    )?;
    let response = api.test_destination(&destination).await?;
    env.eq("S3 destination test", &response.code(), &200);
    let backup = env.need_id(
        "backup id",
        api.create_backup(&CreateBackup {
            service_type: "postgres".to_owned(),
            service_id: pg.clone(),
            database: Some("app".to_owned()),
            schedule: Some("0 3 * * *".to_owned()),
            retention: Some(3),
            destination_id: Some(destination.clone()),
            ..CreateBackup::default()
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
    env.eq("a new channel receives events by default", &channel.app_deploy, &true);
    let _ = api.run_postgres_backup(&backup, Duration::from_secs(60)).await;
    tokio::time::sleep(Duration::from_secs(12)).await;
    let listed = api.backup_files(&backup).await;
    let listed_once = listed.as_ref().is_ok_and(|files| files.total == 1);
    env.is("backup file is listed", listed_once, || match &listed {
        Err(error) => format!("the answer was not a file list: {error}"),
        Ok(files) => format!("expected '1', got '{}'", files.total),
    });
    let _ = psql(env, "pg1", "delete from t").await;
    let _ = api.restore_backup(&backup, DATABASE_DEPLOY).await;
    tokio::time::sleep(Duration::from_secs(15)).await;
    let value = psql(env, "pg1", "select x from t").await?;
    env.eq("restore brings the data back", value.stdout.trim_end(), "42");
    env.eq("backup event reaches the webhook", &env.sink_count("database_backup"), &1);
    Ok(())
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
    env.eq("generic notification test sends", &response.code(), &200);
    // Port 9 answers nothing, so sending to it fails.
    let dead = api
        .create_custom_notification("dead", "http://127.0.0.1:9/hook")
        .await
        .or_empty()
        .notification_id;
    let response = api.test_notification(&dead).await?;
    env.eq("a failed notification test returns a failure status", &response.code(), &502);
    Ok(())
}

async fn access_control(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Access control");
    let _ = api.create_user("member@example.com", env.admin_password()).await;
    let member = env
        .need("member login cookie", env.login("member@example.com", env.admin_password()).await)?;
    let response = member.post("projects", json!({ "name": "x" })).await?;
    env.eq("member cannot create a project", &response.code(), &403);
    let path = format!("applications/{}", state.app);
    let as_admin = api.get(&path).await?;
    let as_member = member.get(&path).await?;
    env.known_bug(
        || String::from("a member with no project access can read an app by id"),
        "P14.S01",
        access_verdict(&as_admin, &as_member),
        "resource-level access",
    );
    Ok(())
}

const LIST_DATABASES: &str = "db.adminCommand({listDatabases:1})";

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
            ..CreateDatabase::default()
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
            ..CreateDatabase::default()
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
            LIST_DATABASES,
        ],
    )
    .await?;
    command_refused(
        env,
        "MongoDB refuses a client with no password",
        "mo1",
        &["mongosh", "--quiet", "--eval", LIST_DATABASES],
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
            ssh_key_id: None,
            organization_id: state.organization.clone(),
            jump_server_id: None,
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
    let deploy = deploy_watched(env, api, &remote, 30).await?;
    // A deploy that ran is given time to be listed: the list can be a moment behind the deployment
    // that made the service. One that did not run made nothing, so one look is enough.
    let asks = if deploy.why_not_ran().is_some() { 1 } else { LISTED.0 };
    let mut deployed_here = false;
    for attempt in 0..asks {
        if attempt > 0 {
            tokio::time::sleep(LISTED.1).await;
        }
        let services = env.service_names().await?;
        deployed_here = services.iter().any(|name| name.contains("remoteapp"));
        if deployed_here {
            break;
        }
    }
    env.known_bug(
        || String::from("an app assigned to a remote server deploys to the local host"),
        "P03.S02",
        routing_verdict(&deploy, deployed_here),
        "remote server routing",
    );
    Ok(())
}

/// How many times, two seconds apart, the local host is asked for a service
/// once its deployment has ended.
const LISTED: (usize, Duration) = (5, Duration::from_secs(2));

async fn api_document(env: &mut Env, api: &ApiClient) -> Result<(), Failure> {
    env.section("API document");
    env.known_bug(
        || String::from("OpenAPI document has 0 paths"),
        "P16.S01",
        openapi_verdict(api.get("settings/openapi").await),
        "OpenAPI",
    );
    Ok(())
}

async fn delete(env: &mut Env, api: &ApiClient, state: &State) -> Result<(), Failure> {
    env.section("Delete");
    let response = api.delete_application(&state.git_app).await?;
    env.eq("application delete", &response.code(), &200);
    tokio::time::sleep(Duration::from_secs(6)).await;
    let services = env.service_names().await?;
    let left = services.iter().filter(|name| name.contains("gitapp")).count();
    env.eq("delete removes the service", &left, &0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checks::Bug;
    use crate::env::{Env, Options};
    use crate::report::Out;
    use bollard::models::Limit;
    use reqwest::StatusCode;
    use std::sync::{Arc, Mutex, PoisonError};

    /// An answer the server gave.
    fn answer(code: u16, body: &str) -> Response {
        Response {
            status: StatusCode::from_u16(code).unwrap(),
            body: body.to_owned(),
            set_cookie: None,
        }
    }

    /// A deploy as the check saw it: the server's `answer`, and how the
    /// deployment `ended`.
    fn watched(answer: Result<Response, E2eError>, ended: Option<&str>) -> WatchedDeploy {
        WatchedDeploy { answer, ended: ended.map(str::to_owned) }
    }

    /// A deploy the server took, which then ended `status`.
    fn ended(status: &str) -> WatchedDeploy {
        watched(Ok(answer(200, "{}")), Some(status))
    }

    /// A deploy the server refused. Nothing ran, so there was no deployment
    /// to wait for.
    fn refused() -> WatchedDeploy {
        watched(Ok(answer(403, r#"{"title":"Forbidden"}"#)), None)
    }

    const REFUSED: &str =
        "the server did not accept the deploy: 403 Forbidden {\"title\":\"Forbidden\"}";

    #[test]
    fn a_crash_looping_container_is_reported_done_only_by_a_deploy_that_ran_and_ended_done() {
        assert_eq!(crash_loop_verdict(&ended("done")), Bug::Present);
        // P04.S03: a container that exits at once is reported `error`, never `done`.
        for status in ["error", "cancelled"] {
            assert_eq!(
                crash_loop_verdict(&ended(status)),
                Bug::Gone,
                "a deploy that ended {status}"
            );
        }
        assert_eq!(crash_loop_verdict(&refused()), Bug::Inconclusive(REFUSED.to_owned()));
        // The newest row is the previous deployment's `done` once a request was refused. It says
        // nothing about this deploy.
        let stale = watched(Ok(answer(502, r#"{"title":"Upstream Error"}"#)), Some("done"));
        assert_eq!(
            crash_loop_verdict(&stale),
            Bug::Inconclusive(String::from(
                "the server did not accept the deploy: 502 Bad Gateway {\"title\":\"Upstream Error\"}"
            ))
        );
        assert_eq!(
            crash_loop_verdict(&ended("timeout")),
            Bug::Inconclusive(String::from("the deploy ended as timeout"))
        );
        assert_eq!(
            crash_loop_verdict(&watched(Ok(answer(200, "{}")), None)),
            Bug::Inconclusive(String::from("the deploy was accepted but never waited for"))
        );
    }

    #[test]
    fn an_app_on_a_remote_server_is_gone_from_the_local_host_only_after_a_deploy_that_ran() {
        assert_eq!(routing_verdict(&ended("done"), true), Bug::Present);
        // P03.S02: a deploy to a server that cannot be reached fails, and makes nothing locally.
        assert_eq!(routing_verdict(&ended("error"), false), Bug::Gone);
        // A service that is here says the bug is there, whatever became of the deployment's row.
        assert_eq!(routing_verdict(&ended("timeout"), true), Bug::Present);
        assert_eq!(routing_verdict(&refused(), false), Bug::Inconclusive(REFUSED.to_owned()));
        assert_eq!(
            routing_verdict(&ended("timeout"), false),
            Bug::Inconclusive(String::from("the deploy ended as timeout"))
        );
    }

    #[test]
    fn only_a_refusal_says_a_member_can_no_longer_read_an_app_by_id() {
        let readable = answer(200, r#"{"id":"a1"}"#);
        assert_eq!(access_verdict(&readable, &answer(200, r#"{"id":"a1"}"#)), Bug::Present);
        // P14.S01 answers 404 for what is not the member's; its scenario asks for 403.
        for code in [403, 404] {
            assert_eq!(
                access_verdict(&readable, &answer(code, r#"{"title":"Forbidden"}"#)),
                Bug::Gone,
                "{code}"
            );
        }
        for code in [401, 422, 500, 502, 503] {
            let status = StatusCode::from_u16(code).unwrap();
            let why = format!(
                "the server answered {status} X, neither with the application nor with a refusal"
            );
            assert_eq!(
                access_verdict(&readable, &answer(code, "X")),
                Bug::Inconclusive(why),
                "{code}"
            );
        }
        // A 404 for an application that is not there is no refusal: the admin must be able to read
        // the same application before the member's 404 or 403 counts as the bug being gone.
        let missing = answer(404, r#"{"title":"Not Found"}"#);
        let why_missing =
            r#"the admin could not read the application: 404 Not Found {"title":"Not Found"}"#;
        for code in [403, 404, 200] {
            assert_eq!(
                access_verdict(&missing, &answer(code, r#"{"title":"Not Found"}"#)),
                Bug::Inconclusive(why_missing.to_owned()),
                "admin 404 with member {code}"
            );
        }
        let broken = answer(500, r#"{"title":"Internal Server Error"}"#);
        assert_eq!(
            access_verdict(&broken, &answer(404, r#"{"title":"Not Found"}"#)),
            Bug::Inconclusive(String::from(
                r#"the admin could not read the application: 500 Internal Server Error {"title":"Internal Server Error"}"#
            ))
        );
    }

    #[test]
    fn limits_are_judged_from_the_running_tasks() {
        let with_task = |limits: Option<Limit>| {
            Some(ServiceDetails {
                running: 1,
                active: 1,
                tasks: vec![crate::docker::TaskLine {
                    name: "oxploy-whoami.1.abc".to_owned(),
                    desired: "running".to_owned(),
                    state: "running".to_owned(),
                    error: String::new(),
                    limits,
                }],
                ..ServiceDetails::default()
            })
        };
        let saved =
            Limit { nano_cpus: Some(500_000_000), memory_bytes: Some(268_435_456), pids: None };
        assert!(limits_on_running(&with_task(Some(saved))));
        let empty = Limit { nano_cpus: None, memory_bytes: None, pids: None };
        assert!(!limits_on_running(&with_task(Some(empty))));
        assert!(!limits_on_running(&with_task(None)));
        assert!(!limits_on_running(&None));
    }

    #[tokio::test]
    async fn the_document_has_no_paths_only_when_a_document_came_back() {
        let document =
            |paths: &str| answer(200, &format!(r#"{{"openapi":"3.1.0","paths":{paths}}}"#));
        assert_eq!(openapi_verdict(Ok(document("{}"))), Bug::Present);
        assert_eq!(openapi_verdict(Ok(answer(200, r#"{"openapi":"3.1.0"}"#))), Bug::Present);
        assert_eq!(openapi_verdict(Ok(document(r#"{"/health":{}}"#))), Bug::Gone);
        // Nothing came back to count the paths of: the server's own words, a page, or no answer.
        let missing = r#"{"title":"Not Found"}"#;
        assert_eq!(
            openapi_verdict(Ok(answer(404, missing))),
            Bug::Inconclusive(String::from(
                r#"the server answered 404 Not Found {"title":"Not Found"}, which is no document"#
            ))
        );
        let not_json = openapi_verdict(Ok(answer(200, "<h1>oxploy</h1>")));
        assert!(
            matches!(
                &not_json,
                Bug::Inconclusive(why)
                    if why.starts_with("the server answered 200 OK with a body that is not JSON: ")
            ),
            "{not_json:?}"
        );
        // The request the smoke sends, to a port nothing listens on.
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let client = ApiClient::anonymous(&format!("http://127.0.0.1:{port}/api/v1/")).unwrap();
        let error = client.get("settings/openapi").await.unwrap_err();
        let why = match openapi_verdict(Err(error)) {
            Bug::Inconclusive(why) => why,
            other => panic!("a request nobody answered is {other:?}"),
        };
        assert!(why.starts_with("the server could not be asked for the document: http: "), "{why}");
    }

    #[test]
    fn a_bug_that_could_not_be_judged_fails_the_run_under_the_name_of_its_check() {
        let (out, written) = Out::buffer();
        let mut env = Env::new(&Options::stand_in(), out).unwrap();
        env.known_bug(
            || crash_loop_bug("0/1"),
            "P04.S03",
            crash_loop_verdict(&ended("done")),
            "failed deploy detection",
        );
        env.known_bug(
            || crash_loop_bug(""),
            "P04.S03",
            crash_loop_verdict(&refused()),
            "failed deploy detection",
        );
        env.known_bug(
            || String::from("a member with no project access can read an app by id"),
            "P14.S01",
            access_verdict(
                &answer(200, r#"{"id":"a1"}"#),
                &answer(500, r#"{"title":"Internal Server Error"}"#),
            ),
            "resource-level access",
        );
        env.known_bug(
            || String::from("a member with no project access can read an app by id"),
            "P14.S01",
            access_verdict(
                &answer(404, r#"{"title":"Not Found"}"#),
                &answer(404, r#"{"title":"Not Found"}"#),
            ),
            "resource-level access",
        );
        assert_eq!(
            text(&written),
            "BUG    a crash-looping container reports deployment 'done' (replicas 0/1) -> P04.S03\n\
             FAIL   failed deploy detection: a crash-looping container reports deployment 'done' \
             (P04.S03) was not judged: the server did not accept the deploy: 403 Forbidden \
             {\"title\":\"Forbidden\"}\n\
             FAIL   resource-level access: a member with no project access can read an app by id \
             (P14.S01) was not judged: the server answered 500 Internal Server Error \
             {\"title\":\"Internal Server Error\"}, neither with the application nor with a refusal\n\
             FAIL   resource-level access: a member with no project access can read an app by id \
             (P14.S01) was not judged: the admin could not read the application: 404 Not Found \
             {\"title\":\"Not Found\"}\n"
        );
        assert_eq!(
            env.failed_checks(),
            ["failed deploy detection", "resource-level access", "resource-level access"]
        );
        assert_eq!(env.check_summary(), "0 passed, 3 failed, 1 known bugs");
    }

    // ---- stop and start ----

    /// The labels the smoke gives these two checks.
    const STOP: &str = "stop scales to zero";
    const START: &str = "start restores service";

    /// The 500 the server gave the stop in the run of P01.S14, as far as its
    /// line could be known: the answer was thrown away there.
    fn refused_action(action: &str) -> Response {
        answer(
            500,
            &format!(
                r#"{{"title":"Internal Server Error","detail":"failed to scale oxploy-whoami for the {action}"}}"#
            ),
        )
    }

    #[test]
    fn a_stop_the_server_refused_fails_its_check_with_the_answer() {
        let (out, written) = Out::buffer();
        let mut env = Env::new(&Options::stand_in(), out).unwrap();
        let stopped = scaled_to_zero(&mut env, &Ok(refused_action("stop")), "1/1");
        assert!(!stopped);
        assert_eq!(
            text(&written),
            "FAIL   stop scales to zero: the server did not accept the stop: 500 Internal Server \
             Error {\"title\":\"Internal Server Error\",\"detail\":\"failed to scale \
             oxploy-whoami for the stop\"}\n"
        );
        assert_eq!(env.failed_checks(), [STOP]);
        assert_eq!(env.check_summary(), "0 passed, 1 failed, 0 known bugs");
    }

    #[tokio::test]
    async fn a_stop_nobody_answered_fails_the_check_too() {
        // The request the smoke sends, to a port nothing listens on.
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let client = ApiClient::anonymous(&format!("http://127.0.0.1:{port}/api/v1/")).unwrap();
        let error = client.application("a1", ApplicationAction::Stop).await.unwrap_err();
        let (out, written) = Out::buffer();
        let mut env = Env::new(&Options::stand_in(), out).unwrap();
        let stopped = scaled_to_zero(&mut env, &Err(error), "0/0");
        assert!(!stopped, "a service at 0/0 that nobody was asked to scale was not stopped");
        let line = text(&written);
        assert!(
            line.starts_with(
                "FAIL   stop scales to zero: the server could not be asked to stop: http: "
            ),
            "{line}"
        );
    }

    #[test]
    fn an_accepted_stop_is_judged_by_the_service_alone() {
        let (out, written) = Out::buffer();
        let mut env = Env::new(&Options::stand_in(), out).unwrap();
        let accepted = || Ok(answer(200, r#"{"ok":true}"#));
        assert!(!scaled_to_zero(&mut env, &accepted(), "1/1"));
        assert_eq!(
            text(&written),
            "FAIL   stop scales to zero: expected '0/0', got '1/1'\n",
            "the line of a stop the server took and the service did not follow"
        );
        assert!(scaled_to_zero(&mut env, &accepted(), "0/0"));
        assert_eq!(
            text(&written),
            "FAIL   stop scales to zero: expected '0/0', got '1/1'\nPASS   stop scales to zero\n"
        );
    }

    #[test]
    fn a_start_is_judged_by_its_answer_then_by_the_service_having_been_stopped() {
        let (out, written) = Out::buffer();
        let mut env = Env::new(&Options::stand_in(), out).unwrap();
        restored(&mut env, &Ok(refused_action("start")), true, 200);
        assert_eq!(
            text(&written),
            "FAIL   start restores service: the server did not accept the start: 500 Internal \
             Server Error {\"title\":\"Internal Server Error\",\"detail\":\"failed to scale \
             oxploy-whoami for the start\"}\n"
        );
        // A start after a stop that did not happen proves nothing: what answers is what went on serving.
        restored(&mut env, &Ok(answer(200, r#"{"ok":true}"#)), false, 200);
        assert_eq!(
            text(&written),
            "FAIL   start restores service: the server did not accept the start: 500 Internal \
             Server Error {\"title\":\"Internal Server Error\",\"detail\":\"failed to scale \
             oxploy-whoami for the start\"}\n\
             FAIL   start restores service: the service was never seen at 0/0, so there was \
             nothing to restore\n"
        );
        restored(&mut env, &Ok(answer(200, r#"{"ok":true}"#)), true, 502);
        assert!(
            text(&written).ends_with("FAIL   start restores service: expected '200', got '502'\n")
        );
        restored(&mut env, &Ok(answer(200, r#"{"ok":true}"#)), true, 200);
        assert!(text(&written).ends_with("PASS   start restores service\n"));
        assert_eq!(env.failed_checks(), [START, START, START]);
        assert_eq!(env.check_summary(), "1 passed, 3 failed, 0 known bugs");
    }

    fn text(written: &Arc<Mutex<Vec<u8>>>) -> String {
        String::from_utf8(written.lock().unwrap_or_else(PoisonError::into_inner).clone()).unwrap()
    }
}
