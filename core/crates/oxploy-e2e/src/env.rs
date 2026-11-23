//! One clean environment for a scenario: the throwaway containers, the server
//! process, and the clients the scenario talks to.

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use bollard::Docker;
use rand::RngCore;
use reqwest::Client;
use serde_json::Value;
use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};

use crate::api::ApiClient;
use crate::api::newest;
use crate::checks::Checks;
use crate::docker::{ExecResult, ServiceDetails, Throwaway};
use crate::git::{GitRepo, GitServer};
use crate::report::Out;
use crate::sink::Sink;
use crate::{E2eError, Failure};

/// The port the daemon inside `docker:dind` listens on, without TLS.
const DIND_PORT: u16 = 2375;

/// The port the proxy answers on inside the throwaway Docker host.
const WEB_PORT: u16 = 80;

/// The port Postgres listens on.
const POSTGRES_PORT: u16 = 5432;

/// The port the S3 server listens on.
const S3_PORT: u16 = 8333;

/// How many tries the throwaway containers get to answer, two seconds apart.
const STARTUP_TRIES: usize = 90;

/// How long the server gets to leave before it is killed.
const SHUTDOWN: Duration = Duration::from_secs(20);

/// How many lines of the server log a failed run prints.
const LOG_LINES: usize = 80;

/// How many lines of a failed command's error a check line repeats.
const STDERR_LINES: usize = 3;

/// How many characters of each of those lines.
const STDERR_LINE_CHARS: usize = 160;

/// Where the runner finds things.
#[derive(Debug, Clone)]
pub struct Options {
    /// The `oxploy` binary under test.
    pub oxploy_bin: PathBuf,
    /// Under it every run gets its own work directory.
    pub work_root: PathBuf,
    /// The daemon that runs the throwaway containers, in `DOCKER_HOST` syntax.
    pub docker_host: String,
    /// The Docker-in-Docker image.
    pub image_dind: String,
    /// The Postgres image.
    pub image_postgres: String,
    /// The S3 server image.
    pub image_s3: String,
    /// Keep the work directory when the run ends.
    pub keep_work_dir: bool,
}

impl Options {
    /// Read the options from the environment.
    ///
    /// # Errors
    ///
    /// When the home directory cannot be found or the work root is relative.
    pub fn from_env() -> Result<Self, E2eError> {
        let oxploy_bin = match std::env::var_os("OXPLOY_BIN") {
            Some(path) => PathBuf::from(path),
            // The runner and the product are built side by side.
            None => std::env::current_exe()?
                .parent()
                .filter(|dir| !dir.as_os_str().is_empty())
                .ok_or_else(|| {
                    E2eError::Other("cannot tell where the runner was built".to_owned())
                })?
                .join("oxploy"),
        };
        let requested = std::env::var_os("OXPLOY_E2E_WORK_ROOT").map(PathBuf::from);
        let work_root = work_root(requested.as_deref(), &home_dir()?);
        if !work_root.is_absolute() {
            return Err(E2eError::Other(format!(
                "the work root {} is not an absolute path",
                work_root.display()
            )));
        }
        Ok(Self {
            oxploy_bin,
            work_root,
            docker_host: env_or("DOCKER_HOST", crate::docker::DEFAULT_DOCKER_HOST),
            image_dind: env_or("OXPLOY_E2E_IMAGE_DIND", "docker:29-dind"),
            image_postgres: env_or("OXPLOY_E2E_IMAGE_POSTGRES", "postgres:16-alpine"),
            image_s3: env_or("OXPLOY_E2E_IMAGE_S3", "chrislusf/seaweedfs:latest"),
            keep_work_dir: std::env::var_os("OXPLOY_E2E_KEEP_WORK_DIR").is_some(),
        })
    }

    /// Options that need nothing from the machine: for tests of the runner.
    #[cfg(test)]
    #[must_use]
    pub fn stand_in() -> Self {
        Self {
            // Any existing file: these tests fail at the daemon, which is reached after it.
            oxploy_bin: std::env::current_exe().unwrap_or_default(),
            work_root: PathBuf::from("runs"),
            docker_host: "tcp://127.0.0.1:9".to_owned(),
            image_dind: String::new(),
            image_postgres: String::new(),
            image_s3: String::new(),
            keep_work_dir: false,
        }
    }
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

fn home_dir() -> Result<PathBuf, E2eError> {
    std::env::home_dir().ok_or_else(|| E2eError::Other("cannot find the home directory".to_owned()))
}

/// The directory the runs keep their files under.
///
/// It must not be under `/tmp`: the Docker-in-Docker image mounts its own
/// empty `/tmp` over the work directory, which hides the proxy's config files
/// from the proxy and makes every domain answer 404. Anything there is moved
/// to the cache directory instead.
#[must_use]
pub fn work_root(requested: Option<&Path>, home: &Path) -> PathBuf {
    match requested {
        None => home.join(".cache").join("oxploy-e2e"),
        Some(requested) if requested.starts_with("/tmp") => home.join(".cache").join("oxploy-e2e"),
        Some(requested) => requested.to_path_buf(),
    }
}

fn free_port() -> Result<u16, E2eError> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0_u8; bytes];
    rand::rng().fill_bytes(&mut buffer);
    hex::encode(buffer)
}

/// The last `lines` lines of a text file, in order, without terminal colour codes.
fn tail(path: &Path, lines: usize) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let skip = text.lines().count().saturating_sub(lines);
    text.lines().skip(skip).map(without_colour_codes).collect()
}

/// The last lines of what a command wrote to stderr, on one line, each cut
/// short: enough to say why it failed, little enough to read.
fn stderr_tail(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let skip = text.lines().count().saturating_sub(STDERR_LINES);
    text.lines()
        .skip(skip)
        .map(|line| without_colour_codes(line).chars().take(STDERR_LINE_CHARS).collect::<String>())
        .collect::<Vec<_>>()
        .join(" | ")
}

/// A line without its terminal colour codes. The server writes them; a dump
/// must read the same in a CI log or a file as it does on a terminal.
fn without_colour_codes(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    let mut rest = line.chars();
    while let Some(c) = rest.next() {
        // An escape sequence is ESC, `[`, then parameters up to a final byte in `@`..`~`.
        if c == '\u{1b}' && rest.next() == Some('[') {
            rest.by_ref().take_while(|c| !('\u{40}'..='\u{7e}').contains(c)).for_each(drop);
            continue;
        }
        plain.push(c);
    }
    plain
}

/// Where the runner reaches a port a throwaway container published.
fn required_port(container: &Throwaway, port: u16) -> Result<SocketAddr, Failure> {
    container.ports.get(&port).copied().ok_or_else(|| {
        Failure::new(format!("{} did not report where it published port {port}", container.name))
    })
}

/// A clean environment. [`Env::up`] brings it here and installs the product
/// into it; [`Env::teardown`] removes every trace of it.
#[derive(Debug)]
pub struct Env {
    options: Options,
    run_id: String,
    work_dir: PathBuf,
    data_dir: PathBuf,
    out: Out,
    checks: Checks,
    http: Client,
    host: Option<Docker>,
    inner: Option<Docker>,
    dind: Option<SocketAddr>,
    traefik: Option<SocketAddr>,
    s3: Option<SocketAddr>,
    api_port: u16,
    postgres_port: Option<u16>,
    sink: Option<Sink>,
    git: Option<GitServer>,
    repos: HashMap<String, Arc<GitRepo>>,
    server: Option<Child>,
    admin: Option<ApiClient>,
    admin_email: String,
    admin_password: String,
    data_key: String,
    secret: String,
}

impl Env {
    /// An environment for a new run. Nothing is started yet.
    ///
    /// # Errors
    ///
    /// When no HTTP client can be built.
    pub fn new(options: &Options, out: Out) -> Result<Self, E2eError> {
        let run_id = ulid::Ulid::new().to_string().to_lowercase();
        let work_dir = options.work_root.join(&run_id);
        Ok(Self {
            options: options.clone(),
            run_id,
            data_dir: work_dir.join("data"),
            work_dir,
            checks: Checks::new(out.clone()),
            http: Client::builder().build()?,
            out,
            host: None,
            inner: None,
            dind: None,
            traefik: None,
            s3: None,
            api_port: free_port()?,
            postgres_port: None,
            sink: None,
            git: None,
            repos: HashMap::new(),
            server: None,
            admin: None,
            admin_email: "admin@example.com".to_owned(),
            admin_password: "Sm0ke-Test-Passw0rd!".to_owned(),
            data_key: random_hex(32),
            secret: random_hex(32),
        })
    }

    /// This run's id. It is in every container name and in the work directory's name.
    #[must_use]
    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    /// Where this run keeps its files.
    #[must_use]
    pub fn work_dir(&self) -> &Path {
        &self.work_dir
    }

    /// The number of checks that passed, failed and so on, in words.
    #[must_use]
    pub fn check_summary(&self) -> String {
        self.checks.summary()
    }

    /// The labels of the checks that failed.
    #[must_use]
    pub fn failed_checks(&self) -> &[String] {
        self.checks.failed()
    }

    /// The daemon the product under test uses: the one inside `docker:dind`.
    #[must_use]
    pub fn inner(&self) -> Option<&Docker> {
        self.inner.as_ref()
    }

    // ---- checks ----

    /// Print a section heading.
    pub fn section(&mut self, title: &str) {
        self.checks.section(title);
    }

    /// Record `actual == expected` as a pass, anything else as a failure.
    pub fn eq<T: PartialEq + std::fmt::Display>(&mut self, label: &str, actual: T, expected: T) {
        self.checks.eq(label, actual, expected);
    }

    /// Record `ok` as a pass, with `detail` saying what went wrong when it is not.
    pub fn is(&mut self, label: &str, ok: bool, detail: impl FnOnce() -> String) {
        self.checks.is(label, ok, detail);
    }

    /// Record a pass.
    pub fn pass(&mut self, label: &str) {
        self.checks.pass(label);
    }

    /// Record a failure and go on.
    pub fn fail(&mut self, label: &str, detail: impl AsRef<str>) {
        self.checks.fail(label, detail);
    }

    /// A product bug that another plan step fixes: reported, never a failure.
    pub fn known_bug(
        &mut self,
        bug: impl FnOnce() -> String,
        step: &'static str,
        still_present: bool,
        fixed_name: &str,
    ) {
        self.checks.known_bug(bug, step, still_present, fixed_name);
    }

    /// A prerequisite the scenario cannot go on without.
    ///
    /// # Errors
    ///
    /// When `value` is `None`.
    pub fn need<T>(&self, label: &str, value: Option<T>) -> Result<T, Failure> {
        self.checks.need(label, value)
    }

    /// Stop the scenario here: what comes next would report false results.
    /// The `ABORT` line says why.
    pub fn abort(&self, reason: impl std::fmt::Display) -> Failure {
        self.checks.abort(reason.to_string())
    }

    /// An identifier the server has to give. Without it the scenario cannot go
    /// on, and the `ABORT` line says why there is none.
    pub fn need_id(&self, what: &str, answer: Result<String, E2eError>) -> Result<String, Failure> {
        match answer {
            Ok(id) if !id.is_empty() => Ok(id),
            Ok(_) => Err(self.checks.abort(format!("{what} is empty"))),
            Err(error) => Err(self.checks.abort(format!("{what}: {error}"))),
        }
    }

    // ---- addresses ----

    /// The root of the API, with a trailing slash.
    #[must_use]
    pub fn api_base(&self) -> String {
        format!("http://127.0.0.1:{}/api/v1/", self.api_port)
    }

    /// Where the server under test reaches the webhook sink.
    #[must_use]
    pub fn sink_url(&self) -> String {
        self.sink.as_ref().map_or_else(String::new, Sink::url)
    }

    /// Where the server under test clones the repository with a Dockerfile
    /// from.
    #[must_use]
    pub fn git_url(&self) -> String {
        self.git_url_of(crate::git::DOCKERFILE_REPO)
    }

    /// Where the server under test clones the repository `name` from.
    #[must_use]
    pub fn git_url_of(&self, name: &str) -> String {
        self.git.as_ref().map_or_else(String::new, |git| git.url(name))
    }

    /// A repository, to add a commit to it while the server is not looking.
    #[must_use]
    pub fn git_repo(&self, name: &str) -> Option<Arc<GitRepo>> {
        self.repos.get(name).cloned()
    }

    /// The log the server under test writes for the deploys of one application.
    #[must_use]
    pub fn deployment_log(&self, application_id: &str) -> String {
        let log = self.data_dir.join("deployments").join(application_id).join("log");
        std::fs::read_to_string(log).unwrap_or_default()
    }

    /// The S3 server, as the server under test reaches it.
    #[must_use]
    pub fn s3_url(&self) -> String {
        format!(
            "http://{}",
            self.s3.map_or_else(|| "127.0.0.1:0".to_owned(), |addr| addr.to_string())
        )
    }

    /// How many bodies posted to the webhook sink contain `needle`.
    #[must_use]
    pub fn sink_count(&self, needle: &str) -> usize {
        self.sink.as_ref().map_or(0, |sink| sink.count_containing(needle))
    }

    /// Every JSON body posted to the webhook sink, in the order they arrived.
    #[must_use]
    pub fn sink_json(&self) -> Vec<Value> {
        self.sink.as_ref().map_or_else(Vec::new, Sink::json_bodies)
    }

    /// The proxy's address: send a request here with a `Host` header to reach an application.
    #[must_use]
    pub fn traefik(&self) -> Option<SocketAddr> {
        self.traefik
    }

    /// An HTTP client for requests of the scenario's own, such as the proxy.
    #[must_use]
    pub fn http(&self) -> Client {
        self.http.clone()
    }

    fn postgres_url(&self) -> String {
        format!("postgres://oxploy:oxploy@127.0.0.1:{}/oxploy", self.postgres_port.unwrap_or(0))
    }

    /// The server under test's admin password.
    #[must_use]
    pub fn admin_password(&self) -> &str {
        &self.admin_password
    }

    // ---- clients ----

    /// A client logged in as the admin the environment created.
    ///
    /// # Errors
    ///
    /// When the environment is not up.
    pub fn api(&self) -> Result<ApiClient, Failure> {
        self.admin.clone().ok_or_else(|| Failure::new("the environment has no admin yet"))
    }

    /// A client that is not logged in.
    ///
    /// # Errors
    ///
    /// When the environment is not up.
    pub fn anonymous(&self) -> Result<ApiClient, Failure> {
        Ok(ApiClient::anonymous(&self.api_base())?)
    }

    /// Log in as `email`; `None` when the server gave no session cookie.
    pub async fn login(&self, email: &str, password: &str) -> Option<ApiClient> {
        ApiClient::login(&self.api_base(), email, password).await.ok()
    }

    /// `GET http://<proxy>/` with `Host: host`: the status, or 0 when nothing answered.
    pub async fn route(&self, host: &str) -> u16 {
        self.fetch(host).await.status
    }

    /// `GET http://<proxy>/` with `Host: host`: the status and the body.
    pub async fn fetch(&self, host: &str) -> Answer {
        let Some(traefik) = self.traefik else {
            return Answer::default();
        };
        fetch_once(&self.http, traefik, host).await
    }

    /// Ask the proxy until `host` answers `expected`, or `rounds` times, two
    /// seconds apart. Returns what it answers in the end: the proxy picks a
    /// new route up a moment after the config is written.
    pub async fn wait_route(&self, host: &str, expected: u16, rounds: usize) -> u16 {
        self.wait_route_every(host, expected, rounds, Duration::from_secs(2)).await
    }

    async fn wait_route_every(
        &self,
        host: &str,
        expected: u16,
        rounds: usize,
        pause: Duration,
    ) -> u16 {
        let mut status = self.route(host).await;
        for _ in 0..rounds {
            if status == expected {
                break;
            }
            sleep(pause).await;
            status = self.route(host).await;
        }
        status
    }

    // ---- the proxy and the daemons ----

    /// `{{.Swarm.LocalNodeState}}` of the daemon the product uses.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn swarm_state(&self) -> Result<String, Failure> {
        Ok(crate::docker::swarm_state(self.dd()?).await?)
    }

    /// How many networks of the daemon the product uses carry exactly this name.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn network_count(&self, name: &str) -> Result<usize, Failure> {
        Ok(crate::docker::network_count(self.dd()?, name).await?)
    }

    /// Everything the checks read from one service; `None` when there is no such service.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn service(&self, name: &str) -> Result<Option<ServiceDetails>, Failure> {
        Ok(crate::docker::service(self.dd()?, name).await?)
    }

    /// The `REPLICAS` column of `docker service ls` for one service; an empty string when there is no such service.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn service_replicas(&self, name: &str) -> Result<String, Failure> {
        Ok(self.service(name).await?.map_or_else(String::new, |service| service.replicas()))
    }

    /// The names of every service on the daemon the product uses.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn service_names(&self) -> Result<Vec<String>, Failure> {
        Ok(crate::docker::service_names(self.dd()?).await?)
    }

    /// Every service, container, volume and network on the daemon the product
    /// uses whose name contains `needle`, each with its kind.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn objects_named(&self, needle: &str) -> Result<Vec<String>, Failure> {
        Ok(crate::docker::inventory(self.dd()?).await?.named(needle))
    }

    /// Ask [`Env::objects_named`] until nothing carries `needle`, or `rounds`
    /// times, two seconds apart. Returns what is left in the end: Swarm
    /// removes a service's containers a moment after the service.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn wait_until_gone(
        &self,
        needle: &str,
        rounds: usize,
    ) -> Result<Vec<String>, Failure> {
        let mut left = self.objects_named(needle).await?;
        for _ in 0..rounds {
            if left.is_empty() {
                break;
            }
            sleep(Duration::from_secs(2)).await;
            left = self.objects_named(needle).await?;
        }
        Ok(left)
    }

    /// The id of the first running container whose name contains `name`.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn container(&self, name: &str) -> Result<Option<String>, Failure> {
        Ok(crate::docker::container_id(self.dd()?, name).await?)
    }

    /// `docker exec` in the first running container whose name contains `name`.
    ///
    /// # Errors
    ///
    /// When there is no such container, or the throwaway Docker host cannot be asked.
    pub async fn exec_in(
        &self,
        name: &str,
        env: &[String],
        cmd: &[&str],
    ) -> Result<ExecResult, Failure> {
        let container = self
            .container(name)
            .await?
            .ok_or_else(|| Failure::new(format!("no container named {name} is running")))?;
        self.exec(&container, env, cmd).await
    }

    /// `docker exec` in one container, by id or name.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn exec(
        &self,
        container: &str,
        env: &[String],
        cmd: &[&str],
    ) -> Result<ExecResult, Failure> {
        Ok(crate::docker::exec(self.dd()?, container, env, cmd).await?)
    }

    /// `docker run --rm --network NETWORK IMAGE CMD...`: what the container wrote.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn run_once(
        &self,
        network: &str,
        image: &str,
        cmd: &[&str],
        env: &[String],
    ) -> Result<String, Failure> {
        Ok(crate::docker::run_once(self.dd()?, network, image, cmd, env).await?)
    }

    fn dd(&self) -> Result<&Docker, Failure> {
        self.inner
            .as_ref()
            .ok_or_else(|| Failure::new("the throwaway Docker daemon never answered"))
    }

    // ---- waiting ----

    /// Ask `probe` until it says yes, or `rounds` times, `pause` apart.
    pub async fn wait_for<F, Fut>(&self, rounds: usize, pause: Duration, mut probe: F) -> bool
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = bool>,
    {
        for _ in 0..rounds {
            if probe().await {
                return true;
            }
            sleep(pause).await;
        }
        false
    }

    /// Wait until a service shows these replicas, as `docker service ls` counts them. Returns what it shows in the end.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn wait_service(
        &self,
        name: &str,
        replicas: &str,
        rounds: usize,
    ) -> Result<String, Failure> {
        let mut shown = self.service_replicas(name).await?;
        for _ in 0..rounds {
            if shown == replicas {
                break;
            }
            sleep(Duration::from_secs(2)).await;
            shown = self.service_replicas(name).await.unwrap_or_default();
        }
        Ok(shown)
    }

    /// Wait until the newest deployment of something is no longer `running`, and return its status; `timeout` when it never got there.
    ///
    /// # Errors
    ///
    /// When the environment is not up.
    pub async fn wait_deploy(
        &self,
        kind: crate::api::DeploymentKind,
        id: &str,
        rounds: usize,
    ) -> Result<String, Failure> {
        let api = self.api()?;
        // The deployment row appears a moment after the request returns.
        sleep(Duration::from_secs(2)).await;
        for _ in 0..rounds {
            let deployments = api.deployments(kind, id).await.unwrap_or_default();
            let status = newest(&deployments).and_then(|deployment| deployment.status.clone());
            if status.as_deref().is_some_and(|status| status != "running") {
                return Ok(status.unwrap_or_default());
            }
            sleep(Duration::from_secs(3)).await;
        }
        Ok("timeout".to_owned())
    }

    // ---- bring up ----

    /// Bring the environment up: the containers, then a clean install of the
    /// product in the Docker-in-Docker host, then the admin account. Every
    /// step that is a product check is recorded as one.
    ///
    /// # Errors
    ///
    /// When any step fails. What was started is left for [`Env::teardown`].
    pub async fn up(&mut self) -> Result<(), Failure> {
        self.out.line(format!("== Starting throwaway environment in {}", self.work_dir.display()));
        std::fs::create_dir_all(&self.data_dir)?;
        if !self.options.oxploy_bin.is_file() {
            return Err(Failure::new(format!(
                "there is no oxploy binary at {}; build it with `cargo build -p oxploy-cli`, or point OXPLOY_BIN at one",
                self.options.oxploy_bin.display()
            )));
        }
        let docker = crate::docker::connect(&self.options.docker_host).await?;
        self.host = Some(docker.clone());
        self.start_containers(&docker).await?;
        self.wait_for_daemons().await?;
        self.start_local_servers().await?;
        self.install().await?;
        self.create_admin().await?;
        Ok(())
    }

    async fn start_containers(&mut self, docker: &Docker) -> Result<(), Failure> {
        // The same path inside and outside: the proxy, which runs in the
        // Docker-in-Docker host, reads the config the server writes out here.
        let data = self.data_dir.display().to_string();
        // Swarm, its network and every service live in here, so the host's own Docker is only asked for these three containers.
        let dind = crate::docker::start(
            docker,
            &crate::docker::Spec {
                run_id: self.run_id.clone(),
                role: "dind",
                image: &self.options.image_dind,
                // An empty value switches TLS off: the daemon answers on 2375, on loopback only.
                env: vec!["DOCKER_TLS_CERTDIR=".to_owned()],
                cmd: Vec::new(),
                privileged: true,
                binds: vec![format!("{data}:{data}")],
                ports: vec![DIND_PORT, WEB_PORT],
            },
        )
        .await?;
        self.note_started(&dind);
        self.dind = Some(required_port(&dind, DIND_PORT)?);
        self.traefik = dind.ports.get(&WEB_PORT).copied();

        let postgres = crate::docker::start(
            docker,
            &crate::docker::Spec {
                run_id: self.run_id.clone(),
                role: "postgres",
                image: &self.options.image_postgres,
                env: vec![
                    "POSTGRES_USER=oxploy".to_owned(),
                    "POSTGRES_PASSWORD=oxploy".to_owned(),
                    "POSTGRES_DB=oxploy".to_owned(),
                ],
                cmd: Vec::new(),
                privileged: false,
                binds: Vec::new(),
                ports: vec![POSTGRES_PORT],
            },
        )
        .await?;
        self.note_started(&postgres);
        self.postgres_port = Some(required_port(&postgres, POSTGRES_PORT)?.port());

        let s3 = crate::docker::start(
            docker,
            &crate::docker::Spec {
                run_id: self.run_id.clone(),
                role: "s3",
                image: &self.options.image_s3,
                env: Vec::new(),
                cmd: vec!["server".to_owned(), "-s3".to_owned(), "-dir=/data".to_owned()],
                privileged: false,
                binds: Vec::new(),
                ports: vec![S3_PORT],
            },
        )
        .await?;
        self.note_started(&s3);
        self.s3 = Some(required_port(&s3, S3_PORT)?);
        Ok(())
    }

    fn note_started(&self, container: &Throwaway) {
        let ports: Vec<String> =
            container.ports.iter().map(|(port, addr)| format!("{port} on {addr}")).collect();
        self.out.line(format!("started {} ({})", container.name, ports.join(", ")));
    }

    async fn wait_for_daemons(&mut self) -> Result<(), Failure> {
        let dind = self.dind.ok_or_else(|| {
            Failure::new("the Docker-in-Docker container reported no daemon port")
        })?;
        let mut inner = None;
        for _ in 0..STARTUP_TRIES {
            if let Ok(client) = crate::docker::connect_inner(dind)
                && client.ping().await.is_ok()
                && self.postgres_ready().await
            {
                inner = Some(client);
                break;
            }
            sleep(Duration::from_secs(2)).await;
        }
        self.inner = inner;
        if self.inner.is_none() {
            return Err(Failure::new(format!(
                "the throwaway containers did not answer in {} seconds",
                STARTUP_TRIES * 2
            )));
        }
        Ok(())
    }

    /// Whether the harness's Postgres takes connections over TCP.
    ///
    /// Over TCP, on purpose. The image's entrypoint runs a temporary server
    /// on its Unix socket alone while it sets the database up, and
    /// `pg_isready` on the socket answers yes during that phase. The next
    /// step connects over TCP and lands in the gap: on the Docker test bed
    /// that failed `oxploy migrate` once in thirteen environments, before
    /// any scenario had started.
    async fn postgres_ready(&self) -> bool {
        let Some(host) = &self.host else {
            return false;
        };
        let Ok(Some(container)) =
            crate::docker::container_id(host, &format!("oxploy-e2e-{}-postgres", self.run_id))
                .await
        else {
            return false;
        };
        crate::docker::exec(
            host,
            &container,
            &[],
            &["pg_isready", "-h", "127.0.0.1", "-U", "oxploy"],
        )
        .await
        .is_ok_and(|result| result.succeeded())
    }

    /// The Git repositories the runner writes for every environment.
    fn sample_repos(&self) -> Result<Vec<(/* name */ &'static str, Arc<GitRepo>)>, E2eError> {
        Ok(vec![
            (
                crate::git::DOCKERFILE_REPO,
                Arc::new(GitRepo::init(&self.work_dir.join(crate::git::DOCKERFILE_REPO))?),
            ),
            (
                crate::git::NIXPACKS_REPO,
                Arc::new(GitRepo::write(
                    &self.work_dir.join(crate::git::NIXPACKS_REPO),
                    &[(crate::git::PAGE, crate::git::FIRST_PAGE)],
                )?),
            ),
        ])
    }

    async fn start_local_servers(&mut self) -> Result<(), Failure> {
        let repos = self.sample_repos()?;
        self.repos = repos.iter().map(|(name, repo)| ((*name).to_owned(), repo.clone())).collect();
        self.git = Some(GitServer::start(&repos).await?);
        self.sink = Some(Sink::start().await?);
        Ok(())
    }

    /// The environment the `oxploy` binary runs with.
    fn product_env(&self) -> Vec<(String, String)> {
        let docker_host =
            self.dind.map_or_else(|| "127.0.0.1:9".to_owned(), |addr| format!("tcp://{addr}"));
        vec![
            ("DOCKER_HOST".to_owned(), docker_host),
            ("DATABASE_URL".to_owned(), self.postgres_url()),
            ("OXPLOY_DATA_KEY".to_owned(), self.data_key.clone()),
            ("OXPLOY_SECRET".to_owned(), self.secret.clone()),
            ("OXPLOY_DATA_DIR".to_owned(), self.data_dir.display().to_string()),
        ]
    }

    async fn oxploy(&self, args: &[&str]) -> Result<std::process::Output, E2eError> {
        Ok(Command::new(&self.options.oxploy_bin)
            .args(args)
            .envs(self.product_env())
            .output()
            .await?)
    }

    /// `text` with the database's password out of it: a command's error may
    /// repeat the URL it was given.
    fn redacted(&self, text: &str) -> String {
        text.replace(
            &self.postgres_url(),
            &self.postgres_url().replacen("oxploy:oxploy@", "oxploy:****@", 1),
        )
    }

    /// Run an `oxploy` command and record whether it succeeded. A failure
    /// says what the command said, or the reason would stay in a log nobody
    /// reads on a green run.
    async fn product_check(&mut self, label: &str, args: &[&str]) -> Result<(), Failure> {
        let output = match self.oxploy(args).await {
            Ok(output) => output,
            Err(error) => return Err(Failure::new(format!("{label}: {error}"))),
        };
        let code = output
            .status
            .code()
            .map_or_else(|| String::from("<killed by a signal>"), |code| code.to_string());
        let why = format!("exit code {code}: {}", self.redacted(&stderr_tail(&output.stderr)));
        self.checks.is(label, code == "0", || why.clone());
        if code != "0" {
            return Err(Failure::new(format!("{label}: {why}")));
        }
        Ok(())
    }

    async fn install(&mut self) -> Result<(), Failure> {
        self.checks.section("Install");
        self.product_check("migrations apply to an empty Postgres", &["migrate"]).await?;
        let data = self.data_dir.display().to_string();
        let url = self.postgres_url();
        self.product_check(
            "setup works on a fresh host",
            &["setup", "--proxy", "traefik", "--data-dir", &data, "--database-url", &url],
        )
        .await?;
        let state = self.swarm_state().await?;
        self.checks.eq("setup started Swarm", state.as_str(), "active");
        let networks = self.network_count("oxploy-network").await?;
        self.checks.eq("setup created the shared network", networks, 1);
        self.start_server().await
    }

    async fn start_server(&mut self) -> Result<(), Failure> {
        self.spawn_server()?;
        self.wait_healthy("server boots and reports healthy").await
    }

    /// Start the server under test on the environment's port. The log is
    /// appended to, so it holds every life of the server.
    fn spawn_server(&mut self) -> Result<(), Failure> {
        let log = self.work_dir.join("server.log");
        let out = std::fs::OpenOptions::new().create(true).append(true).open(&log)?;
        let err = out.try_clone()?;
        let bind = format!("127.0.0.1:{}", self.api_port);
        let data = self.data_dir.display().to_string();
        let child = Command::new(&self.options.oxploy_bin)
            .args([
                "serve",
                "--bind",
                &bind,
                "--data-dir",
                &data,
                "--admin-url",
                &format!("http://{bind}"),
            ])
            .envs(self.product_env())
            // Warnings only: the log is dumped when a run fails, and it must stay short enough to read.
            .env("RUST_LOG", "warn")
            .current_dir(&self.work_dir)
            .stdout(Stdio::from(out))
            .stderr(Stdio::from(err))
            // A runner that dies without tearing down must not leave a server behind.
            .kill_on_drop(true)
            .spawn()?;
        self.server = Some(child);
        Ok(())
    }

    /// Wait until the server answers its health check, and record whether it
    /// does. Thirty seconds, as the smoke script allowed.
    async fn wait_healthy(&mut self, label: &str) -> Result<(), Failure> {
        self.wait_for(30, Duration::from_secs(1), || async {
            let Ok(api) = self.anonymous() else {
                return false;
            };
            api.health().await.is_ok()
        })
        .await;
        let status = match self.anonymous()?.health().await {
            Ok(health) => health.status,
            Err(error) => format!("<no health answer: {error}>"),
        };
        self.checks.eq(label, status.as_str(), "ok");
        Ok(())
    }

    /// Kill the server under test at once, as `kill -9` does: it gets no
    /// chance to finish what it was doing. Returns whether there was a
    /// server to kill.
    pub async fn kill_server(&mut self) -> bool {
        let Some(mut server) = self.server.take() else {
            return false;
        };
        server.kill().await.is_ok()
    }

    /// Start the server again after [`Env::kill_server`], on the same port,
    /// database and data directory, and record whether it comes back.
    ///
    /// # Errors
    ///
    /// When the server cannot be started.
    pub async fn restart_server(&mut self) -> Result<(), Failure> {
        self.spawn_server()?;
        self.wait_healthy("the server comes back after it was killed").await
    }

    async fn create_admin(&mut self) -> Result<(), Failure> {
        self.checks.section("Auth");
        let anonymous = self.anonymous()?;
        let response =
            anonymous.admin_setup(&self.admin_email, &self.admin_password, "admin").await?;
        let code = response.code();
        self.checks.eq("admin setup", code, 200);

        let admin = self
            .checks
            .need("login cookie", self.login(&self.admin_email, &self.admin_password).await)?;
        self.checks.pass("login sets a session cookie");
        self.admin = Some(admin);

        let code = anonymous.get("projects").await?.code();
        self.checks.eq("anonymous request is rejected", code, 401);
        let code = anonymous.get("does-not-exist").await?.code();
        self.checks.eq("unknown API route is a 404", code, 404);
        Ok(())
    }

    // ---- tear down ----

    /// Show why a scenario failed: the server log, then `docker service ps`
    /// for every service on the throwaway Docker host.
    pub async fn diagnostics(&mut self) {
        let log = self.work_dir.join("server.log");
        let tail = tail(&log, LOG_LINES);
        self.out.line(format!(
            "---- server log: the last {} of {} lines of {} ----",
            tail.len(),
            std::fs::read_to_string(&log).map_or(0, |text| text.lines().count()),
            log.display()
        ));
        for line in tail {
            self.out.line(line);
        }
        self.out.line("---- docker service ps ----");
        match &self.inner {
            None => self.out.line("(the throwaway Docker daemon never answered)"),
            Some(docker) => match crate::docker::service_ps(docker).await {
                Ok(lines) if lines.is_empty() => self.out.line("(no services)"),
                Ok(lines) => self.lines(&lines),
                Err(error) => self.out.line(format!("(docker service ps failed: {error})")),
            },
        }
    }

    fn lines(&self, lines: &[String]) {
        for line in lines {
            self.out.line(line);
        }
    }

    /// Remove everything the environment created: the server process, the
    /// local servers, the containers and the work directory. Returns what
    /// could not be removed; an empty list means nothing is left behind.
    pub async fn teardown(&mut self) -> Vec<String> {
        let mut problems = Vec::new();
        if let Some(mut server) = self.server.take() {
            // SIGTERM lets the server shut down gracefully; after that it is killed.
            let _ = server.start_kill();
            if timeout(SHUTDOWN, server.wait()).await.is_err() {
                let _ = server.kill().await;
            }
        }
        if let Some(git) = self.git.take() {
            git.stop().await;
        }
        if let Some(sink) = self.sink.take() {
            sink.stop().await;
        }
        match &self.host {
            None => self.out.line("== Teardown removed 0 container(s): no daemon was ever reached"),
            Some(docker) => {
                let (removed, failures) = crate::docker::remove_run(docker, &self.run_id).await;
                let names = removed.join(", ");
                let list = if names.is_empty() { String::new() } else { format!(": {names}") };
                self.out.line(format!(
                    "== Teardown removed {} container(s){}",
                    removed.len(),
                    list
                ));
                problems.extend(failures);
                match crate::docker::leftovers(docker, &self.run_id).await {
                    Ok(leftover) if leftover.is_empty() => {}
                    Ok(leftover) => {
                        problems.push(format!("still on the daemon: {}", leftover.join(", ")));
                    }
                    Err(error) => {
                        problems.push(format!("could not look for leftover containers: {error}"));
                    }
                }
            }
        }
        if !self.options.keep_work_dir {
            // An empty work root is left behind on purpose: it is where the next run goes.
            if let Err(error) = std::fs::remove_dir_all(&self.work_dir)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                self.out.line(format!(
                    "== Could not remove the work directory {}: {error}",
                    self.work_dir.display()
                ));
            }
        }
        problems
    }
}

/// What one request through the proxy got back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answer {
    /// The status, or 0 when nothing answered in time.
    pub status: u16,
    /// The body, empty when nothing answered in time.
    pub body: String,
}

/// `GET http://<proxy>/` with `Host: host`: the status and the body.
pub async fn fetch_once(http: &Client, proxy: SocketAddr, host: &str) -> Answer {
    let answer = async {
        let response = http
            .get(format!("http://{proxy}/"))
            .header(reqwest::header::HOST, host)
            .timeout(Duration::from_secs(8))
            .send()
            .await?;
        let status = response.status().as_u16();
        Ok::<_, reqwest::Error>(Answer { status, body: response.text().await? })
    }
    .await;
    answer.unwrap_or_default()
}

/// `GET http://<proxy>/` with `Host: host`: the status, or 0 when nothing answered in time.
pub async fn route_once(http: &Client, proxy: SocketAddr, host: &str) -> u16 {
    fetch_once(http, proxy, host).await.status
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A stand-in for the proxy on a loopback port. It answers each request
    /// with the next response, or the last one again, and keeps what it was
    /// asked.
    async fn fake_proxy(
        responses: Vec<(u16, &'static str)>,
    ) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let asked: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let kept = asked.clone();
        tokio::spawn(async move {
            let mut n = 0_usize;
            loop {
                n += 1;
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut head = Vec::new();
                let mut byte = [0_u8; 1];
                while !head.ends_with(b"\r\n\r\n")
                    && stream.read(&mut byte).await.is_ok_and(|read| read == 1)
                {
                    head.push(byte[0]);
                }
                kept.lock().unwrap().push(String::from_utf8_lossy(&head).to_string());
                let (status, body) = responses[(n - 1).min(responses.len() - 1)];
                let answer = format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
            }
        });
        (addr, asked)
    }

    #[tokio::test]
    async fn a_request_through_the_proxy_comes_back_with_its_status_and_body() {
        let (proxy, asked) =
            fake_proxy(vec![(404, "404 page not found"), (200, "<h1>oxploy-e2e</h1>")]).await;
        let http = Client::new();
        let missed = fetch_once(&http, proxy, "app.e2e.test").await;
        let served = fetch_once(&http, proxy, "app.e2e.test").await;
        assert_eq!((missed.status, missed.body.as_str()), (404, "404 page not found"));
        assert_eq!(served, Answer { status: 200, body: "<h1>oxploy-e2e</h1>".to_owned() });
        assert_eq!(route_once(&http, proxy, "app.e2e.test").await, 200);

        // Nothing answers on port 9: that is a 0, not a panic.
        let dead = "127.0.0.1:9".parse::<SocketAddr>().unwrap();
        assert_eq!(fetch_once(&http, dead, "app.e2e.test").await, Answer::default());

        // Every request carried the host the route is chosen by.
        let asked = asked.lock().unwrap().clone();
        assert_eq!(asked.len(), 3, "{asked:?}");
        for request in &asked {
            assert!(request.starts_with("GET / HTTP/1.1\r\n"), "{request}");
            assert!(request.to_lowercase().contains("host: app.e2e.test\r\n"), "{request}");
        }
    }

    #[tokio::test]
    async fn a_route_is_waited_for_until_it_answers_what_was_expected() {
        let (out, _) = Out::buffer();
        let options = Options::stand_in();
        let mut env = Env::new(&options, out).unwrap();
        // No proxy port: nothing can answer.
        assert_eq!(env.route("app.e2e.test").await, 0);
        assert_eq!(env.fetch("app.e2e.test").await, Answer::default());

        let (proxy, _) = fake_proxy(vec![(503, ""), (200, "up")]).await;
        env.traefik = Some(proxy);
        assert_eq!(env.wait_route_every("app.e2e.test", 200, 5, Duration::ZERO).await, 200);
        // The stand-in keeps answering 200, so a 404 never comes: the last answer is returned.
        assert_eq!(env.wait_route_every("app.e2e.test", 404, 3, Duration::ZERO).await, 200);
    }

    #[tokio::test]
    async fn there_is_no_server_to_kill_before_one_was_started() {
        let (out, _) = Out::buffer();
        let options = Options::stand_in();
        let mut env = Env::new(&options, out).unwrap();
        assert!(!env.kill_server().await, "nothing was started, so nothing was killed");
    }

    #[test]
    fn the_deployment_log_is_the_file_the_server_writes_for_an_application() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options { work_root: dir.path().join("runs"), ..Options::stand_in() };
        let (out, _) = Out::buffer();
        let env = Env::new(&options, out).unwrap();
        assert_eq!(env.deployment_log("a1"), "", "no application deployed, no log");

        let log = env.data_dir.join("deployments").join("a1").join("log");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::write(&log, "--- Deployment started for app ---\nCloned repository to /tmp/x\n")
            .unwrap();
        assert!(env.deployment_log("a1").starts_with("--- Deployment started for app ---"));
    }

    #[test]
    fn the_work_root_stays_outside_tmp() {
        let home = Path::new("/home/axent");
        // The dind image mounts its own empty /tmp over the work directory, which hides the proxy's config files.
        assert_eq!(
            work_root(Some(Path::new("/tmp/e2e")), home),
            home.join(".cache").join("oxploy-e2e")
        );
        assert_eq!(
            work_root(Some(Path::new("/tmp")), home),
            home.join(".cache").join("oxploy-e2e")
        );
        // Anywhere else is used as given.
        assert_eq!(work_root(Some(Path::new("/var/tmp/e2e")), home), PathBuf::from("/var/tmp/e2e"));
        assert_eq!(work_root(None, home), home.join(".cache").join("oxploy-e2e"));
    }

    #[test]
    fn a_missing_prerequisite_says_why_it_is_missing() {
        let (out, written) = Out::buffer();
        let options = Options::stand_in();
        let env = Env::new(&options, out).unwrap();
        let text = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert!(text.is_empty(), "nothing is printed before something is missing: {text}");

        let id = env.need_id("postgres id", Ok("pg1".to_owned())).unwrap();
        assert_eq!(id, "pg1");

        let empty = env.need_id("postgres id", Ok(String::new())).unwrap_err();
        assert_eq!(empty.message, "postgres id is empty");
        let refused = env.need_id(
            "destination id",
            Err(E2eError::Json(serde_json::from_str::<u8>("x").unwrap_err())),
        );
        let refused = refused.unwrap_err();
        assert!(refused.message.starts_with("destination id: json: "), "{}", refused.message);
        let text = String::from_utf8(written.lock().unwrap().clone()).unwrap();
        assert_eq!(
            text,
            "ABORT  postgres id is empty.\nABORT  destination id: json: expected value at line 1 column 1.\n"
        );
    }

    #[test]
    fn the_log_tail_has_no_terminal_colour_codes() {
        // The server writes them. A dump must read the same in a CI log or a file as on a terminal.
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("server.log");
        std::fs::write(
            &log,
            "\u{1b}[2m2026-11-23T14:25:21Z\u{1b}[0m \u{1b}[31mERROR\u{1b}[0m response failed\nplain\n",
        )
        .unwrap();
        assert_eq!(tail(&log, 80), ["2026-11-23T14:25:21Z ERROR response failed", "plain"]);
    }

    #[test]
    fn a_failed_command_says_what_it_said_in_its_last_lines() {
        let stderr = b"\x1b[2m2026-11-23T21:00:00Z\x1b[0m \x1b[31mERROR\x1b[0m connecting\nerror: failed to connect\ncaused by: connection refused (os error 111)\n";
        assert_eq!(
            stderr_tail(stderr),
            "2026-11-23T21:00:00Z ERROR connecting | error: failed to connect | caused by: connection refused (os error 111)"
        );
        assert_eq!(stderr_tail(b"one\ntwo\nthree\nfour\n"), "two | three | four");
        assert_eq!(stderr_tail(b""), "");
        assert_eq!(stderr_tail(&[b'x'; 200]), "x".repeat(STDERR_LINE_CHARS));
    }

    #[test]
    fn a_redacted_error_no_longer_carries_the_database_password() {
        let dir = tempfile::tempdir().unwrap();
        let options = Options { work_root: dir.path().join("runs"), ..Options::stand_in() };
        let (out, _) = Out::buffer();
        let mut env = Env::new(&options, out).unwrap();
        env.postgres_port = Some(55432);
        let said = format!("could not connect to {}", env.postgres_url());
        assert_eq!(
            env.redacted(&said),
            "could not connect to postgres://oxploy:****@127.0.0.1:55432/oxploy"
        );
        assert_eq!(env.redacted("no url here"), "no url here");
    }

    #[test]
    fn the_log_tail_keeps_the_last_lines() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("server.log");
        assert!(tail(&log, 3).is_empty(), "no file, no lines");
        let text = (1..=10).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n") + "\n";
        std::fs::write(&log, text).unwrap();
        assert_eq!(tail(&log, 3), ["line 8", "line 9", "line 10"]);
        assert_eq!(tail(&log, 50).len(), 10);
    }
}
