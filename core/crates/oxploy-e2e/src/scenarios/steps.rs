//! Steps more than one scenario takes. A scenario records its own checks;
//! these do the work, and stop the scenario when a prerequisite is missing.

use std::future::Future;
use std::time::{Duration, Instant};

use tokio::sync::watch;
use tokio::time::sleep;

use crate::Failure;
use crate::api::{
    ApiClient, ApplicationAction, CreateApplication, CreateDatabase, CreateDomain, DatabaseKind,
    DeploymentKind, Response, SaveGitProvider, Source,
};
use crate::docker::{ContainerExit, ExecResult};
use crate::env::{Env, route_once};

/// An image that answers every request with its headers: small, and it needs no build.
pub const WHOAMI: &str = "traefik/whoami:v1.10";

/// The first line of what the [`WHOAMI`] image answers: proof that the
/// container answered, not the proxy.
pub const WHOAMI_ANSWERS: &str = "Hostname:";

/// The password of every database the scenarios deploy.
pub const DB_PASSWORD: &str = "S3cretPw1";

/// How long a request that deploys a database may take.
///
/// It pulls the image before it answers, which took 187 s for `mariadb:11` on a loaded Docker
/// test bed (software-emulated VM) and more than 300 s for `mysql:8`.
pub const DATABASE_DEPLOY: Duration = Duration::from_mins(15);

/// How long a database may take to answer with its credentials once its container has started.
///
/// On that bed it took 72 s on a quiet host and 281 s under load.
pub const DATABASE_READY: Duration = Duration::from_mins(10);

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

/// The last line of an answer that says something, cut to 200 characters: what a check reports.
fn last_line(text: &str) -> String {
    text.lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect()
}

/// Whether the server refused a command, from the one try that was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The command ran and did not exit 0.
    Refused,
    /// The command exited 0, so what it asked for was allowed.
    NotRefused,
    /// The command never ran: Docker's own exit codes, or no exit code at all.
    NotRun,
}

impl Verdict {
    /// Read one try of a command that was expected to be refused.
    pub fn read(result: &ExecResult) -> Self {
        match result.exit_code {
            Some(0) => Self::NotRefused,
            Some(125..=127) | None => Self::NotRun,
            Some(_) => Self::Refused,
        }
    }
}

/// Wait until a command in the container named `name` exits 0; the check passes when it does.
///
/// The wait lasts `DATABASE_READY` at most, and stops at once when waiting cannot help: the
/// container has exited, or no container by that name exists. A refusal is waited out like
/// silence, because on a first start the MongoDB image serves its port for some seconds before
/// it has the user, and refuses the right password then.
pub async fn command_works(
    env: &mut Env,
    label: &str,
    name: &str,
    cmd: &[&str],
) -> Result<(), Failure> {
    let variables = Vec::new();
    let started = Instant::now();
    let mut last = String::from("nothing answered yet");
    loop {
        let over = started.elapsed() >= DATABASE_READY;
        let too_long = |last: &str| {
            format!("still not answering after {} s: {last}", DATABASE_READY.as_secs())
        };
        let failed = match env.exec_in(name, &variables, cmd).await {
            Ok(result) if result.succeeded() => {
                env.pass(label);
                return Ok(());
            }
            Ok(result) => {
                last = last_line(&result.output());
                over.then(|| too_long(&last))
            }
            // No running container answered to that name. An accepted deploy started one, so it
            // exited or it is gone, unless this one command could not be run and it is still there.
            Err(_) => match env.container_exit(name).await? {
                ContainerExit::Stopped(code, line) => {
                    Some(format!("the container exited with code {code}; last log line: {line}"))
                }
                ContainerExit::Missing => Some(format!("there is no container named {name}")),
                ContainerExit::Running => over.then(|| too_long(&last)),
            },
        };
        if let Some(detail) = failed {
            env.fail(label, detail);
            return Ok(());
        }
        sleep(Duration::from_secs(3)).await;
    }
}

/// The check passes when the server refused the command: it ran and did not exit 0. A command
/// Docker could not run refused nothing, so that fails the check too.
pub async fn command_refused(
    env: &mut Env,
    label: &str,
    name: &str,
    cmd: &[&str],
) -> Result<(), Failure> {
    let variables = Vec::new();
    let outcome = env.exec_in(name, &variables, cmd).await;
    // The command line carries a password, so a failure says what went wrong without repeating it.
    let (refused, detail) = match &outcome {
        Err(error) => (false, format!("the command could not be run: {error}")),
        Ok(result) => match Verdict::read(result) {
            Verdict::Refused => (true, String::new()),
            Verdict::NotRefused => (false, String::from("it exited 0")),
            Verdict::NotRun => (
                false,
                format!(
                    "the command never ran: exit code {}",
                    result.exit_code.map_or_else(|| String::from("none"), |code| code.to_string())
                ),
            ),
        },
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

/// Create a managed database and deploy it. A deploy the server did not accept stops the
/// scenario: the checks that follow could not tell a refusal from a command that never ran.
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
    let what = format!("deploy of {}", kind.as_str());
    let response = api
        .deploy_database(kind, &id, DATABASE_DEPLOY)
        .await
        .map_err(|error| Failure::new(format!("{what}: {error}")))?;
    accepted(&what, &response)?;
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

    /// A command in a container that finished with `exit` and wrote `output` to stderr.
    fn ran(exit: i64, output: &str) -> ExecResult {
        ExecResult { exit_code: Some(exit), stdout: String::new(), stderr: output.to_owned() }
    }

    #[test]
    fn what_a_check_reports_of_an_answer_is_its_last_line_that_says_something() {
        let warning =
            "mysql: [Warning] Using a password on the command line interface can be insecure.";
        let denied =
            "ERROR 1045 (28000): Access denied for user 'app'@'localhost' (using password: YES)";
        assert_eq!(last_line(&format!("{warning}\n{denied}\n")), denied);
        assert_eq!(last_line(""), "");
        assert_eq!(last_line(&"x".repeat(300)).chars().count(), 200);
    }

    #[test]
    fn a_refusal_needs_a_command_that_ran_and_did_not_exit_0() {
        assert_eq!(
            Verdict::read(&ran(1, "ERROR 1045 (28000): Access denied for user 'app'@'localhost'")),
            Verdict::Refused
        );
        assert_eq!(Verdict::read(&ran(0, "1")), Verdict::NotRefused);
        // 125 to 127 are Docker's own: the command never started.
        assert_eq!(
            Verdict::read(&ran(125, "Error response from daemon: Container c1 is not running")),
            Verdict::NotRun
        );
        assert_eq!(
            Verdict::read(&ran(
                127,
                "OCI runtime exec failed: exec failed: unable to start container process"
            )),
            Verdict::NotRun
        );
        let unfinished = ExecResult { exit_code: None, ..ExecResult::default() };
        assert_eq!(Verdict::read(&unfinished), Verdict::NotRun);
    }
}
