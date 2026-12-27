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
use crate::api::{
    CreateOrganization, CreateServer, GenerateSshKey, Organization, Prerequisites, Response, SshKey,
};
use crate::checks::{Bug, Checks};
use crate::cloudflare::Cloudflare;
use crate::docker::{ContainerExit, ExecResult, ServiceDetails, Throwaway};
use crate::fake_github::FakeGitHub;
use crate::fake_hetzner::FakeHetzner;
use crate::fake_ngrok::FakeNgrok;
use crate::fake_ses::FakeSes;
use crate::git::{GitRepo, GitServer};
use crate::nodes::{Node, Placement, RemoteNode, RemoteServer, Topology};
use crate::nodes::{REMOTE_ROLE, SSH_PORT, SSH_USER, SSHD_LOG};
use crate::oidc::Oidc;
use crate::releases::Releases;
use crate::report::Out;
use crate::sink::Sink;
use crate::telegram::Telegram;
use crate::{E2eError, Failure};

/// Test override: when true, start the server with sandboxes enabled.
pub static SANDBOXES_ENABLED_OVERRIDE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// The port the daemon inside `docker:dind` listens on, without TLS.
const DIND_PORT: u16 = 2375;

/// The port the proxy answers on inside the throwaway Docker host.
const WEB_PORT: u16 = 80;

/// The port the proxy answers TLS on inside the throwaway Docker host.
const WEBSECURE_PORT: u16 = 443;

/// The alternate host ports a proxy may be rebound onto inside the
/// throwaway host (P09.S17: the saved Traefik ports pair).
const ALT_WEB_PORT: u16 = 18080;
const ALT_WEBSECURE_PORT: u16 = 18443;

/// The throwaway-host port the fake OIDC provider publishes on (P09.S04).
const OIDC_PORT: u16 = 18081;

/// The port Postgres listens on.
const POSTGRES_PORT: u16 = 5432;

/// The port the S3 server listens on.
const S3_PORT: u16 = 8333;

/// How many tries the throwaway containers get to answer, two seconds apart.
const STARTUP_TRIES: usize = 90;

/// How long the server gets to leave before it is killed. A server asked to
/// stop while a job runs lets that job go only when its grace period (30 s)
/// ends, and the pool then gets ten seconds more (P02.S06), so the wait must
/// cover both.
const SHUTDOWN: Duration = Duration::from_secs(60);

/// How many lines of the server log a failed run prints.
const LOG_LINES: usize = 80;

/// How many lines of a failed command's error a check line repeats.
const STDERR_LINES: usize = 3;

/// How many characters of each of those lines.
const STDERR_LINE_CHARS: usize = 160;

/// How long one attempt to reach a daemon or a port of node B may take. It
/// is reached on a bridge network, where an unreachable address is not
/// refused but simply never answers.
const PROBE: Duration = Duration::from_secs(3);

/// Why a node cannot be asked for: the scenario did not ask for it.
const NOT_TWO_NODES: &str =
    "node B was not started; register the scenario with Scenario::two_nodes";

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
    /// The built admin SPA, which the server under test serves when this is
    /// set. Unset, the product looks for it where it does for anyone.
    pub admin_dir: Option<PathBuf>,
    /// Where the server under test listens, when that must not be a free
    /// loopback port: one a browser on another machine can reach. The runner
    /// itself reaches the server on loopback all the same. On an address
    /// other machines can reach, the admin console is open to them, in front
    /// of a privileged Docker host: the README says what that asks of the
    /// network it is on.
    pub bind: Option<SocketAddr>,
    /// The proxy `oxploy setup` installs: `traefik` (the default), `caddy`
    /// or `none`, from `OXPLOY_E2E_PROXY`.
    pub proxy: String,
    /// Whether the product under test deploys to the standalone Docker
    /// runtime instead of Swarm (OXPLOY_E2E_RUNTIME=standalone, P04.S04).
    pub standalone: bool,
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
            admin_dir: std::env::var_os("OXPLOY_E2E_ADMIN_DIR").map(PathBuf::from),
            bind: bind(std::env::var("OXPLOY_E2E_BIND").ok().as_deref())?,
            proxy: proxy_from_env()?,
            standalone: standalone_runtime(std::env::var("OXPLOY_E2E_RUNTIME").ok().as_deref())?,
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
            admin_dir: None,
            bind: None,
            proxy: "traefik".to_owned(),
            standalone: false,
        }
    }
}

/// `OXPLOY_E2E_PROXY`: the proxy the environment is set up with.
fn proxy_from_env() -> Result<String, E2eError> {
    let proxy = env_or("OXPLOY_E2E_PROXY", "traefik");
    if ["traefik", "caddy", "none"].contains(&proxy.as_str()) {
        Ok(proxy)
    } else {
        Err(E2eError::Other(format!("OXPLOY_E2E_PROXY '{proxy}' is not traefik, caddy or none")))
    }
}

/// OXPLOY_E2E_RUNTIME: nothing or swarm is the default Swarm runtime,
/// standalone selects the plain Docker runtime (P04.S04). Anything else
/// is an error rather than a silent default.
pub(crate) fn standalone_runtime(value: Option<&str>) -> Result<bool, E2eError> {
    match value.map(str::trim) {
        None | Some("" | "swarm") => Ok(false),
        Some("standalone") => Ok(true),
        Some(other) => Err(E2eError::Other(format!(
            "OXPLOY_E2E_RUNTIME '{other}' is not a runtime (expected 'swarm' or 'standalone')"
        ))),
    }
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

/// `OXPLOY_E2E_BIND`: nothing when it is unset, and an address with a port
/// when it is one.
pub(crate) fn bind(value: Option<&str>) -> Result<Option<SocketAddr>, E2eError> {
    // A blank value (an empty dispatch input passed through) is no bind.
    let value = value.filter(|value| !value.trim().is_empty());
    value.map_or(Ok(None), |value| {
        value.parse::<SocketAddr>().ok().filter(|addr| addr.port() != 0).map(Some).ok_or_else(
            || {
                E2eError::Other(format!(
                    "OXPLOY_E2E_BIND '{value}' is not an address with a port, such as 0.0.0.0:3000"
                ))
            },
        )
    })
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
    // Docker gives unpublished container ports from the kernel's ephemeral
    // range (32768-60999 on Linux). A port picked there and released before
    // the panel binds it can be handed to a dind port mapping in between, so
    // panel ports come from below that range and are checked one by one.
    for port in 23_000..=32_000u16 {
        if let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", port)) {
            let chosen = listener.local_addr()?.port();
            drop(listener);
            return Ok(chosen);
        }
    }
    Err(E2eError::Other("no free loopback port between 23000 and 32000".to_owned()))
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

/// Whether `attempt` succeeded within [`PROBE`]; one still waiting then did
/// not.
async fn answers<T, E: std::fmt::Debug>(attempt: impl Future<Output = Result<T, E>>) -> bool {
    timeout(PROBE, attempt).await.is_ok_and(|result| result.is_ok())
}

/// A request the next steps need answered. Whether the server did answer is
/// a check, and its line says what it answered when it did not.
async fn asked(
    checks: &mut Checks,
    what: &str,
    request: impl Future<Output = Result<Response, E2eError>>,
) -> Result<Response, Failure> {
    let answer = match request.await {
        Ok(answer) => answer,
        Err(error) => {
            checks.fail(what, format!("{error}"));
            return Err(Failure::new(format!("{what}: {error}")));
        }
    };
    let accepted = (200..300).contains(&answer.code());
    checks.is(what, accepted, || answer.problem());
    if accepted { Ok(answer) } else { Err(Failure::new(format!("{what}: {}", answer.problem()))) }
}

/// Node B once it is up.
#[derive(Debug, Clone)]
struct Remote {
    /// How to reach it.
    node: RemoteNode,
    /// Its own daemon, asked directly.
    docker: Docker,
    /// Its id at the API, once it is registered as a remote server.
    server_id: Option<String>,
}

/// A second Oxploy panel started beside the environment's own panel, with
/// its own database, port and data directory (P21.S03).
#[derive(Debug, Clone)]
pub struct SecondPanel {
    /// Its base URL, as this host reaches it.
    pub url: String,
    /// Its API root, with a trailing slash.
    pub api_base: String,
    /// The database it uses in the run's Postgres container.
    pub database: String,
    /// Its server log.
    pub log: PathBuf,
    /// A client signed in as its administrator.
    pub api: ApiClient,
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
    /// The network of the run, the test network, when there is a node B.
    network: Option<String>,
    remote: Option<Remote>,
    /// Node C, when the scenario asked for three nodes (P03.S07).
    remote_c: Option<Remote>,
    /// The host daemon's bridge gateway: the address containers inside
    /// the throwaway host reach a process listening on this host at
    /// (the registry gateway pattern, for the edge hook's address).
    host_gateway: Option<String>,
    traefik: Option<SocketAddr>,
    traefik_secure: Option<SocketAddr>,
    traefik_alt: Option<SocketAddr>,
    traefik_alt_secure: Option<SocketAddr>,
    oidc_port: Option<SocketAddr>,
    s3: Option<SocketAddr>,
    api_port: u16,
    postgres_port: Option<u16>,
    sink: Option<Sink>,
    git: Option<GitServer>,
    releases: Option<Releases>,

    github_fake: Option<FakeGitHub>,

    telegram: Option<Telegram>,
    /// The Cloudflare API stand-in the panel's DNS providers and tunnels are
    /// pointed at (`OXPLOY_DNS_API_BASE`).
    cloudflare: Option<Cloudflare>,
    /// Fake AWS SES v2 endpoint (`OXPLOY_SES_API_BASE`).
    ses_fake: Option<FakeSes>,
    /// The Hetzner API stand-in the cloud provider form and provision job
    /// are pointed at (`OXPLOY_HETZNER_API_BASE`).
    hetzner: Option<FakeHetzner>,
    /// The ngrok local agent API stand-in the delivery check probes.
    ngrok: Option<FakeNgrok>,
    /// The OpenID Connect stand-in an SSO provider names as its issuer.
    oidc_fake: Option<Oidc>,
    /// The issuer URL the auth service inside the throwaway host reaches the
    /// OpenID Connect stand-in at, through the bridge network's gateway.
    oidc_issuer: Option<String>,
    repos: HashMap<String, Arc<GitRepo>>,
    server: Option<Child>,
    /// The second panel, when [`Env::start_second_panel`] started one.
    second_panel: Option<SecondPanel>,
    /// The second panel's process, killed at teardown.
    second_panel_child: Option<Child>,
    admin: Option<ApiClient>,
    /// The admin's user id, which an organization names as its owner.
    admin_id: Option<String>,
    admin_email: String,
    /// Made up for each run. The server under test can be told to listen
    /// where other machines reach it ([`Options::bind`]), and whoever logs in
    /// as the admin deploys on the throwaway Docker host, which is
    /// privileged: so the password is in no file. It is written in one place,
    /// the stack's ready line, for the browser suite to read.
    admin_password: String,
    data_key: String,
    secret: String,
}

/// Where a run's throwaway registry is reached from, per side.
#[derive(Debug, Clone)]
pub struct RegistryRef {
    /// `127.0.0.1:{port}` for a process on this host.
    pub loopback: String,
    /// `{bridge gateway}:{port}` for the daemon in DinD.
    pub gateway: String,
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
            network: None,
            remote: None,
            remote_c: None,
            host_gateway: None,
            traefik: None,
            traefik_secure: None,
            traefik_alt: None,
            traefik_alt_secure: None,
            oidc_port: None,
            s3: None,
            // The port is the bind's when there is one: the server cannot be reached at another.
            api_port: options.bind.map_or_else(free_port, |addr| Ok(addr.port()))?,
            postgres_port: None,
            sink: None,
            git: None,
            releases: None,

            github_fake: None,
            telegram: None,
            cloudflare: None,
            ses_fake: None,
            hetzner: None,
            ngrok: None,
            oidc_fake: None,
            oidc_issuer: None,
            repos: HashMap::new(),
            server: None,
            second_panel: None,
            second_panel_child: None,
            admin: None,
            admin_id: None,
            admin_email: "admin@example.com".to_owned(),
            admin_password: random_hex(32),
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

    /// Where the server under test keeps its files: the proxy's config,
    /// certificates and logs live under it.
    #[must_use]
    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// The proxy this environment was set up with.
    #[must_use]
    pub fn proxy(&self) -> &str {
        &self.options.proxy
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

    /// The daemon of `node`, to ask it directly and not take the product's
    /// word for what is there: node A's is the daemon the product under test
    /// uses, node B's the one the product reaches over SSH.
    ///
    /// # Errors
    ///
    /// When the node is not up: node A before the environment is, node B
    /// when the scenario did not ask for it with
    /// [`Scenario::two_nodes`](crate::runner::Scenario::two_nodes).
    pub fn node(&self, node: Node) -> Result<&Docker, Failure> {
        match node {
            Node::A => self.dd(),
            Node::B => self
                .remote
                .as_ref()
                .map(|remote| &remote.docker)
                .ok_or_else(|| Failure::new(NOT_TWO_NODES)),
            Node::C => self.remote_c.as_ref().map(|remote| &remote.docker).ok_or_else(|| {
                Failure::new(
                    "node C was not started; register the scenario with Scenario::three_nodes",
                )
            }),
        }
    }

    /// Node B as the API knows it: its id is what a resource's `server_id`
    /// names. `None` when the environment has one node.
    #[must_use]
    pub fn remote_server(&self) -> Option<RemoteServer> {
        let remote = self.remote.as_ref()?;
        Some(RemoteServer { id: remote.server_id.clone()?, address: remote.node.address })
    }

    /// What each node's Docker holds whose name contains `needle`, asked from
    /// each node's own daemon: where something landed.
    ///
    /// # Errors
    ///
    /// When there is no node B, or a daemon cannot be asked.
    pub async fn where_is(&self, needle: &str) -> Result<Placement, Failure> {
        // Node B first: when it is missing, that is what the scenario needs to hear.
        let b = crate::docker::inventory(self.node(Node::B)?).await?;
        let a = crate::docker::inventory(self.node(Node::A)?).await?;
        Ok(Placement::new(a.named(needle), b.named(needle)))
    }

    /// Record whether `needle` exists on `node` and not on the other one,
    /// each node asked directly. The line of a failure says what each node
    /// holds. Returns whether it does.
    ///
    /// # Errors
    ///
    /// When there is no node B, or a daemon cannot be asked.
    pub async fn assert_only_on(&mut self, needle: &str, node: Node) -> Result<bool, Failure> {
        let placed = self.where_is(needle).await?;
        let held = placed.only_on(needle, node);
        let label =
            format!("{needle} exists on {} and not on {}", node.name(), node.other().name());
        self.is(&label, held.is_ok(), || placed.describe());
        Ok(held.is_ok())
    }

    // ---- checks ----

    /// Print a section heading.
    pub fn section(&mut self, title: &str) {
        self.checks.section(title);
    }

    /// Record `actual == expected` as a pass, anything else as a failure.
    pub fn eq<T: PartialEq + std::fmt::Display + ?Sized>(
        &mut self,
        label: &str,
        actual: &T,
        expected: &T,
    ) {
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

    /// A product bug that another plan step fixes. It is never a failure
    /// while the check saw whether it is there; one that could not judge
    /// is, and its line says why ([`Bug`]).
    pub fn known_bug(
        &mut self,
        bug: impl FnOnce() -> String,
        step: &'static str,
        seen: Bug,
        fixed_name: &str,
    ) {
        self.checks.known_bug(bug, step, seen, fixed_name);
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

    /// Whether the server under test listens where other machines reach
    /// it (`OXPLOY_E2E_BIND`): a container in a DinD node can then be
    /// given the host's gateway address as the panel's address.
    #[must_use]
    pub fn panel_externally_bound(&self) -> bool {
        self.options.bind.is_some()
    }

    /// Where a browser on this machine reaches the server under test: its
    /// SPA and its API, whatever address it was told to listen on.
    #[must_use]
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.api_port)
    }

    /// The root of the API, with a trailing slash.
    #[must_use]
    pub fn api_base(&self) -> String {
        format!("{}/api/v1/", self.url())
    }

    /// The releases URL the panel is given: the stand-in's, or the fork's
    /// own releases before the stand-in has started.
    #[must_use]
    pub fn releases_url(&self) -> String {
        self.releases.as_ref().map_or_else(
            || "https://api.github.com/repos/hmziqagent/oxploy/releases".to_owned(),
            Releases::url,
        )
    }

    /// The Telegram Bot API base the panel is given: the stand-in's, or the
    /// real API before the stand-in has started.
    #[must_use]
    pub fn telegram_url(&self) -> String {
        self.telegram.as_ref().map_or_else(|| "https://api.telegram.org".to_owned(), Telegram::url)
    }

    /// The Telegram stand-in, where the stack publishes it for a spec.
    #[must_use]
    pub fn telegram_stand_in_url(&self) -> Option<String> {
        self.telegram.as_ref().map(|stand_in| stand_in.url())
    }

    /// The Cloudflare API stand-in, where the stack points the panel at.
    #[must_use]
    pub fn cloudflare_url(&self) -> String {
        self.cloudflare
            .as_ref()
            .map_or_else(|| "https://api.cloudflare.com".to_owned(), Cloudflare::url)
    }

    /// The fake SES endpoint URL, if started.
    #[must_use]
    pub fn ses_url(&self) -> String {
        self.ses_fake.as_ref().map_or_else(|| "http://127.0.0.1:9".to_owned(), FakeSes::url)
    }

    /// The fake ngrok local agent API base URL.
    #[must_use]
    pub fn ngrok_url(&self) -> String {
        self.ngrok.as_ref().map_or_else(|| "http://127.0.0.1:4040".to_owned(), FakeNgrok::url)
    }

    /// Whether the fake ngrok agent reports a running tunnel.
    pub fn set_ngrok_active(&self, active: bool) {
        if let Some(ngrok) = &self.ngrok {
            ngrok.set_active(active);
        }
    }

    fn pg_tools_dir(&self) -> PathBuf {
        self.work_dir.join("pg-tools")
    }

    fn write_pg_tools(&self) -> Result<(), Failure> {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = self.pg_tools_dir();
        std::fs::create_dir_all(&dir)?;
        for tool in ["pg_dump", "pg_restore"] {
            let path = dir.join(tool);
            std::fs::write(
                &path,
                format!(
                    "#!/bin/sh\nexec docker -H '{}' exec -i -e PGPASSWORD oxploy-e2e-{}-postgres \
                     {tool} -h 127.0.0.1 -U \"$PGUSER\" \"$@\"\n",
                    self.options.docker_host, self.run_id
                ),
            )?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    }

    /// The fake Tailscale CLI the panel's delivery check runs.
    #[must_use]
    pub fn tailscale_fake_path(&self) -> PathBuf {
        self.work_dir.join("fake-bin").join("tailscale")
    }

    /// Where the cloud provider forms and the provision job reach the
    /// Hetzner stand-in.
    #[must_use]
    pub fn hetzner_url(&self) -> String {
        self.hetzner
            .as_ref()
            .map_or_else(|| "https://api.hetzner.cloud/v1".to_owned(), FakeHetzner::url)
    }

    /// The Cloudflare API stand-in, where the stack publishes it for a spec.
    #[must_use]
    pub fn cloudflare_stand_in_url(&self) -> Option<String> {
        self.cloudflare.as_ref().map(Cloudflare::url)
    }

    /// The issuer an SSO provider names so the auth service inside the
    /// throwaway host reaches the OpenID Connect stand-in. `None` where the
    /// bridge network named no gateway.
    #[must_use]
    pub fn oidc_issuer(&self) -> Option<String> {
        self.oidc_issuer.clone()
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

    /// Start a throwaway registry on the host daemon and say where it is
    /// reached from: `loopback` by a process on this host (the server under
    /// test, for digest reads), `gateway` by the daemon in DinD (for pushes
    /// and pulls, which the daemon does itself).
    pub async fn start_registry_gateway(&self) -> Result<RegistryRef, Failure> {
        let (port, gateway_ip) = crate::docker::start_registry(self.host()?, &self.run_id)
            .await
            .map_err(Failure::from)?;
        Ok(RegistryRef {
            loopback: format!("127.0.0.1:{port}"),
            gateway: format!("{gateway_ip}:{port}"),
        })
    }

    /// Where the server under test clones the repository `name` from.
    #[must_use]
    /// The fake GitHub of this run, when it started.
    pub fn fake_github(&self) -> Option<&FakeGitHub> {
        self.github_fake.as_ref()
    }

    /// Where an App account names the fake GitHub as its API.
    #[must_use]
    pub fn fake_github_url(&self) -> String {
        self.github_fake.as_ref().map_or_else(String::new, FakeGitHub::url)
    }

    /// Where the server under test clones the repository `name` from.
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

    /// The proxy's TLS address: send a request here with SNI/Host `host`.
    #[must_use]
    pub fn traefik_secure(&self) -> Option<SocketAddr> {
        self.traefik_secure
    }

    /// The proxy's alternate HTTP address (host port 8080 inside the
    /// throwaway host), when a saved ports pair rebinds it there.
    #[must_use]
    pub fn traefik_alt(&self) -> Option<SocketAddr> {
        self.traefik_alt
    }

    /// Where the runner reaches a container that published the OIDC
    /// port inside the throwaway host on that same number.
    #[must_use]
    pub fn oidc_port(&self) -> Option<SocketAddr> {
        self.oidc_port
    }

    /// The S3 stand-in's address, where a destination under test points.
    #[must_use]
    pub fn s3(&self) -> Option<SocketAddr> {
        self.s3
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

    /// The email that admin logs in with.
    #[must_use]
    pub fn admin_email(&self) -> &str {
        &self.admin_email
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

    /// The second panel, when [`Env::start_second_panel`] started one.
    #[must_use]
    pub fn second_panel(&self) -> Option<&SecondPanel> {
        self.second_panel.as_ref()
    }

    /// Start a second Oxploy panel process beside the environment's own:
    /// its own database (`oxploy_b`) in the run's Postgres, its own data
    /// directory, port and admin session. The two panels share the
    /// environment's Docker daemon and stand-ins, and the same panel secret,
    /// which is what lets a promotion bundle signed by one verify on the
    /// other.
    ///
    /// # Errors
    ///
    /// When the database cannot be made, the first admin cannot be created,
    /// the panel does not become healthy, or login fails.
    pub async fn start_second_panel(&mut self) -> Result<SecondPanel, Failure> {
        if let Some(panel) = &self.second_panel {
            return Ok(panel.clone());
        }
        let database = "oxploy_b".to_owned();
        let created = self.panel_sql("postgres", "CREATE DATABASE oxploy_b OWNER oxploy").await;
        let created_ok = created.as_ref().is_ok_and(ExecResult::succeeded);
        let created_detail = match &created {
            Err(error) => format!("psql could not be run: {error}"),
            Ok(result) => format!("psql answered: {}", result.output().trim_end()),
        };
        self.checks.is(
            "the second panel's database is created in the run's Postgres",
            created_ok,
            || created_detail,
        );
        if !created_ok {
            return Err(Failure::new("the second panel's database could not be created"));
        }
        let port = free_port()?;
        let url = format!("http://127.0.0.1:{port}");
        let api_base = format!("{url}/api/v1/");
        let database_url = format!(
            "postgres://oxploy:oxploy@127.0.0.1:{}/{database}",
            self.postgres_port.unwrap_or(0)
        );
        let setup = self
            .product_output(
                &[
                    "setup-admin",
                    "--email",
                    self.admin_email.as_str(),
                    "--password",
                    self.admin_password.as_str(),
                    "--database-url",
                    database_url.as_str(),
                ],
                &[("DATABASE_URL", database_url.as_str())],
            )
            .await;
        let setup_ok = setup.as_ref().is_ok_and(|output| output.status.success());
        let setup_detail = match &setup {
            Err(error) => error.to_string(),
            Ok(output) => format!(
                "exit code {:?}: {}",
                output.status.code(),
                self.redacted(&stderr_tail(&output.stderr))
            ),
        };
        self.checks.is("the second panel's first administrator is made", setup_ok, || setup_detail);
        if !setup_ok {
            return Err(Failure::new("the second panel's first administrator could not be made"));
        }
        let panel_dir = self.work_dir.join("panel-b-data");
        std::fs::create_dir_all(&panel_dir)?;
        let log = self.work_dir.join("panel-b.log");
        let out = std::fs::OpenOptions::new().create(true).append(true).open(&log)?;
        let err = out.try_clone()?;
        let listen = format!("127.0.0.1:{port}");
        let admin_url = format!("http://localhost:{port}");
        let data = panel_dir.display().to_string();
        let base_env = self.product_env();
        let child = Command::new(&self.options.oxploy_bin)
            .arg("serve")
            .arg("--bind")
            .arg(&listen)
            .arg("--database-url")
            .arg(&database_url)
            .arg("--data-dir")
            .arg(&data)
            .arg("--admin-url")
            .arg(&admin_url)
            .arg("--no-setup")
            .envs(base_env)
            .env("DATABASE_URL", &database_url)
            .env("OXPLOY_DATA_DIR", &data)
            .env("OXPLOY_API_URL", &url)
            .env("RUST_LOG", "warn")
            .current_dir(&self.work_dir)
            .stdout(Stdio::from(out))
            .stderr(Stdio::from(err))
            .kill_on_drop(true)
            .spawn()?;
        self.second_panel_child = Some(child);
        let anonymous = ApiClient::anonymous(&api_base)?;
        let mut healthy = false;
        for _ in 0..30 {
            if let Ok(answer) = anonymous.health().await
                && answer.status == "ok"
            {
                healthy = true;
                break;
            }
            sleep(Duration::from_secs(1)).await;
        }
        let healthy_detail = format!("no healthy answer at {url}; see {}", log.display());
        self.checks.is("the second panel boots and reports healthy", healthy, || healthy_detail);
        if !healthy {
            return Err(Failure::new(format!("the second panel never reported healthy at {url}")));
        }
        let api = ApiClient::login(&api_base, &self.admin_email, &self.admin_password)
            .await
            .map_err(|error| Failure::new(format!("login to the second panel failed: {error}")))?;
        self.checks.pass("login to the second panel sets a session cookie");
        let panel = SecondPanel { url, api_base, database, log, api };
        self.second_panel = Some(panel.clone());
        Ok(panel)
    }

    /// Run one SQL statement in a database of the run's Postgres container:
    /// `oxploy` for this environment's panel, or `postgres` to create another.
    ///
    /// # Errors
    ///
    /// When the container cannot be reached or the command cannot be run.
    pub async fn panel_sql(&self, database: &str, sql: &str) -> Result<ExecResult, Failure> {
        let host = self.host()?;
        let container = format!("oxploy-e2e-{}-postgres", self.run_id);
        Ok(crate::docker::exec(
            host,
            &container,
            &["PGPASSWORD=oxploy".to_owned()],
            &["psql", "-h", "127.0.0.1", "-U", "oxploy", "-d", database, "-Atc", sql],
        )
        .await?)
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

    /// The names of every named volume on the host.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn volume_names(&self) -> Result<Vec<String>, Failure> {
        Ok(crate::docker::inventory(self.dd()?).await?.volumes)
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

    /// What became of the containers whose name contains `name`: running, stopped (with the exit
    /// code and the last line written), or none.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn container_exit(&self, name: &str) -> Result<ContainerExit, Failure> {
        Ok(crate::docker::container_exit(self.dd()?, name).await?)
    }

    /// The Docker health of the container named `name`, as the daemon reports it, or `None`
    /// where there is no such container or it carries no health check.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn container_health(&self, name: &str) -> Result<Option<String>, Failure> {
        Ok(crate::docker::container_health(self.dd()?, name).await?)
    }

    /// Inspect the first running container whose name contains the name
    /// asked for, on node A.
    ///
    /// # Errors
    ///
    /// When the throwaway Docker host cannot be asked.
    pub async fn container_details(
        &self,
        name: &str,
    ) -> Result<Option<crate::docker::ContainerDetails>, Failure> {
        Ok(crate::docker::container_details(self.dd()?, name).await?)
    }

    /// Inspect the first container whose name contains the name asked for
    /// on the given node, stopped ones included when `all`.
    ///
    /// # Errors
    ///
    /// When a daemon cannot be asked.
    pub async fn container_details_on(
        &self,
        node: Node,
        name: &str,
        all: bool,
    ) -> Result<Option<crate::docker::ContainerDetails>, Failure> {
        let docker = self.node(node)?;
        let found = if all {
            crate::docker::container_details_all(docker, name).await?
        } else {
            crate::docker::container_details(docker, name).await?
        };
        Ok(found)
    }

    /// Kill the first running container whose name contains the name asked
    /// for, on node A.
    ///
    /// # Errors
    ///
    /// When there is no such container, or a daemon cannot be asked.
    pub async fn kill_container_named(&self, name: &str) -> Result<(), Failure> {
        let id = self
            .container(name)
            .await?
            .ok_or_else(|| Failure::new(format!("no running container named {name}")))?;
        Ok(crate::docker::kill_container(self.dd()?, &id).await?)
    }

    /// Stop (``docker stop``) the first container whose name contains the
    /// name asked for, on node A: its restart policy does not bring a
    /// manually stopped container back, so only the product's watchdog
    /// can.
    ///
    /// # Errors
    ///
    /// When there is no container by that name, or a daemon cannot be
    /// asked.
    pub async fn stop_container_named(&self, name: &str) -> Result<(), Failure> {
        let id = crate::docker::container_id(self.dd()?, name)
            .await?
            .ok_or_else(|| Failure::new(format!("no container named {name}")))?;
        crate::docker::kill_container(self.dd()?, &id).await?;
        Ok(())
    }

    /// Stop node C's container on the host daemon, as losing that node does.
    ///
    /// # Errors
    ///
    /// When there is no node C, or the host daemon cannot stop it.
    pub async fn stop_remote_c(&self) -> Result<(), Failure> {
        let remote = self.remote_c.as_ref().ok_or_else(|| {
            Failure::new("node C was not started; register the scenario with Scenario::three_nodes")
        })?;
        let id = crate::docker::container_id(self.host()?, &remote.node.name)
            .await?
            .ok_or_else(|| Failure::new(format!("no container named {}", remote.node.name)))?;
        crate::docker::kill_container(self.host()?, &id).await?;
        Ok(())
    }

    /// Start node C's container again after [`Env::stop_remote_c`].
    ///
    /// # Errors
    ///
    /// When there is no node C, or the host daemon cannot start it.
    pub async fn start_remote_c(&self) -> Result<(), Failure> {
        let remote = self.remote_c.as_ref().ok_or_else(|| {
            Failure::new("node C was not started; register the scenario with Scenario::three_nodes")
        })?;
        let details = crate::docker::container_details_all(self.host()?, &remote.node.name)
            .await?
            .ok_or_else(|| Failure::new(format!("no container named {}", remote.node.name)))?;
        let id = details.id;
        self.host()?
            .start_container(&id, None::<bollard::query_parameters::StartContainerOptions>)
            .await
            .map_err(|e| Failure::new(e.to_string()))?;
        Ok(())
    }

    /// Kill the first running container whose name contains the name asked
    /// for, on the given node.
    ///
    /// # Errors
    ///
    /// When there is no such container, or a daemon cannot be asked.
    pub async fn kill_container_on(&self, node: Node, name: &str) -> Result<(), Failure> {
        let docker = self.node(node)?;
        let id = crate::docker::container_id(docker, name)
            .await?
            .ok_or_else(|| Failure::new(format!("no running container named {name}")))?;
        Ok(crate::docker::kill_container(docker, &id).await?)
    }

    /// The last lines of a container's log, by the name it is found under,
    /// on node A.
    ///
    /// # Errors
    ///
    /// When a daemon cannot be asked.
    pub async fn container_logs(&self, name: &str, lines: usize) -> Result<String, Failure> {
        let id = self
            .container(name)
            .await?
            .ok_or_else(|| Failure::new(format!("no container named {name} is running")))?;
        Ok(crate::docker::logs(self.dd()?, &id, lines).await?)
    }

    /// The last lines of a container's log on the given node, by the name
    /// it is found under there (stopped containers included).
    ///
    /// # Errors
    ///
    /// When a daemon cannot be asked.
    pub async fn container_logs_on(
        &self,
        node: Node,
        name: &str,
        lines: usize,
    ) -> Result<String, Failure> {
        let docker = self.node(node)?;
        let id = crate::docker::container_id(docker, name)
            .await?
            .ok_or_else(|| Failure::new(format!("no container named {name} is running")))?;
        Ok(crate::docker::logs(docker, &id, lines).await?)
    }

    /// Whether a service or a running container named by `needle` exists on
    /// the given node, asked from that node's daemon.
    ///
    /// # Errors
    ///
    /// When a daemon cannot be asked.
    pub async fn exists_on(&self, node: Node, needle: &str) -> Result<bool, Failure> {
        let inventory = crate::docker::inventory(self.node(node)?).await?;
        Ok(!inventory.named(needle).is_empty())
    }

    /// The service details of a service on the given node; None when there
    /// is no such service there.
    ///
    /// # Errors
    ///
    /// When a daemon cannot be asked.
    pub async fn service_on(
        &self,
        node: Node,
        name: &str,
    ) -> Result<Option<crate::docker::ServiceDetails>, Failure> {
        Ok(crate::docker::service(self.node(node)?, name).await?)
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

    /// `docker exec` in a container on the host daemon: node B's own container,
    /// which lives there and not in the inner daemon [`Env::exec`] asks.
    ///
    /// # Errors
    ///
    /// When no host daemon was reached, or the command could not be run.
    pub async fn host_exec(
        &self,
        container: &str,
        env: &[String],
        cmd: &[&str],
    ) -> Result<ExecResult, Failure> {
        Ok(crate::docker::exec(self.host()?, container, env, cmd).await?)
    }

    /// Start a plain-HTTP registry container on the test network and attach
    /// node A's daemon container to that network, returning the registry's
    /// `address:5000` as both daemons see it, so a build on A can push what
    /// a deploy on B then pulls.
    ///
    /// # Errors
    ///
    /// When there is no node B, the registry cannot be started, or node A
    /// cannot join its network.
    pub async fn start_registry_on_network(&self) -> Result<String, Failure> {
        let network = self.network.clone().ok_or_else(|| Failure::new(NOT_TWO_NODES))?;
        let host = self.host()?.clone();
        let started = crate::docker::start(
            &host,
            &crate::docker::Spec {
                run_id: self.run_id.clone(),
                role: "registry",
                image: "registry:2",
                env: Vec::new(),
                cmd: Vec::new(),
                privileged: false,
                binds: Vec::new(),
                ports: Vec::new(),
                network: Some(&network),
                static_ip: None,
                fixed_ports: false,
            },
        )
        .await?;
        self.note_started(&started);
        let address = started.address.ok_or_else(|| {
            Failure::new(format!("{} reported no address on {network}", started.name))
        })?;
        // Node A's daemon lives in this container: put it on the test network
        // too, or it could never reach the registry it is asked to push to
        // (cross-bridge forwarding to the registry's subnet times out). The
        // test network's pinned subnet (172.30.0.0/16) never collides with
        // the default bridge's, so joining it cannot route-conflict.
        let dind = format!("oxploy-e2e-{}-dind", self.run_id);
        let request = bollard::models::NetworkConnectRequest {
            container: dind.clone(),
            endpoint_config: None,
        };
        match host.connect_network(&network, request).await {
            Ok(()) => {}
            Err(error) => {
                if !error.to_string().contains("already exists") {
                    return Err(Failure::new(format!("node A could not join {network}: {error}")));
                }
            }
        }
        Ok(format!("{address}:5000"))
    }
    /// Start a registry on the test network that refuses anyone without
    /// credentials, whose htpasswd line is `htpasswd_line`
    /// (`<user>:<bcrypt hash>`), and attach node A's daemon container to
    /// that network as [`Env::start_registry_on_network`] does. Answers the
    /// registry's `address:5000` and the name of the volume holding its
    /// htpasswd file, which the caller removes when it is done: the volume
    /// is how the file reaches a container of the host daemon without
    /// either side knowing the other's filesystem.
    ///
    /// # Errors
    ///
    /// When there is no node B, the volume or containers cannot be started,
    /// or the file cannot be written.
    pub async fn start_auth_registry_on_network(
        &self,
        htpasswd_line: &str,
    ) -> Result<(String, String), Failure> {
        let network = self.network.clone().ok_or_else(|| Failure::new(NOT_TWO_NODES))?;
        let host = self.host()?.clone();
        let volume = format!("oxploy-e2e-{}-regauth", self.run_id);
        crate::docker::create_volume(&host, &volume).await?;
        let writer = crate::docker::start(
            &host,
            &crate::docker::Spec {
                run_id: self.run_id.clone(),
                role: "regauth-write",
                image: "busybox:stable",
                env: Vec::new(),
                cmd: vec!["sleep".to_owned(), "300".to_owned()],
                privileged: false,
                binds: vec![format!("{volume}:/auth")],
                ports: Vec::new(),
                network: None,
                static_ip: None,
                fixed_ports: false,
            },
        )
        .await?;
        self.note_started(&writer);
        let written = crate::docker::exec(
            &host,
            &writer.name,
            &[],
            &["sh", "-c", &format!("printf '%s\\n' '{htpasswd_line}' > /auth/htpasswd")],
        )
        .await?;
        if !written.succeeded() {
            return Err(Failure::new(format!(
                "writing the registry htpasswd file failed: {}",
                written.output()
            )));
        }
        let _ = host
            .remove_container(
                &writer.name,
                Some(
                    bollard::query_parameters::RemoveContainerOptionsBuilder::default()
                        .force(true)
                        .build(),
                ),
            )
            .await;
        let started = crate::docker::start(
            &host,
            &crate::docker::Spec {
                run_id: self.run_id.clone(),
                role: "authregistry",
                image: "registry:2",
                env: vec![
                    "REGISTRY_AUTH=htpasswd".to_owned(),
                    "REGISTRY_AUTH_HTPASSWD_REALM=registry".to_owned(),
                    "REGISTRY_AUTH_HTPASSWD_PATH=/auth/htpasswd".to_owned(),
                ],
                cmd: Vec::new(),
                privileged: false,
                binds: vec![format!("{volume}:/auth:ro")],
                ports: Vec::new(),
                network: Some(&network),
                static_ip: None,
                fixed_ports: false,
            },
        )
        .await?;
        self.note_started(&started);
        let address = started.address.ok_or_else(|| {
            Failure::new(format!("{} reported no address on {network}", started.name))
        })?;
        let dind = format!("oxploy-e2e-{}-dind", self.run_id);
        let request = bollard::models::NetworkConnectRequest {
            container: dind.clone(),
            endpoint_config: None,
        };
        match host.connect_network(&network, request).await {
            Ok(()) => {}
            Err(error) => {
                if !error.to_string().contains("already exists") {
                    return Err(Failure::new(format!("node A could not join {network}: {error}")));
                }
            }
        }
        Ok((format!("{address}:5000"), volume))
    }

    /// Node B's container name (`oxploy-e2e-<run id>-remote`), `None` on one node.
    #[must_use]
    pub fn remote_container(&self) -> Option<String> {
        self.remote.as_ref().map(|remote| remote.node.name.clone())
    }

    /// Node C as the runner reaches it, `None` on fewer than three nodes.
    #[must_use]
    pub fn third_node(&self) -> Option<crate::nodes::RemoteNode> {
        self.remote_c.as_ref().map(|remote| remote.node.clone())
    }

    /// Node C's container name (`oxploy-e2e-<run id>-remote-c`), `None` on fewer than three nodes.
    #[must_use]
    pub fn third_container(&self) -> Option<String> {
        self.remote_c.as_ref().map(|remote| remote.node.name.clone())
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

    /// The host daemon (not the throwaway one): what a scenario that must
    /// start real containers beside the product needs, such as the panel
    /// image proving its own update (P18.S07).
    pub fn host_docker(&self) -> Result<&Docker, Failure> {
        self.host()
    }

    /// Put a forwarder named `oxploy-panel` on the inner Docker network,
    /// forwarding port 3000 to the panel process on the host, so the proxy in
    /// the throwaway host can serve the panel's own domain in the browser
    /// stack (UI-045).
    ///
    /// # Errors
    ///
    /// When the throwaway daemon or host gateway is unavailable, or the
    /// forwarder cannot start.
    pub async fn start_panel_forwarder(&self) -> Result<(), Failure> {
        let docker = self.dd()?;
        let gateway = self
            .host_gateway()
            .ok_or_else(|| Failure::new("the host daemon names no bridge gateway"))?;
        let ip: std::net::IpAddr = gateway
            .parse()
            .map_err(|e| Failure::new(format!("host gateway {gateway} is not an address: {e}")))?;
        let target = SocketAddr::new(ip, self.api_port);
        crate::docker::start_forwarder_on_network(
            docker,
            &self.run_id,
            "panel-forwarder",
            "alpine/socat",
            "oxploy-network",
            "oxploy-panel",
            target,
        )
        .await?;
        Ok(())
    }

    /// The loopback-facing address of the host daemon's default bridge, as a
    /// sandbox on that bridge reaches the host and its helper containers.
    #[must_use]
    pub fn host_gateway(&self) -> Option<&str> {
        self.host_gateway.as_deref()
    }

    fn host(&self) -> Result<&Docker, Failure> {
        self.host.as_ref().ok_or_else(|| Failure::new("no Docker daemon was ever reached"))
    }

    fn node_b(&self) -> Result<&Remote, Failure> {
        self.remote.as_ref().ok_or_else(|| Failure::new(NOT_TWO_NODES))
    }

    fn node_b_mut(&mut self) -> Result<&mut Remote, Failure> {
        self.remote.as_mut().ok_or_else(|| Failure::new(NOT_TWO_NODES))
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
    /// product in the Docker-in-Docker host, then the admin account. With
    /// [`Topology::TwoNodes`], node B comes up on the test network after the
    /// containers, and is registered as a remote server through the API once
    /// there is an admin. Every step that is a product check is recorded as
    /// one.
    ///
    /// # Errors
    ///
    /// When any step fails. What was started is left for [`Env::teardown`].
    pub async fn up(&mut self, topology: Topology) -> Result<(), Failure> {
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
        self.host_gateway = crate::docker::bridge_gateway(&docker).await.ok();
        let three_nodes = topology == Topology::ThreeNodes;
        let two_nodes = three_nodes || topology == Topology::TwoNodes;
        if two_nodes {
            self.start_node_b(&docker).await?;
        }
        if three_nodes {
            self.start_node_c(&docker).await?;
        }
        self.wait_for_daemons().await?;
        self.start_local_servers().await?;
        self.install().await?;
        self.create_admin().await?;
        if two_nodes {
            self.check_node_b().await?;
            self.register_remote_server().await?;
        }
        if three_nodes {
            self.check_node_c().await?;
        }
        Ok(())
    }

    async fn start_containers(&mut self, docker: &Docker) -> Result<(), Failure> {
        // The same path inside and outside: the proxy, which runs in the
        // Docker-in-Docker host, reads the config the server writes out here.
        let data = self.data_dir.display().to_string();
        // Swarm, its network and every service live in here, so the host's own Docker is only asked for these three containers, and for node B and the test network when there is one.
        let dind = crate::docker::start(
            docker,
            &crate::docker::Spec {
                run_id: self.run_id.clone(),
                role: "dind",
                image: &self.options.image_dind,
                // An empty value switches TLS off: the daemon answers on 2375, on loopback only.
                env: vec!["DOCKER_TLS_CERTDIR=".to_owned()],
                // Private bridge registries (the build-server scenario's local
                // registry on a bridge network) and loopback registries are plain
                // HTTP: a daemon that refuses them could never pull from a local
                // registry at all.
                cmd: vec![
                    "/usr/local/bin/dockerd-entrypoint.sh".to_owned(),
                    "--tls=false".to_owned(),
                    "--insecure-registry=127.0.0.0/8".to_owned(),
                    "--insecure-registry=172.16.0.0/12".to_owned(),
                    "--insecure-registry=10.0.0.0/8".to_owned(),
                    "--insecure-registry=192.168.0.0/16".to_owned(),
                ],
                privileged: true,
                binds: vec![format!("{data}:{data}")],
                ports: vec![
                    DIND_PORT,
                    WEB_PORT,
                    WEBSECURE_PORT,
                    ALT_WEB_PORT,
                    ALT_WEBSECURE_PORT,
                    OIDC_PORT,
                ],
                network: None,
                static_ip: None,
                fixed_ports: false,
            },
        )
        .await?;
        self.note_started(&dind);
        self.dind = Some(required_port(&dind, DIND_PORT)?);
        self.traefik = dind.ports.get(&WEB_PORT).copied();
        self.traefik_secure = dind.ports.get(&WEBSECURE_PORT).copied();
        self.traefik_alt = dind.ports.get(&ALT_WEB_PORT).copied();
        self.traefik_alt_secure = dind.ports.get(&ALT_WEBSECURE_PORT).copied();
        self.oidc_port = dind.ports.get(&OIDC_PORT).copied();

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
                network: None,
                static_ip: None,
                fixed_ports: false,
            },
        )
        .await?;
        self.note_started(&postgres);
        self.postgres_port = Some(required_port(&postgres, POSTGRES_PORT)?.port());
        self.write_pg_tools()?;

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
                network: None,
                static_ip: None,
                fixed_ports: false,
            },
        )
        .await?;
        self.note_started(&s3);
        self.s3 = Some(required_port(&s3, S3_PORT)?);
        Ok(())
    }

    /// Start a Keycloak container on the host daemon (P14.S06), for the
    /// `saml_keycloak` scenario: same published-port pattern as the
    /// postgres and s3 containers, torn down with the run by label.
    /// Returns the base URL the runner reaches it at (`http://127.0.0.1:<port>`).
    ///
    /// # Errors
    ///
    /// When the image cannot be pulled or the container cannot be started.
    pub(crate) async fn start_keycloak(&self) -> Result<String, Failure> {
        let docker = self.host()?.clone();
        let image = env_or("OXPLOY_E2E_IMAGE_KEYCLOAK", "quay.io/keycloak/keycloak:26.3.2");
        let container = crate::docker::start(
            &docker,
            &crate::docker::Spec {
                run_id: self.run_id.clone(),
                role: "keycloak",
                image: &image,
                env: vec![
                    "KC_BOOTSTRAP_ADMIN_USERNAME=admin".to_owned(),
                    "KC_BOOTSTRAP_ADMIN_PASSWORD=keycloak-admin-p14".to_owned(),
                    "KC_HOSTNAME_STRICT=false".to_owned(),
                    "KC_HTTP_ENABLED=true".to_owned(),
                    "KC_HEALTH_ENABLED=true".to_owned(),
                ],
                cmd: vec!["start-dev".to_owned()],
                privileged: false,
                binds: Vec::new(),
                ports: vec![8080],
                network: None,
                static_ip: None,
                fixed_ports: false,
            },
        )
        .await?;
        self.note_started(&container);
        let addr = required_port(&container, 8080)?;
        let base = format!("http://{addr}");
        // Wait until the realm endpoint answers (the health endpoints are
        // not enabled by default); on timeout the container's own log tail
        // is the failure message, which is how the 2026-12-14 CI run failed
        // opaquely when Keycloak never came up.
        for _ in 0..150 {
            if let Ok(reply) = self
                .http
                .get(format!("{base}/realms/master"))
                .timeout(Duration::from_secs(20))
                .send()
                .await
                && reply.status().is_success()
            {
                return Ok(base);
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        let tail = crate::docker::logs(&docker, &container.name, 40)
            .await
            .unwrap_or_else(|e| format!("(no container log: {e})"));
        Err(Failure::new(format!(
            "keycloak never answered {base}/realms/master; last log lines:\n{tail}"
        )))
    }

    /// Bring node B up on the test network: a second Docker-in-Docker host
    /// that also runs `sshd`. It publishes no port, so that network is the
    /// only place it answers.
    ///
    /// # Errors
    ///
    /// When the image cannot be built or the container cannot be started, or
    /// it reports no address on the network.
    async fn start_node_b(&mut self, docker: &Docker) -> Result<(), Failure> {
        let network = crate::nodes::test_network(&self.run_id);
        crate::docker::create_network(docker, &network, &self.run_id).await?;
        self.network = Some(network.clone());
        let image = crate::docker::ensure_sshd_image(docker, &self.options.image_dind).await?;
        if image.built {
            self.out.line(format!(
                "built {}: {} with OpenSSH's server added, the first time on this daemon",
                image.name, self.options.image_dind
            ));
        }
        let spec = crate::nodes::node_b_spec(&self.run_id, &network, &image.name);
        let remote = crate::docker::start(docker, &spec).await?;
        self.note_started(&remote);
        let address = remote.address.ok_or_else(|| {
            Failure::new(format!("{} reported no address on {network}", remote.name))
        })?;
        let daemon = crate::docker::connect_inner(SocketAddr::new(address, DIND_PORT))?;
        self.remote = Some(Remote {
            node: RemoteNode { name: remote.name, address },
            docker: daemon,
            server_id: None,
        });
        Ok(())
    }

    /// Bring node C up on the test network: a third Docker-in-Docker host
    /// with `sshd`, like node B but behind it for jump-host scenarios.
    ///
    /// # Errors
    ///
    /// When the container cannot be started or reports no address.
    async fn start_node_c(&mut self, docker: &Docker) -> Result<(), Failure> {
        let network = self.network.clone().ok_or_else(|| Failure::new(NOT_TWO_NODES))?;
        let image = crate::docker::ensure_sshd_image(docker, &self.options.image_dind).await?;
        let mut spec = crate::nodes::node_b_spec(&self.run_id, &network, &image.name);
        spec.role = "remote-c";
        let remote = crate::docker::start(docker, &spec).await?;
        self.note_started(&remote);
        let address = remote.address.ok_or_else(|| {
            Failure::new(format!("{} reported no address on {network}", remote.name))
        })?;
        let daemon = crate::docker::connect_inner(SocketAddr::new(address, DIND_PORT))?;
        self.remote_c = Some(Remote {
            node: RemoteNode { name: remote.name, address },
            docker: daemon,
            server_id: None,
        });
        Ok(())
    }

    /// Record what has to hold of node C: it answers, and only on the test network.
    ///
    /// # Errors
    ///
    /// When node C or its container cannot be asked.
    async fn check_node_c(&mut self) -> Result<(), Failure> {
        self.checks.section("Node C");
        let remote = self.remote_c.as_ref().ok_or_else(|| {
            Failure::new("node C was not started; register the scenario with Scenario::three_nodes")
        })?;
        let (name, address, ssh) =
            (remote.node.name.clone(), remote.node.address, remote.node.ssh());
        let daemon = answers(remote.docker.ping()).await;
        self.checks.is("node C's Docker daemon answers on the test network", daemon, || {
            format!("no answer at {address}:{DIND_PORT}")
        });
        let takes = answers(tokio::net::TcpStream::connect(ssh)).await;
        self.checks.is("node C's sshd takes connections on the test network", takes, || {
            format!("no connection at {ssh}")
        });
        let network = self.network.clone().ok_or_else(|| Failure::new(NOT_TWO_NODES))?;
        let settings = crate::docker::network_settings(self.host()?, &name).await?;
        let (published, networks) = crate::docker::reachable_at(&settings);
        self.is("node C publishes no port", published.is_empty(), || {
            format!("published on the host: {}", published.join(", "))
        });
        self.is("node C is on the test network alone", networks == [network], || {
            networks.join(", ")
        });
        Ok(())
    }
    fn note_started(&self, container: &Throwaway) {
        let mut ports: Vec<(u16, String)> =
            container.ports.iter().map(|(port, addr)| (*port, addr.to_string())).collect();
        ports.sort_unstable();
        let ports: Vec<String> =
            ports.into_iter().map(|(port, addr)| format!("{port} on {addr}")).collect();
        let where_ = match (ports.is_empty(), container.address) {
            (false, _) => ports.join(", "),
            (true, Some(address)) => format!("no port published, {address} on its network"),
            (true, None) => String::from("no port published"),
        };
        self.out.line(format!("started {} ({})", container.name, where_));
    }

    async fn wait_for_daemons(&mut self) -> Result<(), Failure> {
        let dind = self.dind.ok_or_else(|| {
            Failure::new("the Docker-in-Docker container reported no daemon port")
        })?;
        let mut inner = None;
        let mut remote = Ok(true);
        for _ in 0..STARTUP_TRIES {
            if let Ok(client) = crate::docker::connect_inner(dind)
                && client.ping().await.is_ok()
                && self.postgres_ready().await
            {
                inner = Some(client);
            }
            remote = self.node_b_answers().await;
            if inner.is_some() && remote == Ok(true) {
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
        if let Err(what) = remote {
            let network = self.network.as_deref().unwrap_or("<no network>");
            return Err(Failure::new(format!(
                "node B did not answer in {} seconds: {what}. It publishes no port, so it is reached at its address on the test network {network}: the Docker host has to be able to route to its own bridge networks, as Docker on Linux can",
                STARTUP_TRIES * 2
            )));
        }
        Ok(())
    }

    /// Whether node B's `sshd` takes connections and its daemon answers; for
    /// an environment of one node, yes.
    async fn node_b_answers(&self) -> Result<bool, String> {
        let Some(remote) = &self.remote else {
            return Ok(true);
        };
        let mut missing = Vec::new();
        if !answers(remote.docker.ping()).await {
            missing.push(format!(
                "its Docker daemon does not answer at {}:{}",
                remote.node.address, DIND_PORT
            ));
        }
        if !answers(tokio::net::TcpStream::connect(remote.node.ssh())).await {
            missing.push(format!("its sshd does not take connections at {}", remote.node.ssh()));
        }
        if let Some(remote_c) = &self.remote_c {
            if !answers(remote_c.docker.ping()).await {
                missing.push(format!(
                    "node C's Docker daemon does not answer at {}:{}",
                    remote_c.node.address, DIND_PORT
                ));
            }
            if !answers(tokio::net::TcpStream::connect(remote_c.node.ssh())).await {
                missing.push(format!(
                    "node C's sshd does not take connections at {}",
                    remote_c.node.ssh()
                ));
            }
        }
        if missing.is_empty() { Ok(true) } else { Err(missing.join(" and ")) }
    }

    /// Record what has to hold of node B in every two-node environment: it
    /// answers, and only on the test network.
    ///
    /// # Errors
    ///
    /// When node B or its container cannot be asked.
    async fn check_node_b(&mut self) -> Result<(), Failure> {
        self.checks.section("Node B");
        let (name, address, ssh) = {
            let remote = self.node_b()?;
            (remote.node.name.clone(), remote.node.address, remote.node.ssh())
        };
        let daemon = answers(self.node_b()?.docker.ping()).await;
        self.checks.is("node B's Docker daemon answers on the test network", daemon, || {
            format!("no answer at {address}:{DIND_PORT}")
        });
        let takes = answers(tokio::net::TcpStream::connect(ssh)).await;
        self.checks.is("node B's sshd takes connections on the test network", takes, || {
            format!("no connection at {ssh}")
        });
        let network = self.network.clone().ok_or_else(|| Failure::new(NOT_TWO_NODES))?;
        let settings = crate::docker::network_settings(self.host()?, &name).await?;
        let (published, networks) = crate::docker::reachable_at(&settings);
        self.checks.is("node B publishes no port", published.is_empty(), || {
            format!("published on the host: {}", published.join(", "))
        });
        self.is("node B is on the test network alone", networks == [network], || {
            networks.join(", ")
        });
        Ok(())
    }

    /// Register node B as a remote server through the API, as an operator
    /// does: the server generates a key pair, the public half goes onto node
    /// B, and the server's row for node B carries the key's id. It ends by
    /// asking the server to reach node B over SSH, which is what a
    /// registration is for (P03.S01).
    ///
    /// # Errors
    ///
    /// When the server refuses a step.
    async fn register_remote_server(&mut self) -> Result<(), Failure> {
        self.checks.section("Remote server");
        let api = self.api()?;
        // A server has to name an organization. A clean install has none until its first project is made, and its admin is a member of none, so the environment takes the first one the product has, or makes the one the first project would make, with the admin as its owner.
        let first = match api.organizations().await {
            Ok(page) => page
                .data
                .into_iter()
                .find(|organization| !organization.id.is_empty())
                .map(|organization| organization.id),
            Err(error) => {
                return Err(
                    self.abort(format!("the server did not list its organizations: {error}"))
                );
            }
        };
        let organization = if let Some(id) = first {
            id
        } else {
            let owner = self
                .checks
                .need("the admin's user id", self.admin_id.clone().filter(|id| !id.is_empty()))?;
            let made = asked(
                &mut self.checks,
                "the server makes an organization for node B's server",
                api.post_typed(
                    "organizations",
                    &CreateOrganization {
                        name: "Default Organization".to_owned(),
                        owner_id: owner,
                    },
                ),
            )
            .await?;
            made.decode::<Organization>()?.id
        };

        // `POST /ssh-keys` keeps the public half of a key only, so a pair the server makes itself is the only kind that has a private half.
        let made = asked(
            &mut self.checks,
            "the server generates a key for node B",
            api.post_typed(
                "ssh-keys/generate",
                &GenerateSshKey {
                    name: REMOTE_ROLE.to_owned(),
                    organization_id: Some(organization.clone()),
                },
            ),
        )
        .await?;
        let key: SshKey = made.decode()?;
        let key = self.checks.need(
            "the generated key's public half",
            (!key.id.is_empty() && !key.public_key.is_empty()).then_some(key),
        )?;
        self.authorize_on_node_b(&key.public_key).await?;

        let address = self.node_b()?.node.address;
        let registered = asked(
            &mut self.checks,
            "node B is registered as a remote server",
            api.post_typed(
                "servers",
                &CreateServer {
                    name: REMOTE_ROLE.to_owned(),
                    ip_address: address.to_string(),
                    port: Some(i32::from(SSH_PORT)),
                    username: SSH_USER.to_owned(),
                    ssh_key_id: Some(key.id),
                    organization_id: organization,
                    jump_server_id: None,
                },
            ),
        )
        .await?;
        let server: crate::api::Id = registered.decode()?;
        let server =
            self.checks.need("remote server id", (!server.id.is_empty()).then_some(server.id))?;
        self.node_b_mut()?.server_id = Some(server.clone());

        // What the registration is for: the server logs in to node B with the key it
        // generated and runs its prerequisites there over SSH (P03.S01). The answer
        // is read raw, so that a refusal carries the server's own words, and a
        // refusal fails every two-node scenario at registration, as it should: no
        // remote deploy can work without it.
        let version =
            crate::docker::daemon_version(&self.node_b()?.docker).await.unwrap_or_default();
        let answer = api.get(&format!("servers/{server}/prerequisites")).await?;
        let accepted = (200..300).contains(&answer.code());
        let why = if accepted { String::new() } else { format!("; {}", self.why_no_login().await) };
        let said = answer.problem();
        self.checks.is("the server logs in to node B with the key it generated", accepted, || {
            format!("{said}{why}")
        });
        if accepted {
            let report: Prerequisites = answer.decode()?;
            self.checks.is(
                "the server's report of node B names node B's Docker daemon",
                report.docker_version.contains(&version),
                || {
                    format!(
                        "it says '{}'; node B's daemon is version {version}",
                        report.docker_version
                    )
                },
            );
        }
        Ok(())
    }

    /// What the server left behind when it could not log in to node B, from
    /// which the reason can be read: how it stored the key's private half,
    /// and whether it got as far as trusting node B's host key. It logs in
    /// with a key only after decoding the private half, so a connection that
    /// never happened was refused before that.
    async fn why_no_login(&self) -> String {
        let address = self
            .node_b()
            .map_or_else(|_| String::from("<no node B>"), |remote| remote.node.ssh().to_string());
        let trusted =
            std::fs::read_to_string(self.data_dir.join("known_hosts")).unwrap_or_default();
        let handshake = if trusted.contains(&address) {
            format!("it trusted node B's host key at {address}, so it got as far as the handshake")
        } else {
            format!(
                "it never trusted node B's host key at {address}, so it did not get as far as a connection"
            )
        };
        format!("{}; {handshake}", self.stored_key_mark().await)
    }

    /// How the server stored the private half of node B's key, read from the
    /// environment's own Postgres: its first four characters and nothing
    /// more. `enc:` is the mark of an encrypted value; a key in the clear
    /// begins with `----`.
    async fn stored_key_mark(&self) -> String {
        let unread = String::from("the private half it stored could not be read");
        let Ok(host) = self.host() else {
            return unread;
        };
        let postgres = format!("oxploy-e2e-{}-postgres", self.run_id);
        let read = [
            "psql",
            "-h",
            "127.0.0.1",
            "-U",
            "oxploy",
            "-d",
            "oxploy",
            "-Atc",
            "select left(private_key, 4) from ssh_key",
        ];
        match crate::docker::exec(host, &postgres, &[], &read).await {
            Ok(result) if result.succeeded() => format!(
                "the private half it stored begins with '{}', {}",
                result.stdout.trim(),
                if result.stdout.trim() == "enc:" {
                    "the mark of an encrypted value"
                } else {
                    "not the mark of an encrypted value"
                }
            ),
            _ => unread,
        }
    }

    /// Put a public key on node B, as an operator does on a new server: into
    /// `root`'s `authorized_keys`. It is public, and travels in the
    /// environment of one `exec`, never on a command line.
    ///
    /// # Errors
    ///
    /// When the key cannot be put there.
    async fn authorize_on_node_b(&mut self, public_key: &str) -> Result<(), Failure> {
        const INSTALL: &str = "printf '%s\\n' \"$OXPLOY_E2E_PUBLIC_KEY\" >> /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys";
        let (host, name) = (self.host()?.clone(), self.node_b()?.node.name.clone());
        let installed = crate::docker::exec(
            &host,
            &name,
            &[format!("OXPLOY_E2E_PUBLIC_KEY={public_key}")],
            &["sh", "-c", INSTALL],
        )
        .await;
        let on = installed.as_ref().is_ok_and(ExecResult::succeeded);
        self.checks.is("the generated public key is on node B", on, || match &installed {
            Err(error) => format!("the command in {name} could not be run: {error}"),
            Ok(result) => {
                format!("exit code {:?}: {}", result.exit_code, result.output().trim_end())
            }
        });
        if on {
            Ok(())
        } else {
            Err(Failure::new(format!("the generated public key is not on node B ({name})")))
        }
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
            (
                crate::git::COMMIT_REPO,
                Arc::new(GitRepo::write(
                    &self.work_dir.join(crate::git::COMMIT_REPO),
                    &[
                        (crate::git::PAGE, crate::git::FIRST_PAGE),
                        ("Dockerfile", crate::git::COMMIT_DOCKERFILE),
                    ],
                )?),
            ),
            (
                crate::git::ENVFLAGS_REPO,
                Arc::new(GitRepo::write(
                    &self.work_dir.join(crate::git::ENVFLAGS_REPO),
                    &[
                        (crate::git::PAGE, crate::git::FIRST_PAGE),
                        ("Dockerfile", crate::git::ENVFLAGS_DOCKERFILE),
                        (".env.example", "# an example\nPREFILL_ME=from-example\n"),
                    ],
                )?),
            ),
            (
                crate::git::PY_REPO,
                Arc::new(GitRepo::write(
                    &self.work_dir.join(crate::git::PY_REPO),
                    &[
                        (crate::git::PAGE, crate::git::FIRST_PAGE),
                        ("server.py", crate::git::PY_SERVER),
                        ("requirements.txt", "# no dependencies\n"),
                        ("Procfile", crate::git::PY_PROCFILE),
                    ],
                )?),
            ),
        ])
    }

    async fn start_local_servers(&mut self) -> Result<(), Failure> {
        let repos = self.sample_repos()?;
        self.repos = repos.iter().map(|(name, repo)| ((*name).to_owned(), repo.clone())).collect();
        self.git = Some(GitServer::start(&repos).await?);
        self.github_fake = Some(FakeGitHub::start().await?);
        self.sink = Some(Sink::start().await?);
        self.releases = Some(Releases::start().await?);
        self.telegram = Some(Telegram::start().await?);
        self.cloudflare = Some(Cloudflare::start().await?);
        self.ses_fake = Some(FakeSes::start().await?);
        self.ngrok = Some(FakeNgrok::start().await?);
        // The cloud provider form creates its server at the address of node
        // B when the topology has one, so provisioning reaches a real SSH
        // host and ends ready.
        let cloud_ip = self
            .remote
            .as_ref()
            .map_or_else(|| "127.0.0.1".to_owned(), |remote| remote.node.address.to_string());
        self.hetzner = Some(FakeHetzner::start(&cloud_ip).await?);
        let oidc = Oidc::start().await?;
        // The auth service inside the throwaway host reaches the stand-in
        // through the bridge network's gateway, the way its containers reach
        // a registry the runner holds (`RegistryRef::gateway`).
        let port = oidc
            .url()
            .rsplit(':')
            .next()
            .and_then(|port| port.parse::<u16>().ok())
            .ok_or_else(|| Failure::new("the OIDC stand-in bound no port"))?;
        let gateway = crate::docker::bridge_gateway(self.host()?).await.map_err(Failure::from)?;
        let issuer = format!("http://{gateway}:{port}");
        oidc.set_issuer(issuer.clone());
        self.oidc_issuer = Some(issuer);
        self.oidc_fake = Some(oidc);
        Ok(())
    }

    /// The environment the `oxploy` binary runs with.
    fn product_env(&self) -> Vec<(String, String)> {
        let docker_host =
            self.dind.map_or_else(|| "127.0.0.1:9".to_owned(), |addr| format!("tcp://{addr}"));
        let mut env = vec![
            ("DOCKER_HOST".to_owned(), docker_host),
            ("DATABASE_URL".to_owned(), self.postgres_url()),
            ("OXPLOY_DATA_KEY".to_owned(), self.data_key.clone()),
            ("OXPLOY_SECRET".to_owned(), self.secret.clone()),
            ("OXPLOY_DATA_DIR".to_owned(), self.data_dir.display().to_string()),
            // No OXPLOY_PROXY pin: setup persists the chosen proxy in
            // the settings row, and a switch through the API stores it
            // there too. Pinning it here would make every later switch
            // read back as unchanged.
            // The connector image a tunnel scenario builds on the
            // target daemon (see `ensure_cloudflared_fake`).
            (
                "OXPLOY_CLOUDFLARED_IMAGE".to_owned(),
                "oxploy-e2e-fake-cloudflared:latest".to_owned(),
            ),
            // The agent image a two-node scenario builds on node B from
            // the binary beside the runner (see `ensure_agent_image`):
            // node B has no registry image of Oxploy's to pull.
            ("OXPLOY_AGENT_IMAGE".to_owned(), "oxploy-e2e-agent:latest".to_owned()),
            // The releases the panel checks against: the stack's stand-in,
            // reached through the same OXPLOY_RELEASES_URL override a fork
            // deployment uses for its own releases, so a run never waits on
            // the real host's rate limits. Before the stand-in starts, the
            // fork's releases are the fallback.
            ("OXPLOY_RELEASES_URL".to_owned(), self.releases_url()),
            // The Telegram stand-in: a channel test proves its message lands in
            // the thread of its event without a real bot (UI-041).
            ("OXPLOY_TELEGRAM_API_BASE".to_owned(), self.telegram_url()),
            // The Cloudflare API stand-in: a DNS provider and a tunnel made
            // through one are proven without a real account (UI-012).
            ("OXPLOY_DNS_API_BASE".to_owned(), self.cloudflare_url()),
            // The Hetzner API stand-in: a server ordered from the browser is
            // really provisioned over SSH on node B (UI-014).
            ("OXPLOY_HETZNER_API_BASE".to_owned(), self.hetzner_url()),
            // Fake AWS SES endpoint for transactional email e2e (P24).
            ("OXPLOY_SES_API_BASE".to_owned(), self.ses_url()),
            // Local agent interfaces the delivery connector check probes (EDG-008).
            ("OXPLOY_TAILSCALE_BIN".to_owned(), self.tailscale_fake_path().display().to_string()),
            ("OXPLOY_NGROK_API_BASE".to_owned(), self.ngrok_url()),
            ("OXPLOY_PG_BIN_DIR".to_owned(), self.pg_tools_dir().display().to_string()),
            ("OXPLOY_UPDATE_IMAGE_REPOSITORY".to_owned(), "ghcr.io/hmziqagent/oxploy".to_owned()),
            // A browser spec fake SMTP speaks plain (no STARTTLS): the panel is
            // opted in for the harness, as a deployment with a private relay would.
            ("OXPLOY_SMTP_ALLOW_PLAIN".to_owned(), "1".to_owned()),
            // The panel's own API, so scripted actions (P20.S02) can call back
            // into it. Action containers run on the DinD docker daemon, so
            // host.docker.internal resolves to the DinD container (not the
            // runner host where the panel process listens). Use the outer
            // bridge gateway IP instead: it is the runner host, reachable
            // from the DinD container and from inner DinD bridge containers
            // routed through it; the panel listens on 0.0.0.0 in e2e.
            (
                "OXPLOY_API_URL".to_owned(),
                format!(
                    "http://{}:{}",
                    self.host_gateway.as_deref().unwrap_or("host.docker.internal"),
                    self.api_port
                ),
            ),
            // Sandbox feature flags (P26): disabled by default; e2e can opt in.
            (
                "OXPLOY_SANDBOXES_ENABLED".to_owned(),
                if SANDBOXES_ENABLED_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed) {
                    "true".to_owned()
                } else {
                    std::env::var("OXPLOY_SANDBOXES_ENABLED").unwrap_or_else(|_| "false".to_owned())
                },
            ),
            // The panel is a process on this host, not a container on the
            // shared network: the proxy inside the throwaway host reaches
            // it at the host daemon's bridge gateway (the address its
            // registries are reached at too), which the panel binds (see
            // server_args), not by the oxploy-panel alias a
            // containerised panel answers to.
            (
                "OXPLOY_EDGE_FORWARD_AUTH_URL".to_owned(),
                format!(
                    "http://{}:{}/api/v1/edge/forward-auth",
                    self.host_gateway.as_deref().unwrap_or("host.docker.internal"),
                    self.api_port
                ),
            ),
            // The panel runs on the host in e2e, so it cannot resolve swarm
            // service DNS names. The cache origin fetch falls back to the
            // host-mapped traefik port (same address the e2e client uses).
            (
                "OXPLOY_EDGE_CACHE_ORIGIN_URL".to_owned(),
                format!("http://127.0.0.1:{}", self.traefik.map_or(80, |a| a.port())),
            ),
        ];
        if let Ok(v) = std::env::var("OXPLOY_FIRECRACKER_BIN") {
            env.push(("OXPLOY_FIRECRACKER_BIN".to_owned(), v));
        }
        if self.options.standalone {
            env.push(("OXPLOY_RUNTIME_TARGET".to_owned(), "standalone".to_owned()));
        }
        env
    }

    /// Whether this run deploys to the standalone Docker runtime rather
    /// than Swarm (OXPLOY_E2E_RUNTIME=standalone).
    #[must_use]
    pub fn is_standalone(&self) -> bool {
        self.options.standalone
    }

    pub(crate) async fn oxploy(&self, args: &[&str]) -> Result<std::process::Output, E2eError> {
        Ok(Command::new(&self.options.oxploy_bin)
            .args(args)
            .envs(self.product_env())
            .output()
            .await?)
    }

    /// A command running the `oxploy` binary under test, with the environment's variables plus `envs`. A scenario that drives the CLI against the panel it brought up (`cli_everyday`) uses this; `envs` carries its `HOME`, so a saved login lands in the scenario's work dir.
    pub(crate) fn product_command(&self, args: &[&str], envs: &[(&str, &str)]) -> Command {
        let mut command = Command::new(&self.options.oxploy_bin);
        command.args(args).envs(self.product_env()).envs(envs.iter().copied());
        command
    }

    /// Run the `oxploy` binary under test to completion and collect its output.
    pub(crate) async fn product_output(
        &self,
        args: &[&str],
        envs: &[(&str, &str)],
    ) -> Result<std::process::Output, Failure> {
        Ok(self.product_command(args, envs).output().await?)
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
        let proxy = self.options.proxy.clone();
        self.product_check(
            "setup works on a fresh host",
            &["setup", "--proxy", &proxy, "--data-dir", &data, "--database-url", &url],
        )
        .await?;
        let state = self.swarm_state().await?;
        if self.options.standalone {
            // A standalone target needs no Swarm: setup may still start
            // one for the proxy, but deploys must not depend on it.
            self.checks.is(
                "setup left a usable daemon for the standalone runtime",
                !state.is_empty(),
                || format!("swarm state read {state:?}"),
            );
            self.out.line("== Standalone runtime: deploys go to plain Docker containers");
        } else {
            self.checks.eq("setup started Swarm", state.as_str(), "active");
            let networks = self.network_count("oxploy-network").await?;
            self.checks.eq("setup created the shared network", &networks, &1);
        }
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
        let child = Command::new(&self.options.oxploy_bin)
            .args(self.server_args())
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

    /// What the server under test is started with. It listens where
    /// [`Options::bind`] says and nowhere else, and is still reached on
    /// loopback: that is where the runner talks to it, and what it takes for
    /// the public address of its admin UI.
    pub(crate) fn server_args(&self) -> Vec<String> {
        // Bound on every interface by default, not loopback: containers
        // inside the throwaway host reach the panel process at the
        // host-gateway name (the edge hook, P25), which loopback would
        // refuse. The runner still talks to it on loopback.
        let listen = self
            .options
            .bind
            .map_or_else(|| format!("0.0.0.0:{}", self.api_port), |addr| addr.to_string());
        let mut args = vec![
            "serve".to_owned(),
            "--bind".to_owned(),
            listen,
            "--data-dir".to_owned(),
            self.data_dir.display().to_string(),
            "--admin-url".to_owned(),
            // The panel's public URL by name, not number: links it builds
            // (invites, resets) and the WebAuthn RP origin (passkeys,
            // P14.S08) must match the origin browsers sign in at, and an
            // IP-literal RP ID is rejected (register/start 500). The server
            // binds loopback on this port either way.
            format!("http://localhost:{}", self.api_port),
        ];
        if let Some(admin_dir) = &self.options.admin_dir {
            args.extend(["--admin-dir".to_owned(), admin_dir.display().to_string()]);
        }
        args
    }

    /// Wait until the server answers its health check, and record whether it
    /// does. Thirty seconds, as the smoke script allowed.
    async fn wait_healthy(&mut self, label: &str) -> Result<(), Failure> {
        self.wait_healthy_for(label, 30).await
    }

    /// Like [`wait_healthy`](Self::wait_healthy) with an explicit round
    /// budget (one round is one probe, about a second). The restart path
    /// gets more: on a loaded test bed the panel legitimately takes
    /// longer than 30 s to answer again after a kill, and a healthy
    /// panel that is merely slow is not a failed restart (the soak's
    /// iteration 450, 2026-12-16). The check itself is unchanged: the
    /// health answer must still be `ok`.
    async fn wait_healthy_for(&mut self, label: &str, rounds: usize) -> Result<(), Failure> {
        self.wait_for(rounds, Duration::from_secs(1), || async {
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

    /// Ask the server under test to stop gracefully, as `SIGTERM` does: it
    /// stops claiming, lets the jobs it runs finish within its grace
    /// period, and leaves the rest queued. Waits up to [`SHUTDOWN`] for it
    /// to leave, then kills what is left. Returns whether it left on its
    /// own.
    pub async fn terminate_server(&mut self) -> bool {
        let Some(mut server) = self.server.take() else {
            return false;
        };
        if let Some(pid) = server.id() {
            let _ = std::process::Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
        if timeout(SHUTDOWN, server.wait()).await.is_ok() {
            return true;
        }
        let _ = server.kill().await;
        let _ = server.wait().await;
        false
    }

    /// Whether a process on this host currently has `needle` in its command
    /// line (`ps -eo args`). The server under test runs on this host, so a
    /// secret handed to a host process would show here.
    #[must_use]
    pub fn host_ps_contains(&self, needle: &str) -> bool {
        let Ok(output) = std::process::Command::new("ps").args(["-eo", "args"]).output() else {
            return false;
        };
        String::from_utf8_lossy(&output.stdout).contains(needle)
    }

    /// The first line of `ps -eo args` on this host carrying `needle`, with
    /// the needle itself masked: where a secret leaked, without repeating it.
    #[must_use]
    pub fn host_ps_line(&self, needle: &str) -> Option<String> {
        let output = std::process::Command::new("ps").args(["-eo", "args"]).output().ok()?;
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .find(|line| line.contains(needle))
            .map(|line| line.replace(needle, "***").chars().take(300).collect())
    }

    /// A path under the temp directory of this host, where the server under
    /// test (a child of the runner) leaves what a deploy made.
    #[must_use]
    pub fn temp_artifact(&self, prefix: &str, deployment_id: &str) -> PathBuf {
        std::env::temp_dir().join(format!("{prefix}{deployment_id}"))
    }

    /// Start a plain Docker registry inside the throwaway daemon, publishing
    /// a fixed loopback port there, and return that port. It lives inside
    /// because `docker login` asks the daemon to ping the registry, and the
    /// daemon's loopback is the throwaway host's: a registry on the runner
    /// host is connection-refused from there.
    ///
    /// # Errors
    ///
    /// When no port could be bound, the registry never comes up, or the
    /// throwaway daemon cannot be asked. The container is labelled with the
    /// run, so teardown removes it.
    pub async fn start_registry(&mut self) -> Result<u16, Failure> {
        let inner = self
            .inner()
            .ok_or_else(|| Failure::new("the throwaway Docker daemon never answered"))?
            .clone();
        // A port from the run id, so two runs rarely want the same one; a
        // taken port (a crashed run's registry) is passed over.
        let seed = self
            .run_id
            .bytes()
            .fold(0_usize, |acc, byte| acc.wrapping_mul(31).wrapping_add(usize::from(byte)));
        for offset in 0..16_usize {
            let port = 20_000_u16 + u16::try_from((seed + offset) % 128).unwrap_or(0);
            let started = crate::docker::start_fixed_port(
                &inner,
                &self.run_id,
                "registry",
                "registry:2",
                port,
                5000,
            )
            .await;
            let Ok(started) = started else { continue };
            // A started container is not yet a listening one: wait until it
            // reports running, then a moment more for its HTTP server.
            let mut up = false;
            for _ in 0..60 {
                let running = inner
                    .inspect_container(
                        &started.name,
                        None::<bollard::query_parameters::InspectContainerOptions>,
                    )
                    .await
                    .ok()
                    .and_then(|inspect| inspect.state)
                    .and_then(|state| state.running)
                    .unwrap_or(false);
                if running {
                    up = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            if up {
                tokio::time::sleep(Duration::from_secs(2)).await;
                self.out.line(format!("registry {} answers on {port}", started.name));
                return Ok(port);
            }
            self.out.line(format!("registry {} on {port} never came up", started.name));
        }
        Err(Failure::new("no port in the forwarded block could be bound for a registry"))
    }

    /// Start the server again after [`Env::kill_server`], on the same port,
    /// database and data directory, and record whether it comes back.
    ///
    /// # Errors
    ///
    /// When the server cannot be started.
    pub async fn restart_server(&mut self) -> Result<(), Failure> {
        self.spawn_server()?;
        self.wait_healthy_for("the server comes back after it was killed", 90).await
    }

    /// The setup token of this fresh panel, which `oxploy setup-token` prints
    /// once: the first administrator cannot be made without it (IAM-037).
    async fn setup_token(&self) -> Result<String, Failure> {
        let output =
            self.oxploy(&["setup-token"]).await.map_err(|error| Failure::new(error.to_string()))?;
        if !output.status.success() {
            return Err(Failure::new(format!(
                "setup-token: {}",
                self.redacted(&stderr_tail(&output.stderr))
            )));
        }
        // The token is the answer; any other line a command writes is not
        // part of it. Take the last non-empty line, as `setup-token` prints
        // the token alone on stdout.
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty())
            .unwrap_or_default()
            .to_owned())
    }

    async fn create_admin(&mut self) -> Result<(), Failure> {
        self.checks.section("Auth");
        let token = self.setup_token().await?;
        self.checks.is(
            "setup token is printed once by `oxploy setup-token`",
            !token.is_empty(),
            || "no token on stdout".to_owned(),
        );
        let anonymous = self.anonymous()?;
        let response =
            anonymous.admin_setup(&self.admin_email, &self.admin_password, "admin", &token).await?;
        self.checks.is("admin setup", response.code() == 200, || response.problem());
        self.admin_id = response
            .decode::<crate::api::AdminSetup>()
            .ok()
            .map(|setup| setup.user_id)
            .filter(|id| !id.is_empty());

        let admin = self
            .checks
            .need("login cookie", self.login(&self.admin_email, &self.admin_password).await)?;
        self.checks.pass("login sets a session cookie");
        self.admin = Some(admin);

        let code = anonymous.get("projects").await?.code();
        self.checks.eq("anonymous request is rejected", &code, &401);
        let code = anonymous.get("does-not-exist").await?.code();
        self.checks.eq("unknown API route is a 404", &code, &404);
        Ok(())
    }

    // ---- tear down ----

    /// Show why a scenario failed: the server log, then `docker service ps`
    /// for every service on the throwaway Docker host.
    pub async fn diagnostics(&mut self) {
        let log = self.work_dir.join("server.log");
        let server_tail = tail(&log, LOG_LINES);
        self.out.line(format!(
            "---- server log: the last {} of {} lines of {} ----",
            server_tail.len(),
            std::fs::read_to_string(&log).map_or(0, |text| text.lines().count()),
            log.display()
        ));
        for line in server_tail {
            self.out.line(line);
        }
        let panel_log = self.work_dir.join("panel-b.log");
        if panel_log.is_file() {
            let panel_tail = tail(&panel_log, LOG_LINES);
            self.out.line(format!(
                "---- second panel log: the last {} lines of {} ----",
                panel_tail.len(),
                panel_log.display()
            ));
            for line in panel_tail {
                self.out.line(line);
            }
        }
        self.out.line("---- docker service ps ----");
        match &self.inner {
            None => self.out.line("(the throwaway Docker daemon never answered)"),
            Some(docker) => match crate::docker::service_ps(docker).await {
                Ok(lines) if lines.is_empty() => self.out.line("(no services)"),
                Ok(lines) => self.lines(lines.iter().map(String::as_str)),
                Err(error) => self.out.line(format!("(docker service ps failed: {error})")),
            },
        }
        let Some(remote) = &self.remote else {
            return;
        };
        self.out.line("---- node B: docker service ps ----");
        match crate::docker::service_ps(&remote.docker).await {
            Ok(lines) if lines.is_empty() => self.out.line("(no services)"),
            Ok(lines) => self.lines(lines.iter().map(String::as_str)),
            Err(error) => self.out.line(format!("(docker service ps failed: {error})")),
        }
        let name = &remote.node.name;
        let Ok(host) = self.host() else {
            return;
        };
        self.out.line("---- node B: what its sshd said ----");
        let sshd_log =
            crate::docker::exec(host, name, &[], &["tail", "-n", &LOG_LINES.to_string(), SSHD_LOG])
                .await;
        match sshd_log {
            Ok(result) => self.lines(result.stdout.lines()),
            Err(error) => self.out.line(format!("(the sshd log could not be read: {error})")),
        }
        self.out.line("---- node B: its container log ----");
        match crate::docker::logs(host, name, LOG_LINES).await {
            Ok(text) => self.lines(text.lines()),
            Err(error) => self.out.line(format!("(the container log could not be read: {error})")),
        }
    }

    fn lines<'a>(&self, lines: impl IntoIterator<Item = &'a str>) {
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
        if let Some(mut child) = self.second_panel_child.take() {
            let _ = child.kill().await;
        }
        self.second_panel = None;
        if let Some(git) = self.git.take() {
            git.stop().await;
        }
        if let Some(fake) = self.github_fake.take() {
            fake.stop().await;
        }
        if let Some(sink) = self.sink.take() {
            sink.stop().await;
        }
        if let Some(releases) = self.releases.take() {
            releases.stop().await;
        }
        if let Some(telegram) = self.telegram.take() {
            telegram.stop().await;
        }
        if let Some(oidc) = self.oidc_fake.take() {
            oidc.stop().await;
        }
        if let Some(cloudflare) = self.cloudflare.take() {
            cloudflare.stop().await;
        }
        if let Some(ses) = self.ses_fake.take() {
            ses.stop().await;
        }
        if let Some(ngrok) = self.ngrok.take() {
            ngrok.stop().await;
        }
        if let Some(hetzner) = self.hetzner.take() {
            hetzner.stop().await;
        }
        match &self.host {
            None => self.out.line("== Teardown removed 0 container(s): no daemon was ever reached"),
            Some(docker) => {
                let (removed, networks, failures) =
                    crate::docker::remove_run(docker, &self.run_id).await;
                let names = removed.join(", ");
                let list = if names.is_empty() { String::new() } else { format!(": {names}") };
                self.out.line(format!(
                    "== Teardown removed {} container(s) and {} network(s){}",
                    removed.len(),
                    networks.len(),
                    list
                ));
                problems.extend(failures);
                let left = [
                    ("containers", crate::docker::leftovers(docker, &self.run_id).await),
                    ("networks", crate::docker::leftover_networks(docker, &self.run_id).await),
                ];
                for (what, leftover) in left {
                    match leftover {
                        Ok(leftover) if leftover.is_empty() => {}
                        Ok(leftover) => {
                            problems.push(format!("still on the daemon: {}", leftover.join(", ")));
                        }
                        Err(error) => {
                            problems.push(format!("could not look for leftover {what}: {error}"));
                        }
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

    #[test]
    fn runtime_selection_defaults_to_swarm_and_rejects_unknown_runtimes() {
        assert!(!standalone_runtime(None).unwrap());
        assert!(!standalone_runtime(Some("")).unwrap());
        assert!(!standalone_runtime(Some("swarm")).unwrap());
        assert!(standalone_runtime(Some("standalone")).unwrap());
        assert!(standalone_runtime(Some("kubernetes")).is_err());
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

    #[tokio::test]
    async fn a_second_node_that_was_never_started_cannot_be_asked() {
        let (out, _) = Out::buffer();
        let options = Options::stand_in();
        let env = Env::new(&options, out).unwrap();
        assert_eq!(env.remote_server(), None, "one node: no remote server was registered");
        let missing = "node B was not started; register the scenario with Scenario::two_nodes";
        assert_eq!(env.node(Node::B).unwrap_err().message, missing);
        assert_eq!(env.where_is("oxploy-app").await.unwrap_err().message, missing);
        // Node A is there as ever; its daemon only answers once the environment is up.
        assert!(env.node(Node::A).is_err());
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
    fn every_run_gets_an_admin_password_of_its_own() {
        // With OXPLOY_E2E_BIND the server under test listens where other machines reach it, and
        // whoever logs in as its admin deploys on the throwaway Docker host, which is privileged.
        // A password written in this repository would let any of them in.
        let make = |bind: Option<&str>| {
            let options =
                Options { bind: bind.and_then(|bind| bind.parse().ok()), ..Options::stand_in() };
            let (out, _) = Out::buffer();
            Env::new(&options, out).unwrap()
        };
        let bound = make(Some("0.0.0.0:20080"));
        let again = make(Some("0.0.0.0:20080"));
        let loopback = make(None);
        for (run, other) in [(&bound, &again), (&bound, &loopback), (&again, &loopback)] {
            assert_ne!(
                run.admin_password(),
                other.admin_password(),
                "two runs, bound at {:?} and {:?}, share a password",
                run.options.bind,
                other.options.bind
            );
        }

        for env in [&bound, &again, &loopback] {
            let password = env.admin_password();
            // The product takes 8 to 128 characters (`AdminSetupRequest`, in the `admin` router of
            // `oxploy-api`). Shorter than 32, a password could be guessed while the stack is up.
            let characters = password.chars().count();
            assert!((32..=128).contains(&characters), "{password} has {characters} characters");
            // The stack's ready line ends a field at a space, and so does the regex that reads it.
            assert!(!password.chars().any(char::is_whitespace), "{password} holds whitespace");
            // Made of nothing else the run says about itself: its id is in the stack's first line
            // and in the name of every container.
            assert!(!password.contains(env.run_id()), "{password} is made of the run's id");
        }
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
