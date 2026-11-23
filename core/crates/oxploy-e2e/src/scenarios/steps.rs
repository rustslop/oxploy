//! Steps more than one scenario takes. A scenario records its own checks;
//! these do the work, and stop the scenario when a prerequisite is missing.

use std::future::Future;
use std::time::Duration;

use tokio::sync::watch;

use crate::Failure;
use crate::api::{
    ApiClient, ApplicationAction, CreateApplication, CreateDatabase, CreateDomain, DatabaseKind,
    DeploymentKind, Response, SaveGitProvider, Source,
};
use crate::docker::ExecResult;
use crate::env::{Env, route_once};

/// An image that answers every request with its headers: small, and it needs no build.
pub const WHOAMI: &str = "traefik/whoami:v1.10";

/// The first line of what the [`WHOAMI`] image answers: proof that the
/// container answered, not the proxy.
pub const WHOAMI_ANSWERS: &str = "Hostname:";

/// The password of every database the scenarios deploy.
pub const DB_PASSWORD: &str = "S3cretPw1";

/// How long a request that deploys a database may take: it pulls an image.
pub const DATABASE_DEPLOY: Duration = Duration::from_secs(120);

/// The status the proxy answers a host it has no route for.
pub const NOT_ROUTED: u16 = 404;

/// An application a scenario created.
#[derive(Debug, Clone)]
pub struct App {
    /// Its identifier at the API.
    pub id: String,
    /// Its name, which is also its Docker service's with `oxploy-` in front.
    pub name: String,
}

impl App {
    /// The Docker service that runs it.
    #[must_use]
    pub fn service(&self) -> String {
        format!("oxploy-{}", self.name)
    }

    /// The host a scenario gives it on the proxy.
    #[must_use]
    pub fn host(&self) -> String {
        format!("{}.e2e.test", self.name)
    }
}

/// Stop the scenario when the server did not do what was asked of it: the
/// next steps would report false results.
pub fn accepted(what: &str, response: &Response) -> Result<(), Failure> {
    if (200..300).contains(&response.code()) {
        return Ok(());
    }
    Err(Failure::new(format!("{what}: {}", response.problem())))
}

/// Create a project for the scenario.
pub async fn project(env: &Env, api: &ApiClient, name: &str) -> Result<String, Failure> {
    env.need_id("project id", api.create_project(name).await.map(|answer| answer.id))
}

/// Create an application that runs a published image.
pub async fn image_app(
    env: &Env,
    api: &ApiClient,
    project: &str,
    name: &str,
    image: &str,
) -> Result<App, Failure> {
    let application = env.need_id(
        "application id",
        api.create_application(&CreateApplication {
            name: name.to_owned(),
            project_id: project.to_owned(),
            source_type: Some(Source::Docker),
            docker_image: Some(image.to_owned()),
            ..CreateApplication::default()
        })
        .await
        .map(|application| application.id),
    )?;
    Ok(App { id: application, name: name.to_owned() })
}

/// Create an application that builds from one of the runner's Git
/// repositories, with the branch it serves.
pub async fn git_app(
    env: &Env,
    api: &ApiClient,
    project: &str,
    name: &str,
    build_type: &str,
    url: &str,
) -> Result<App, Failure> {
    let application = env.need_id(
        "application id",
        api.create_application(&CreateApplication {
            name: name.to_owned(),
            project_id: project.to_owned(),
            build_type: Some(build_type.to_owned()),
            source_type: Some(Source::Git),
            ..CreateApplication::default()
        })
        .await
        .map(|application| application.id),
    )?;
    let app = App { id: application, name: name.to_owned() };
    let source = api
        .save_git_provider(
            &app.id,
            &SaveGitProvider {
                custom_git_url: url.to_owned(),
                custom_git_branch: crate::git::BRANCH.to_owned(),
                custom_git_build_path: "/".to_owned(),
            },
        )
        .await?;
    accepted("Git source", &source)?;
    Ok(app)
}

/// Give an application a domain on the proxy's port 80.
pub async fn add_domain(api: &ApiClient, app: &App, host: &str) -> Result<(), Failure> {
    let response = api
        .create_domain(&CreateDomain {
            host: host.to_owned(),
            https: false,
            port: Some(80),
            certificate_type: "none".to_owned(),
            application_id: Some(app.id.clone()),
            ..CreateDomain::default()
        })
        .await?;
    accepted(&format!("domain {host}"), &response)
}

/// Deploy an application and wait for its deployment to end. Returns the
/// deployment's status, or `timeout` when it never did.
pub async fn deploy(env: &Env, api: &ApiClient, app: &App) -> Result<String, Failure> {
    let response = api.application(&app.id, ApplicationAction::Deploy).await?;
    accepted("deploy", &response)?;
    env.wait_deploy(DeploymentKind::Application, &app.id, 30).await
}

/// Deploy `app` and wait until its host answers 200 through the proxy. A
/// deploy that does not end in `done` stops the scenario: what follows
/// would report false results.
pub async fn deploy_and_serve(env: &Env, api: &ApiClient, app: &App) -> Result<u16, Failure> {
    let status = deploy(env, api, app).await?;
    if status != "done" {
        return Err(env.abort(format!("the deploy of {} ended as {status}", app.name)));
    }
    // A task takes a few seconds to start, and the proxy a moment to see it.
    let _ = env.wait_service(&app.service(), "1/1", 15).await?;
    Ok(env.wait_route(&app.host(), 200, 15).await)
}

/// Give one service of a compose stack a domain on the proxy's port 80.
pub async fn stack_domain(
    api: &ApiClient,
    stack: &str,
    service: &str,
    host: &str,
) -> Result<(), Failure> {
    let response = api
        .create_domain(&CreateDomain {
            host: host.to_owned(),
            https: false,
            port: Some(80),
            certificate_type: "none".to_owned(),
            compose_id: Some(stack.to_owned()),
            service_name: Some(service.to_owned()),
            ..CreateDomain::default()
        })
        .await?;
    accepted(&format!("domain {host}"), &response)
}

/// What a request loop through the proxy saw.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Tally {
    /// How many answers came back.
    pub requests: usize,
    /// The status of every answer that was not a 200, in order. A 0 is no
    /// answer at all.
    pub failures: Vec<u16>,
}

/// Ask `request` over and over, without a pause, until `stopped` turns
/// true. The answer that is in flight when the signal comes still counts.
pub async fn hammer<F, Fut>(mut stopped: watch::Receiver<bool>, mut request: F) -> Tally
where
    F: FnMut() -> Fut,
    Fut: Future<Output = u16>,
{
    let mut tally = Tally::default();
    while !*stopped.borrow_and_update() {
        let status = request().await;
        tally.requests += 1;
        if status != 200 {
            tally.failures.push(status);
        }
    }
    tally
}

/// Run `during`, with requests to `host` going through the proxy the whole
/// time, and count what they got back.
pub async fn requests_during<F: Future>(env: &Env, host: &str, during: F) -> (F::Output, Tally) {
    let Some(proxy) = env.traefik() else {
        return (during.await, Tally::default());
    };
    let (stop, stopped) = watch::channel(false);
    let http = env.http();
    let host = host.to_owned();
    let requests = tokio::spawn(async move {
        hammer(stopped, || async { route_once(&http, proxy, &host).await }).await
    });
    let outcome = during.await;
    // The loop may have stopped by itself; a signal nobody reads is not an error here.
    let _ = stop.send(true);
    let tally = requests.await.unwrap_or_default();
    (outcome, tally)
}

/// Wait until a command in the container named `name` exits 0; the check
/// passes when it does.
pub async fn command_works(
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
pub async fn command_refused(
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

/// The table the database scenarios write to, and the one row in it. One
/// list of statements, which psql runs in a single transaction: running it
/// again leaves the same one row.
pub const WRITE_ROW: &str =
    "drop table if exists keeps; create table keeps(x int); insert into keeps values (42);";

/// Read the row back.
pub const READ_ROW: &str = "select x from keeps";

/// `psql` over TCP inside the application's Postgres, as its user.
///
/// # Errors
///
/// When there is no such container, or it cannot be asked.
pub async fn psql(env: &Env, name: &str, sql: &str) -> Result<ExecResult, Failure> {
    env.exec_in(
        name,
        &[format!("PGPASSWORD={DB_PASSWORD}")],
        &["psql", "-h", "127.0.0.1", "-U", "app", "-d", "app", "-Atc", sql],
    )
    .await
}

/// Whether the application's Postgres takes a connection and answers a query.
///
/// Over TCP, on purpose. The image's entrypoint runs a temporary server on
/// its Unix socket alone while it sets the database up, so a probe on the
/// socket (`pg_isready`, the default of `psql`) says yes before the server
/// that stays is there, and what is written next lands in the gap.
pub async fn pg_ready(env: &Env, name: &str) -> bool {
    psql(env, name, "select 1")
        .await
        .is_ok_and(|result| result.succeeded() && result.stdout.trim() == "1")
}

/// Write the row, and record whether the database took it.
pub async fn write_row(env: &mut Env, name: &str) -> Result<(), Failure> {
    // It is tried again for as long as the database refuses it, so one
    // refused connection is not a failed check.
    let written = env
        .wait_for(10, Duration::from_secs(3), || async {
            psql(env, name, WRITE_ROW).await.is_ok_and(|result| result.succeeded())
        })
        .await;
    let last = psql(env, name, WRITE_ROW).await;
    env.is("a row is written into the database", written, || match &last {
        Err(error) => format!("psql could not be run: {error}"),
        Ok(result) => format!("psql answered: {}", result.output().trim_end()),
    });
    Ok(())
}

/// Create a managed database and deploy it.
pub async fn deploy_database(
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

/// Whether the S3 server answers yet.
pub async fn s3_answers(http: &reqwest::Client, s3: &str) -> bool {
    http.get(format!("{s3}/")).timeout(Duration::from_secs(2)).send().await.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn an_application_knows_its_service_and_its_host() {
        let app = App { id: "a1".to_owned(), name: "whoami".to_owned() };
        assert_eq!(app.service(), "oxploy-whoami");
        assert_eq!(app.host(), "whoami.e2e.test");
    }

    #[test]
    fn a_refusal_stops_the_scenario_and_says_what_the_server_answered() {
        let refused = Response {
            status: reqwest::StatusCode::FORBIDDEN,
            body: r#"{"title":"Forbidden"}"#.to_owned(),
            set_cookie: None,
        };
        let error = accepted("deploy", &refused).unwrap_err();
        assert_eq!(error.message, "deploy: 403 Forbidden {\"title\":\"Forbidden\"}");
        let made = Response {
            status: reqwest::StatusCode::CREATED,
            body: "{}".to_owned(),
            set_cookie: None,
        };
        assert!(accepted("deploy", &made).is_ok());
    }

    #[tokio::test]
    async fn the_request_loop_counts_every_answer_including_the_one_in_flight_at_the_stop() {
        let (stop, stopped) = watch::channel(false);
        let answers = [200_u16, 200, 503, 0];
        let asked = Cell::new(0_usize);
        let tally = hammer(stopped, || {
            let status = answers[asked.get()];
            asked.set(asked.get() + 1);
            if asked.get() == answers.len() - 1 {
                // The signal comes while this answer is still on its way.
                let _ = stop.send(true);
            }
            async move { status }
        })
        .await;
        assert_eq!(
            tally,
            Tally { requests: 3, failures: vec![503] },
            "three answers were counted, the one that brought the signal included"
        );
    }

    #[tokio::test]
    async fn a_request_loop_that_was_stopped_before_it_started_asks_for_nothing() {
        let (stop, stopped) = watch::channel(false);
        stop.send(true).unwrap();
        let mut asked = 0;
        let tally = hammer(stopped, || {
            asked += 1;
            async { 200 }
        })
        .await;
        assert_eq!(tally, Tally::default());
        assert_eq!(asked, 0);
    }
}
