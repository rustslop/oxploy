//! Steps more than one scenario takes. A scenario records its own checks;
//! these do the work, and stop the scenario when a prerequisite is missing.

use std::future::Future;
use std::time::{Duration, Instant};

use tokio::sync::watch;
use tokio::time::sleep;

use crate::E2eError;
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

/// Fewer requests than this during a redeploy proves nothing: the loop
/// would have asked only a handful of times.
pub const MIN_REQUESTS: usize = 10;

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
    if is_accepted(response) {
        return Ok(());
    }
    Err(Failure::new(format!("{what}: {}", response.problem())))
}

/// Whether a server answer says the request was accepted: a 2xx status.
fn is_accepted(response: &Response) -> bool {
    (200..300).contains(&response.code())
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
    // 200 rounds of about three seconds: a builder that pulls its toolchain
    // (Nixpacks, Railpack, pack) on the software-emulated test bed is
    // minutes, not seconds. Fast deploys return as soon as they end.
    env.wait_deploy(DeploymentKind::Application, &app.id, 200).await
}

/// Deploy `app` and wait much longer for it.
///
/// A builder that pulls its toolchain on the software-emulated test bed
/// (Nixpacks' nix-env, Railpack's frontend, pack's builder image) is still
/// running at ten minutes. 600 rounds of about three seconds is half an hour.
pub async fn deploy_long(env: &Env, api: &ApiClient, app: &App) -> Result<String, Failure> {
    let response = api.application(&app.id, ApplicationAction::Deploy).await?;
    accepted("deploy", &response)?;
    env.wait_deploy(DeploymentKind::Application, &app.id, 600).await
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

/// What came of a redeploy that a request loop watched.
#[derive(Debug)]
pub struct Redeploy {
    /// The server's answer to the request: an error when the server could
    /// not be asked in time.
    pub answer: Result<Response, E2eError>,
    /// How the deployment ended: `done`, `error`, `cancelled`, or `timeout`
    /// when it was still running when the wait ran out. `None` when the
    /// request was not accepted: nothing ran.
    pub ended: Option<String>,
    /// What the requests got, from before the request until the new version
    /// was up.
    pub tally: Tally,
}

/// Redeploy `id` under a request loop.
///
/// Requests to `host` go through the proxy without a pause, from two seconds
/// before the request until the new version of `service` is up. A request the
/// server did not accept is not waited for. [`kept_serving`] turns what came
/// of it into a check.
///
/// # Errors
///
/// When the proxy published no port, or the environment cannot be asked.
pub async fn redeploy_under_requests(
    env: &Env,
    api: &ApiClient,
    id: &str,
    host: &str,
    service: &str,
) -> Result<Redeploy, Failure> {
    if env.traefik().is_none() {
        return Err(env.abort("the proxy published no port"));
    }
    let (outcome, tally) = requests_during(env, host, async {
        sleep(Duration::from_secs(2)).await;
        let answer = api.application(id, ApplicationAction::Redeploy).await;
        let ended = match &answer {
            Ok(response) if is_accepted(response) => {
                let ended = env.wait_deploy(DeploymentKind::Application, id, 30).await?;
                if ended == "done" {
                    let _ = env.wait_service(service, "1/1", 15).await?;
                }
                Some(ended)
            }
            _ => None,
        };
        Ok::<_, Failure>((answer, ended))
    })
    .await;
    let (answer, ended) = outcome?;
    Ok(Redeploy { answer, ended, tally })
}

/// Record the check `label` from what a redeploy under a request loop came to.
///
/// It passes only when the server accepted the redeploy, it ended `done` and
/// at least [`MIN_REQUESTS`] requests were made while it ran, none of which
/// failed. What came short is in the line, and the count is in it when
/// nothing did.
pub fn kept_serving(env: &mut Env, label: &str, redeploy: &Redeploy) {
    match why_not_serving(redeploy) {
        Ok(total) => env.pass(&format!("{label}: {total} of {total} requests answered 200")),
        Err(reason) => env.fail(label, reason),
    }
}

/// Why the application was not seen to keep serving during a redeploy, or
/// how many requests were made when it was. The redeploy comes first: the
/// requests say nothing about an update that never ran, which is how this
/// check once passed while the old task simply went on serving.
fn why_not_serving(redeploy: &Redeploy) -> Result<usize, String> {
    if let Some(reason) = why_no_redeploy_ran(redeploy) {
        return Err(reason);
    }
    let Tally { requests, failures } = &redeploy.tally;
    let failed = failures.len();
    if *requests < MIN_REQUESTS {
        Err(format!(
            "only {requests} requests were made, too few to prove anything (at least {MIN_REQUESTS} needed)"
        ))
    } else if failed == 0 {
        Ok(*requests)
    } else {
        Err(format!(
            "{failed} of {requests} requests did not answer 200, with statuses {failures:?}"
        ))
    }
}

/// What kept a redeploy from being an update that requests could have met.
fn why_no_redeploy_ran(redeploy: &Redeploy) -> Option<String> {
    match (
        why_no_update_ran("redeploy", &redeploy.answer, &redeploy.ended),
        redeploy.ended.as_deref(),
    ) {
        (Some(reason), _) => Some(reason),
        (_, Some("done") | None) => None,
        (_, Some(ended)) => Some(format!("the redeploy ended as {ended}")),
    }
}

/// What kept a request from becoming an update that ran to its end: the
/// server was not asked in time, did not accept it, or the wait ran out
/// while the deployment was still going. `None` when it ended, however it
/// ended. `what` names the update, as the line says it: `redeploy` or
/// `deploy`.
fn why_no_update_ran(
    what: &str,
    answer: &Result<Response, E2eError>,
    ended: &Option<String>,
) -> Option<String> {
    if let Some(reason) = why_not_accepted(what, answer) {
        return Some(reason);
    }
    let never_waited = || Some(format!("the {what} was accepted but never waited for"));
    ended.as_ref().map_or_else(never_waited, |status| {
        (status == "timeout").then(|| format!("the {what} ended as timeout"))
    })
}

/// Why a request did not get the server to do what was asked of it.
///
/// It could not be asked in time, or the server did not take it. `None`
/// when the server accepted it. `what` names the request, as the line says
/// it: `redeploy`, `deploy`, `stop`.
#[must_use]
pub fn why_not_accepted(what: &str, answer: &Result<Response, E2eError>) -> Option<String> {
    match answer {
        Err(error) => Some(format!("the server could not be asked to {what}: {error}")),
        Ok(response) if !is_accepted(response) => {
            Some(format!("the server did not accept the {what}: {}", response.problem()))
        }
        Ok(_) => None,
    }
}

/// What came of a deploy that a check for a known bug needed to have
/// happened.
#[derive(Debug)]
pub struct WatchedDeploy {
    /// The server's answer to the request: an error when the server could
    /// not be asked in time.
    pub answer: Result<Response, E2eError>,
    /// How the deployment ended: `done`, `error`, `cancelled`, or `timeout`
    /// when it was still running when the wait ran out. `None` when the
    /// request was not accepted: nothing ran.
    pub ended: Option<String>,
}

impl WatchedDeploy {
    /// Why the deploy is not one a bug could have shown in: the server was
    /// not asked in time, did not accept the request, or the deployment
    /// never ended. `None` when it ended, however it ended.
    #[must_use]
    pub fn why_not_ran(&self) -> Option<String> {
        why_no_update_ran("deploy", &self.answer, &self.ended)
    }
}

/// Deploy `id` for a check that looks for a known bug in what the deploy
/// did, and wait for its deployment to end.
///
/// A request the server did not accept is not waited for.
/// [`WatchedDeploy::why_not_ran`] says when nothing came of the deploy that
/// a bug could have shown in.
///
/// # Errors
///
/// When the environment is not up.
pub async fn deploy_watched(
    env: &Env,
    api: &ApiClient,
    id: &str,
    rounds: usize,
) -> Result<WatchedDeploy, Failure> {
    let answer = api.application(id, ApplicationAction::Deploy).await;
    let ended = match &answer {
        Ok(response) if is_accepted(response) => {
            Some(env.wait_deploy(DeploymentKind::Application, id, rounds).await?)
        }
        _ => None,
    };
    Ok(WatchedDeploy { answer, ended })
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

/// Generate an ed25519 key pair with `ssh-keygen` on the runner host.
///
/// It lives in the run's work directory, and the function returns its private
/// and public halves. Two-node scenarios need a key whose private half the
/// scenario itself knows, to store through `POST /ssh-keys` as an operator
/// with a key of their own would.
///
/// # Errors
///
/// When `ssh-keygen` cannot be run or fails, or a half cannot be read.
pub async fn make_keypair(env: &Env) -> Result<(String, String), Failure> {
    let path = env.work_dir().join("owned-key");
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(env.work_dir().join("owned-key.pub"));
    let output = tokio::process::Command::new("ssh-keygen")
        .arg("-t")
        .arg("ed25519")
        .arg("-N")
        .arg("")
        .arg("-f")
        .arg(&path)
        .arg("-q")
        .output()
        .await
        .map_err(|error| Failure::new(format!("ssh-keygen could not be run: {error}")))?;
    if !output.status.success() {
        return Err(Failure::new(format!(
            "ssh-keygen failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let private = std::fs::read_to_string(&path).map_err(|error| {
        Failure::new(format!("the generated private key could not be read: {error}"))
    })?;
    let public =
        std::fs::read_to_string(env.work_dir().join("owned-key.pub")).map_err(|error| {
            Failure::new(format!("the generated public key could not be read: {error}"))
        })?;
    Ok((private, public.trim().to_owned()))
}

/// Put a public key into node B's `authorized_keys`, as an operator does on a
/// new server: through one `exec`, in an environment variable, never on a
/// command line.
///
/// # Errors
///
/// When there is no node B, or the key cannot be installed there.
pub async fn authorize_key_on_b(env: &Env, public: &str) -> Result<(), Failure> {
    const INSTALL: &str = "printf '%s\\n' \"$OXPLOY_E2E_PUBLIC_KEY\" >> /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys";
    let container = env.remote_container().ok_or_else(|| {
        Failure::new("node B was not started; register the scenario with Scenario::two_nodes")
    })?;
    let installed = env
        .host_exec(&container, &[format!("OXPLOY_E2E_PUBLIC_KEY={public}")], &["sh", "-c", INSTALL])
        .await?;
    if installed.succeeded() {
        Ok(())
    } else {
        Err(Failure::new(format!(
            "the public key is not on node B ({container}): exit {:?}: {}",
            installed.exit_code,
            installed.output().trim_end()
        )))
    }
}
/// Whether the S3 server answers yet.
pub async fn s3_answers(http: &reqwest::Client, s3: &str) -> bool {
    http.get(format!("{s3}/")).timeout(Duration::from_secs(2)).send().await.is_ok()
}

/// The webhook secret every fake-GitHub account of the scenarios is made with.
pub const GITHUB_WEBHOOK_SECRET: &str = "fake-github-webhook-secret";

/// Make a GitHub App account on the fake GitHub and return its `github_id`.
///
/// A git provider row, then its account naming the fake as the App's
/// GitHub, with a fresh RSA key the runner generated (the server signs
/// installation-token requests with it; the fake accepts any JWT and
/// mints by installation id).
pub async fn github_account(
    env: &Env,
    api: &ApiClient,
    name: &str,
    installation: &str,
) -> Result<String, Failure> {
    let organizations = api.organizations().await.map_err(Failure::from)?;
    let organization = organizations.data.first().map_or_else(String::new, |org| org.id.clone());
    let members = api.members(&organization).await.map_err(Failure::from)?;
    let user_id = members.first().map_or_else(String::new, |member| member.user_id.clone());
    let provider = api
        .post(
            "git-providers",
            serde_json::json!({ "name": name, "provider_type": "github", "organization_id": organization, "user_id": user_id }),
        )
        .await.map_err(Failure::from)?;
    accepted("create the git provider", &provider)?;
    let provider: serde_json::Value = provider.decode().map_err(Failure::from)?;
    let provider_id =
        provider.get("id").and_then(serde_json::Value::as_str).unwrap_or_default().to_owned();
    let key_path = std::env::temp_dir().join(format!(
        "oxploy-fake-gh-{}-{}",
        std::process::id(),
        ulid::Ulid::new()
    ));
    let generated = std::process::Command::new("ssh-keygen")
        .args(["-t", "rsa", "-b", "2048", "-m", "PEM", "-f"])
        .arg(&key_path)
        .args(["-N", "", "-q"])
        .status();
    let pem = std::fs::read_to_string(&key_path).map_err(Failure::from);
    let _ = std::fs::remove_file(&key_path);
    let _ = std::fs::remove_file(key_path.with_extension("pub"));
    let _ = generated;
    let pem = pem?;
    let account = api
        .post(
            &format!("github/{provider_id}/account"),
            serde_json::json!({
                "github_app_id": 424242,
                "github_installation_id": installation,
                "github_url": env.fake_github_url(),
                "github_private_key": pem,
                "github_webhook_secret": GITHUB_WEBHOOK_SECRET,
            }),
        )
        .await
        .map_err(Failure::from)?;
    accepted("create the GitHub account", &account)?;
    let account: serde_json::Value = account.decode().map_err(Failure::from)?;
    account
        .get("github_id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| Failure::new(format!("the account answer names no github_id: {account}")))
}

/// The parts of a `pull_request` webhook payload one builder assembles.
#[derive(Debug, Clone, Copy)]
pub struct PullEvent<'a> {
    /// The base URL the repository stands on.
    pub repo_base: &'a str,
    /// The action: `opened`, `synchronize`, `closed`.
    pub action: &'a str,
    /// The pull request number.
    pub number: u64,
    /// Its title.
    pub title: &'a str,
    /// The branch of its head.
    pub head_ref: &'a str,
    /// The commit of its head.
    pub head_sha: &'a str,
    /// The repository its head is in.
    pub head_full_name: &'a str,
    /// The branch it is opened against.
    pub base_ref: &'a str,
    /// Who opened it, as a login.
    pub author: &'a str,
    /// The base repository's owner.
    pub owner: &'a str,
    /// The base repository's name.
    pub repo: &'a str,
}

/// A `pull_request` webhook payload for `owner/repo`, as GitHub writes it.
#[must_use]
pub fn pull_request_event(event: PullEvent<'_>) -> serde_json::Value {
    let PullEvent {
        repo_base,
        action,
        number,
        title,
        head_ref,
        head_sha,
        head_full_name,
        base_ref,
        author,
        owner,
        repo,
    } = event;
    let full_name = format!("{owner}/{repo}");
    let from_fork = !head_full_name.eq_ignore_ascii_case(&full_name);
    serde_json::json!({
        "action": action,
        "number": number,
        "repository": { "full_name": full_name, "id": 111, "html_url": format!("{repo_base}/{full_name}"), "owner": { "login": owner } },
        "pull_request": {
            "number": number,
            "title": title,
            "html_url": format!("http://127.0.0.1/{full_name}/pull/{number}"),
            "head": { "ref": head_ref, "sha": head_sha, "repo": { "full_name": head_full_name, "id": if from_fork { 222 } else { 111 }, "fork": from_fork } },
            "base": { "ref": base_ref, "repo": { "full_name": full_name, "id": 111, "fork": false } },
            "user": { "login": author },
        },
    })
}

/// Sign and deliver a GitHub webhook to the server under test, as the App would.
pub async fn github_webhook(
    env: &Env,
    event: &str,
    payload: &serde_json::Value,
) -> Result<(u16, String), Failure> {
    github_webhook_signed(env, GITHUB_WEBHOOK_SECRET, event, payload).await
}

/// Sign and deliver a GitHub webhook with an explicit secret (an application's
/// manual webhook secret, for the manual-secret path).
pub async fn github_webhook_signed(
    env: &Env,
    secret: &str,
    event: &str,
    payload: &serde_json::Value,
) -> Result<(u16, String), Failure> {
    use hmac::{Hmac, Mac as _};
    use sha2::Sha256;
    let body = payload.to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|e| Failure::new(format!("the webhook signature cannot be made: {e}")))?;
    mac.update(body.as_bytes());
    let signature = hex::encode(mac.finalize().into_bytes());
    let response = env
        .http()
        .post(format!("{}github/webhook", env.api_base()))
        .header("X-GitHub-Event", event)
        .header("X-Hub-Signature-256", format!("sha256={signature}"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|e| Failure::from(E2eError::Http(e)))?;
    let status = response.status().as_u16();
    let text = response.text().await.map_err(|e| Failure::from(E2eError::Http(e)))?;
    Ok((status, text))
}

/// Create a GitHub-source application naming `github_id` (when it names
/// one) for `owner/repo` on the given builder, from the fake GitHub.
pub async fn github_app(
    api: &ApiClient,
    project: &str,
    name: &str,
    build_type: &str,
    owner: &str,
    repo: &str,
    github_id: Option<&str>,
) -> Result<App, Failure> {
    let created = api
        .post(
            "applications",
            serde_json::json!({ "name": name, "project_id": project, "build_type": build_type, "source_type": "github" }),
        )
        .await.map_err(Failure::from)?;
    accepted("create GitHub application", &created)?;
    let created: serde_json::Value = created.decode().map_err(Failure::from)?;
    let id = created.get("id").and_then(serde_json::Value::as_str).map(str::to_owned);
    let Some(id) = id else {
        return Err(Failure::new(format!("create application answered without an id: {created}")));
    };
    let app = App { id, name: name.to_owned() };
    let mut body = serde_json::json!({ "owner": owner, "repository": repo, "branch": "main", "build_path": "/" });
    if let Some(github_id) = github_id {
        body["github_id"] = serde_json::Value::String(github_id.to_owned());
    }
    let saved = api
        .post(&format!("applications/{}/save-github-provider", app.id), body)
        .await
        .map_err(Failure::from)?;
    accepted("save the GitHub source", &saved)?;
    Ok(app)
}

/// Turn preview deployments on for an application.
pub async fn enable_previews(api: &ApiClient, app_id: &str) -> Result<(), Failure> {
    let patched = api
        .patch(
            &format!("applications/{app_id}"),
            serde_json::json!({ "is_preview_deployments_active": true }),
        )
        .await
        .map_err(Failure::from)?;
    accepted("enable previews", &patched)
}

/// The preview deployments of an application, as the API lists them.
pub async fn previews_of(api: &ApiClient, app_id: &str) -> Vec<serde_json::Value> {
    let Ok(response) = api.get("preview-deployments?page=1&limit=100").await else {
        return Vec::new();
    };
    let Ok(body) = response.decode::<serde_json::Value>() else { return Vec::new() };
    body.get("data").and_then(serde_json::Value::as_array).map_or_else(Vec::new, |rows| {
        rows.iter()
            .filter(|row| {
                row.get("application_id").and_then(serde_json::Value::as_str) == Some(app_id)
            })
            .cloned()
            .collect()
    })
}

/// The pull request number a preview row names, as a number. The API
/// writes it as a string (the column is text), so a row may carry
/// either shape.
#[must_use]
pub fn pull_request_number_of(row: &serde_json::Value) -> Option<u64> {
    row.get("pull_request_number").and_then(|value| {
        value.as_u64().or_else(|| value.as_str().and_then(|text| text.parse::<u64>().ok()))
    })
}

/// Wait until a preview of `app_id` for pull request `number` stands, and
/// return its row, or an empty object when the rounds ran out.
pub async fn wait_preview(
    env: &Env,
    api: &ApiClient,
    app_id: &str,
    number: u64,
) -> serde_json::Value {
    for _ in 0..100 {
        if let Some(row) = previews_of(api, app_id)
            .await
            .into_iter()
            .find(|row| pull_request_number_of(row) == Some(number))
        {
            return row;
        }
        sleep(std::time::Duration::from_secs(3)).await;
    }
    let _ = env;
    serde_json::Value::Null
}

/// The host a preview of pull request `number` answers on, over the
/// application's domain (the default `{{pr_id}}.{{domain}}` template).
#[must_use]
pub fn preview_host(domain: &str, number: u64) -> String {
    format!("{number}.{domain}")
}

/// Create a registry row naming `gateway` (`host:port`) as its URL and
/// return its id. The throwaway registry needs no real credentials.
pub async fn create_registry(
    api: &ApiClient,
    name: &str,
    gateway: &str,
) -> Result<String, Failure> {
    let organizations = api.organizations().await.map_err(Failure::from)?;
    let organization_id = organizations.data.first().map_or_else(String::new, |org| org.id.clone());
    let created = api
        .post(
            "registry",
            serde_json::json!({
                "registry_name": name,
                "username": "e2e",
                "password": "e2e-pass-1",
                "registry_url": format!("http://{gateway}"),
                "registry_type": "self-hosted",
                "organization_id": organization_id,
            }),
        )
        .await
        .map_err(Failure::from)?;
    accepted("create the registry", &created)?;
    let created: serde_json::Value = created.decode().map_err(Failure::from)?;
    created
        .get("id")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| Failure::new(format!("create registry answered without an id: {created}")))
}

/// Build `dockerfile` into `tag` with the host's docker CLI and push it.
pub fn docker_build_push(dir: &std::path::Path, tag: &str) -> Result<(), Failure> {
    let run = |mut command: std::process::Command| -> Result<(), Failure> {
        let output = command.output().map_err(Failure::from)?;
        if !output.status.success() {
            let detail = String::from_utf8_lossy(&output.stderr);
            let tail: String =
                detail.chars().rev().take(600).collect::<String>().chars().rev().collect();
            return Err(Failure::new(format!("docker for {tag} failed: {tail}")));
        }
        Ok(())
    };
    {
        let mut command = std::process::Command::new("docker");
        command.args(["build", "-t", tag]).arg(dir);
        run(command)?;
    }
    {
        let mut command = std::process::Command::new("docker");
        command.args(["push", tag]);
        run(command)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::E2eError;
    use crate::env::Options;
    use crate::report::Out;
    use reqwest::StatusCode;
    use std::cell::Cell;
    use std::sync::{Arc, Mutex, PoisonError};

    // ---- a redeploy under a request loop ----

    /// The label the smoke gives this check.
    const LABEL: &str = "no failed requests during a redeploy";

    /// An answer the server gave.
    fn answer(code: u16, body: &str) -> Response {
        Response {
            status: StatusCode::from_u16(code).unwrap(),
            body: body.to_owned(),
            set_cookie: None,
        }
    }

    /// A redeploy as the request loop saw it: the server's `answer`, how the
    /// deployment `ended`, and `requests` answers of which `failures` were no
    /// 200.
    fn seen(
        answer: Result<Response, E2eError>,
        ended: Option<&str>,
        requests: usize,
        failures: &[u16],
    ) -> Redeploy {
        Redeploy {
            answer,
            ended: ended.map(str::to_owned),
            tally: Tally { requests, failures: failures.to_vec() },
        }
    }

    /// Forty clean requests: what the loop sees when the old task simply goes
    /// on serving.
    fn forty_clean(ended: Option<&str>) -> Redeploy {
        seen(Ok(answer(200, "{}")), ended, 40, &[])
    }

    #[test]
    fn a_redeploy_that_did_not_happen_fails_the_check_however_clean_the_requests_were() {
        let refused = seen(Ok(answer(403, r#"{"title":"Forbidden"}"#)), None, 40, &[]);
        assert_eq!(
            why_not_serving(&refused).unwrap_err(),
            r#"the server did not accept the redeploy: 403 Forbidden {"title":"Forbidden"}"#
        );
        // The previous deployment's `done` is the newest row there is once a
        // request was refused. It says nothing about the redeploy.
        let refused = seen(Ok(answer(502, r#"{"title":"Upstream Error"}"#)), Some("done"), 40, &[]);
        assert_eq!(
            why_not_serving(&refused).unwrap_err(),
            r#"the server did not accept the redeploy: 502 Bad Gateway {"title":"Upstream Error"}"#
        );
        for ended in ["error", "cancelled", "timeout"] {
            assert_eq!(
                why_not_serving(&forty_clean(Some(ended))).unwrap_err(),
                format!("the redeploy ended as {ended}"),
                "a redeploy that ended {ended} is not one the application was seen through"
            );
        }
        assert_eq!(
            why_not_serving(&forty_clean(None)).unwrap_err(),
            "the redeploy was accepted but never waited for"
        );
    }

    #[tokio::test]
    async fn a_redeploy_nobody_answered_fails_the_check_too() {
        // The request the smoke sends, to a port nothing listens on.
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let client = ApiClient::anonymous(&format!("http://127.0.0.1:{port}/api/v1/")).unwrap();
        let error = client.application("a1", ApplicationAction::Redeploy).await.unwrap_err();
        let why = why_not_serving(&seen(Err(error), None, 40, &[])).unwrap_err();
        assert!(why.starts_with("the server could not be asked to redeploy: http: "), "{why}");
    }

    #[test]
    fn few_requests_prove_nothing_and_a_failed_one_is_named() {
        let few = forty_clean(Some("done"));
        let few = Redeploy { tally: Tally { requests: MIN_REQUESTS - 1, ..few.tally }, ..few };
        assert_eq!(
            why_not_serving(&few).unwrap_err(),
            format!(
                "only {} requests were made, too few to prove anything (at least {MIN_REQUESTS} needed)",
                MIN_REQUESTS - 1
            )
        );
        let enough = forty_clean(Some("done"));
        let enough = Redeploy { tally: Tally { requests: MIN_REQUESTS, ..enough.tally }, ..enough };
        assert_eq!(why_not_serving(&enough).unwrap(), MIN_REQUESTS);

        let failed = seen(Ok(answer(200, "{}")), Some("done"), 411, &[503, 0]);
        assert_eq!(
            why_not_serving(&failed).unwrap_err(),
            "2 of 411 requests did not answer 200, with statuses [503, 0]"
        );
        assert_eq!(why_not_serving(&forty_clean(Some("done"))).unwrap(), 40);
    }

    #[tokio::test]
    async fn the_check_is_recorded_under_its_label_with_the_count_when_it_passes() {
        let (out, written) = Out::buffer();
        let mut env = Env::new(&Options::stand_in(), out).unwrap();
        kept_serving(
            &mut env,
            LABEL,
            &seen(Ok(answer(403, r#"{"title":"Forbidden"}"#)), None, 40, &[]),
        );
        kept_serving(&mut env, LABEL, &forty_clean(Some("done")));
        assert_eq!(
            text(&written),
            "FAIL   no failed requests during a redeploy: the server did not accept the redeploy: \
             403 Forbidden {\"title\":\"Forbidden\"}\n\
             PASS   no failed requests during a redeploy: 40 of 40 requests answered 200\n"
        );
        assert_eq!(env.failed_checks(), [LABEL]);
        assert_eq!(env.check_summary(), "1 passed, 1 failed, 0 known bugs");
    }

    // ---- a deploy that a check for a known bug watched ----

    /// A deploy as a check for a known bug saw it: the server's `answer` and
    /// how the deployment `ended`.
    fn watched(answer: Result<Response, E2eError>, ended: Option<&str>) -> WatchedDeploy {
        WatchedDeploy { answer, ended: ended.map(str::to_owned) }
    }

    #[test]
    fn a_deploy_that_was_refused_or_never_ended_is_not_one_a_bug_could_have_shown_in() {
        let refused = watched(Ok(answer(403, r#"{"title":"Forbidden"}"#)), None);
        assert_eq!(
            refused.why_not_ran().as_deref(),
            Some("the server did not accept the deploy: 403 Forbidden {\"title\":\"Forbidden\"}")
        );
        // The previous deployment's `done` is the newest row there is once a request was refused. It
        // says nothing about this deploy.
        let refused = watched(Ok(answer(502, r#"{"title":"Upstream Error"}"#)), Some("done"));
        assert_eq!(
            refused.why_not_ran().as_deref(),
            Some(
                "the server did not accept the deploy: 502 Bad Gateway {\"title\":\"Upstream Error\"}"
            )
        );
        assert_eq!(
            watched(Ok(answer(200, "{}")), Some("timeout")).why_not_ran().as_deref(),
            Some("the deploy ended as timeout")
        );
        assert_eq!(
            watched(Ok(answer(200, "{}")), None).why_not_ran().as_deref(),
            Some("the deploy was accepted but never waited for")
        );
        // It ended, however it ended: what came of it is what the check reads.
        for ended in ["done", "error", "cancelled"] {
            assert!(
                watched(Ok(answer(200, "{}")), Some(ended)).why_not_ran().is_none(),
                "a deploy that ended {ended} ran"
            );
        }
    }

    #[tokio::test]
    async fn a_deploy_nobody_answered_is_not_one_either() {
        // The request the smoke sends, to a port nothing listens on.
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let client = ApiClient::anonymous(&format!("http://127.0.0.1:{port}/api/v1/")).unwrap();
        let error = client.application("a1", ApplicationAction::Deploy).await.unwrap_err();
        let why = watched(Err(error), None).why_not_ran().unwrap();
        assert!(why.starts_with("the server could not be asked to deploy: http: "), "{why}");
    }

    fn text(written: &Arc<Mutex<Vec<u8>>>) -> String {
        String::from_utf8(written.lock().unwrap_or_else(PoisonError::into_inner).clone()).unwrap()
    }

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
