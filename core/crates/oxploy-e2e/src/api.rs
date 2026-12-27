//! A small typed client for the `/api/v1` surface the scenarios use.
//!
//! Every method returns what the server answered; none of them decides whether
//! an answer is good. A scenario reads the status, or the typed body, and
//! records the check itself, as the smoke script did with `status` and `api`.

use std::collections::BTreeMap;
use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, COOKIE, SET_COOKIE};
use reqwest::{Client, Method, StatusCode, Url};
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::E2eError;

/// The session cookie the server sets. Its `__Host-` prefix keeps it on the one origin that set it.
pub const SESSION_COOKIE: &str = "__Host-oxploy_session";

/// How long an ordinary call may take. Deploying a database or restoring a backup takes longer.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Where an application's code comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// A published image.
    Docker,
    /// A Git repository, built on the host.
    Git,
}

/// What to do with an application.
#[derive(Debug, Clone, Copy)]
pub enum ApplicationAction {
    /// Deploy it for the first time.
    Deploy,
    /// Deploy it again, without downtime.
    Redeploy,
    /// Scale it to zero.
    Stop,
    /// Scale it back up.
    Start,
}

impl ApplicationAction {
    fn path(self) -> &'static str {
        match self {
            Self::Deploy => "deploy",
            Self::Redeploy => "redeploy",
            Self::Stop => "stop",
            Self::Start => "start",
        }
    }
}

/// What a deployment belongs to.
#[derive(Debug, Clone, Copy)]
pub enum DeploymentKind {
    /// An application.
    Application,
    /// A compose stack.
    Compose,
}

impl DeploymentKind {
    /// Its name in the API path: `application` or `compose`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Compose => "compose",
        }
    }
}

/// A managed database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatabaseKind {
    /// PostgreSQL.
    Postgres,
    /// Redis.
    Redis,
    /// MySQL.
    Mysql,
    /// MariaDB.
    Mariadb,
    /// MongoDB.
    Mongo,
    /// LibSQL.
    Libsql,
    /// KeyDB.
    Keydb,
    /// Dragonfly.
    Dragonfly,
    /// ClickHouse.
    Clickhouse,
    /// SQLite.
    Sqlite,
    /// Valkey.
    Valkey,
    /// PostGIS.
    Postgis,
    /// TimescaleDB.
    Timescaledb,
    /// RustFS.
    Rustfs,
    /// Cassandra.
    Cassandra,
    /// ScyllaDB.
    Scylladb,
}

impl DatabaseKind {
    /// Its name in the API path: `postgres`, `redis`, ...
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::Redis => "redis",
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
            Self::Mongo => "mongo",
            Self::Libsql => "libsql",
            Self::Keydb => "keydb",
            Self::Dragonfly => "dragonfly",
            Self::Clickhouse => "clickhouse",
            Self::Sqlite => "sqlite",
            Self::Valkey => "valkey",
            Self::Postgis => "postgis",
            Self::Timescaledb => "timescaledb",
            Self::Rustfs => "rustfs",
            Self::Cassandra => "cassandra",
            Self::Scylladb => "scylla",
        }
    }
}

/// `POST /applications`. Only the fields a scenario sets are sent.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CreateApplication {
    /// Service name; also the Docker service name with `oxploy-` in front.
    pub name: String,
    /// The project it belongs to.
    pub project_id: String,
    /// The server to deploy on, when it is not the local one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    /// How to build it, such as `dockerfile`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_type: Option<String>,
    /// Where its code comes from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_type: Option<Source>,
    /// The image to run, for a Docker source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docker_image: Option<String>,
    /// The server to build on, when it differs from the target server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_server_id: Option<String>,
    /// The registry a build on another server is delivered through.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registry_id: Option<String>,
}

/// `POST /applications/{id}/save-git-provider`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SaveGitProvider {
    /// The repository, over HTTP.
    pub custom_git_url: String,
    /// The branch to build.
    pub custom_git_branch: String,
    /// Where the Dockerfile is, relative to the repository root.
    pub custom_git_build_path: String,
}

/// `PATCH /applications/{id}`: only the fields a scenario sets are sent.
#[derive(Debug, Clone, Default, Serialize)]
pub struct UpdateApplication {
    /// CPU limit in cores, as the admin form takes it: `0.5`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_limit: Option<String>,
    /// Memory limit in megabytes, as the admin form takes it: `256`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_limit: Option<String>,
}

/// `POST /domains`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CreateDomain {
    /// The host name requests carry.
    pub host: String,
    /// Whether to serve TLS.
    pub https: bool,
    /// The proxy port to listen on.
    pub port: Option<i32>,
    /// `none`, `letsencrypt` or `custom`.
    pub certificate_type: String,
    /// The application the domain routes to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application_id: Option<String>,
    /// The compose stack the domain routes to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compose_id: Option<String>,
    /// The service inside that stack.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_name: Option<String>,
}

/// `POST /compose`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CreateCompose {
    /// Stack name.
    pub name: String,
    /// The project it belongs to.
    pub project_id: String,
    /// `raw` for compose text kept by Oxploy, `git` for a repository.
    pub compose_source_type: Option<String>,
    /// The server to deploy on, when it is not the local one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
}

/// `PATCH /compose/{id}`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct UpdateCompose {
    /// The compose file.
    pub compose_content: String,
}

/// `POST /{postgres|redis|mysql|mariadb|mongo|libsql}`. The fields a kind
/// does not use are left out.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CreateDatabase {
    /// Service name.
    pub name: String,
    /// Also the Docker service name with `oxploy-` in front, and the host name on the shared network.
    pub app_name: String,
    /// The database itself (Postgres, MySQL, MariaDB).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database_name: Option<String>,
    /// The application's user.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database_user: Option<String>,
    /// That user's password.
    pub database_password: String,
    /// The superuser's password (MySQL, MariaDB).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub database_root_password: Option<String>,
    /// The environment it belongs to.
    pub environment_id: String,
    /// The server to deploy on, when it is not the local one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    /// LibSQL: `primary` (what an image starts by default) or `replica`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sqld_node: Option<String>,
    /// LibSQL: the gRPC address of the primary a replica takes its data from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sqld_primary_url: Option<String>,
    /// LibSQL: the host port of the gRPC API, which listens on 5001 in the container.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_grpc_port: Option<i32>,
    /// LibSQL: the host port of the admin API, which listens on 5000 in the container.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_admin_port: Option<i32>,
    /// Whether the server speaks TLS (P07.S03).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enable_ssl: Option<bool>,
    /// What a client is told to ask of the connection: `require`, `verify-ca` or
    /// `verify-full` (P07.S03).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssl_mode: Option<String>,
    /// The engine's own configuration file (P07.S04).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<String>,
    /// `[{ "filename": ..., "content": ... }]` (P07.S04).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub init_scripts: Option<Value>,
    /// The image to run, when not the engine's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub docker_image: Option<String>,
}

/// `POST /destinations`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CreateDestination {
    /// Name.
    pub name: String,
    /// The store behind it: `bunny` for Bunny Storage (P08.S06).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Access key.
    pub access_key: String,
    /// Secret key.
    pub secret_access_key: String,
    /// Bucket.
    pub bucket: String,
    /// Region.
    pub region: String,
    /// The S3 endpoint.
    pub endpoint: String,
    /// The organization that owns it.
    pub organization_id: String,
}

/// `POST /backups`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct CreateBackup {
    /// `postgres`, `mysql`, ...
    pub service_type: String,
    /// The database to back up.
    pub service_id: String,
    /// The database inside the server.
    pub database: Option<String>,
    /// A cron expression.
    pub schedule: Option<String>,
    /// How many copies to keep.
    pub retention: Option<i32>,
    /// Where to store them.
    pub destination_id: Option<String>,
    /// Keep a continuous WAL archive beside the dumps (Postgres, P08.S05).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wal_archiving: Option<bool>,
    /// A second destination that gets a copy after the primary (P08.S04).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replica_destination_id: Option<String>,
    /// The service inside a compose stack a backup is of (P08.S10).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_name: Option<String>,
    /// CPU percentage the dump compression may use (P08.S03).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compression_cpu_percentage: Option<i32>,
    /// Store the panel's encryption key beside a web-server backup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_encryption_key: Option<bool>,
}

/// `POST /servers`.
#[derive(Debug, Clone, Serialize)]
pub struct CreateServer {
    /// Name.
    pub name: String,
    /// Address.
    pub ip_address: String,
    /// SSH port.
    pub port: Option<i32>,
    /// SSH user.
    pub username: String,
    /// The key the server reaches it with; the id `POST /ssh-keys` answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_key_id: Option<String>,
    /// The organization that owns it.
    pub organization_id: String,
    /// The jump server to tunnel SSH through, when this one sits behind it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jump_server_id: Option<String>,
}

/// `POST /ssh-keys/generate`: the server makes a key pair with `ssh-keygen`
/// and keeps the private half encrypted.
#[derive(Debug, Clone, Default, Serialize)]
pub struct GenerateSshKey {
    /// Name.
    pub name: String,
    /// The organization that owns it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
}

/// What `POST /ssh-keys` and `POST /ssh-keys/generate` answer about a key.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SshKey {
    /// Identifier.
    pub id: String,
    /// The public half, as it goes into `authorized_keys`.
    pub public_key: String,
}

/// One of the checks of a prerequisites report.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PrerequisiteCheck {
    /// Its name: `docker_version`, `swarm`, `directories`, ...
    pub name: String,
    /// Whether it passed.
    pub passed: bool,
    /// What the check saw.
    pub detail: String,
}

/// `GET /servers/{id}/prerequisites`: what the server found on a remote
/// node when it ran its checks there over SSH.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Prerequisites {
    /// `docker --version` on the node.
    pub docker_version: String,
    /// Whether Swarm runs there.
    pub swarm_active: bool,
    /// The checks, each with what it saw.
    pub checks: Vec<PrerequisiteCheck>,
}

/// An organization, as `GET /organizations` lists them.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Organization {
    /// Identifier.
    pub id: String,
    /// Name.
    pub name: String,
}

/// `POST /organizations`. It names the owner; the caller is not made a member.
#[derive(Debug, Clone, Serialize)]
pub struct CreateOrganization {
    /// Name.
    pub name: String,
    /// The user who owns it.
    pub owner_id: String,
}

/// `POST /admin/setup`: the first admin.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AdminSetup {
    /// The admin's user id.
    pub user_id: String,
    /// The admin's email.
    pub email: String,
    /// Whether the user is an admin.
    pub is_admin: bool,
}

/// `GET /health`.
#[derive(Debug, Default, Deserialize)]
pub struct Health {
    /// `ok` while the server is up.
    pub status: String,
}

/// An environment of a project, as `GET /projects/{id}/environments` lists them.
#[derive(Debug, Default, Deserialize)]
pub struct ProjectEnvironment {
    /// Identifier.
    pub id: String,
    /// Name.
    pub name: String,
}

/// A project.
#[derive(Debug, Default, Deserialize)]
pub struct Project {
    /// Identifier.
    pub id: String,
    /// The organization it belongs to.
    pub organization_id: String,
}

/// One page of a list.
#[derive(Debug, Default, Deserialize)]
pub struct Page<T> {
    /// The items.
    pub data: Vec<T>,
    /// How many there are in all.
    pub total: usize,
}

/// An application.
#[derive(Debug, Default, Deserialize)]
pub struct Application {
    /// Identifier.
    pub id: String,
    /// Name.
    pub name: String,
    /// The environment it belongs to.
    pub environment_id: String,
    /// Service name; also the Docker service name with `oxploy-` in front.
    pub app_name: Option<String>,
    /// CPU limit in cores, as it was saved.
    pub cpu_limit: Option<String>,
    /// Memory limit in megabytes, as it was saved.
    pub memory_limit: Option<String>,
}

/// `GET /applications/{id}/environment`.
#[derive(Debug, Default, Deserialize)]
pub struct Environment {
    /// The saved variables, one `KEY=value` per line.
    pub env: String,
}

/// One deployment.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Deployment {
    /// Identifier.
    #[serde(default, alias = "deploymentId", alias = "id")]
    pub deployment_id: Option<String>,
    /// `running`, `done`, `error`, `cancelled`, ...
    pub status: Option<String>,
    /// When it was created.
    pub created_at: String,
    /// Why it failed, when it did.
    #[serde(default)]
    pub error_message: Option<String>,
    /// The deployment this one is one part of, on a multi-server deploy.
    #[serde(default)]
    pub parent_deployment_id: Option<String>,
    /// This deployment's own status on each server it deployed to.
    #[serde(default)]
    pub servers: Vec<DeploymentPart>,
}

/// One server's part of a deployment (RUN-025).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DeploymentPart {
    /// The part's own deployment id.
    pub deployment_id: String,
    /// The server it ran on, when named.
    pub server_id: Option<String>,
    /// How the server is named in answers.
    pub server_name: String,
    /// Its status.
    pub status: Option<String>,
    /// Why it failed, when it did.
    #[serde(default)]
    pub error_message: Option<String>,
}

/// `GET /backups/{id}/files`.
#[derive(Debug, Default, Deserialize)]
pub struct BackupFiles {
    /// The files, at most 100 of them.
    pub files: Vec<Value>,
    /// How many there are in all.
    pub total: usize,
}

/// A body that is only `{ "id": ... }`.
#[derive(Debug, Default, Deserialize)]
pub struct Id {
    /// Identifier.
    pub id: String,
}

/// `POST /notifications/custom`.
#[derive(Debug, Default, Deserialize)]
pub struct Notification {
    /// Identifier.
    pub notification_id: String,
}

/// `GET /notifications/{id}`.
#[derive(Debug, Default, Deserialize)]
pub struct NotificationChannel {
    /// Whether application deploys are sent.
    pub app_deploy: bool,
}

/// `POST /organizations/{id}/invitations`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Invitation {
    /// Where the invited user accepts; its `token` is the invitation itself.
    pub invite_url: String,
}

/// One member of an organization, as `GET /organizations/{id}/members` lists them.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Member {
    /// The membership's identifier, which its permissions are under.
    pub id: String,
    /// The user it is.
    pub user_id: String,
    /// `owner`, `admin` or `member`.
    pub role: String,
    /// The user's email, when the server knows it.
    pub email: Option<String>,
}

/// One answer from the server: its status and its body.
#[derive(Debug, Clone)]
pub struct Response {
    /// The HTTP status.
    pub status: StatusCode,
    /// The body, as text.
    pub body: String,
    /// The `Set-Cookie` header, when the server set one.
    pub set_cookie: Option<String>,
}

impl Response {
    /// The status as a number.
    #[must_use]
    pub fn code(&self) -> u16 {
        self.status.as_u16()
    }

    /// The status and the body on one line, for a check that did not expect this answer.
    #[must_use]
    pub fn problem(&self) -> String {
        let body: String =
            self.body.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let body = body.chars().take(300).collect::<String>();
        format!("{} {body}", self.status)
    }

    /// The body as the type the scenario asked for.
    ///
    /// # Errors
    ///
    /// When the body is not that JSON.
    pub fn decode<T: DeserializeOwned>(&self) -> Result<T, E2eError> {
        Ok(serde_json::from_str(&self.body)?)
    }
}

/// Read the session token out of a `Set-Cookie` value.
#[must_use]
pub fn session_cookie(set_cookie: &str) -> Option<&str> {
    set_cookie
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(name, _)| *name == SESSION_COOKIE)
        .map(|(_, value)| value)
        .filter(|value| !value.is_empty())
}

/// The token of an invitation, out of the URL the server answers with:
/// `.../accept-invitation?token=<token>`. `None` when there is none.
#[must_use]
pub fn invitation_token(invite_url: &str) -> Option<&str> {
    let (_, query) = invite_url.split_once('?')?;
    query.split('&').find_map(|pair| pair.strip_prefix("token=")).filter(|token| !token.is_empty())
}

/// The deployment with the latest `created_at`, as the smoke script's `sorted(...)[-1]`.
#[must_use]
pub fn newest(deployments: &[Deployment]) -> Option<&Deployment> {
    deployments.iter().max_by_key(|deployment| deployment.created_at.as_str())
}

/// The smoke script's `j "d['id']"`: a request that fails leaves an empty
/// value behind, and the next check is the one that reports it.
pub trait OrEmpty {
    /// The value, or its default.
    type Output;
    /// The value, or its default when the request failed.
    fn or_empty(self) -> Self::Output;
}

impl<T: Default> OrEmpty for Result<T, E2eError> {
    type Output = T;

    fn or_empty(self) -> T {
        self.unwrap_or_default()
    }
}

/// A logged-in or anonymous client of one server.
#[derive(Debug, Clone)]
pub struct ApiClient {
    http: Client,
    base: Url,
    cookie: Option<String>,
}

impl ApiClient {
    /// A client that is not logged in. `base` is the API's root, such as `http://127.0.0.1:3000/api/v1/`.
    pub fn anonymous(base: &str) -> Result<Self, E2eError> {
        Ok(Self { http: Client::builder().build()?, base: Url::parse(base)?, cookie: None })
    }

    /// Log in and return a client that sends the session cookie from now on.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or answers without a session cookie.
    pub async fn login(base: &str, email: &str, password: &str) -> Result<Self, E2eError> {
        let anonymous = Self::anonymous(base)?;
        let response = anonymous
            .change(Method::POST, "auth/login", json!({ "email": email, "password": password }))
            .await?;
        let cookie = response.set_cookie.as_deref().and_then(session_cookie);
        match (response.status.is_success(), cookie) {
            (true, Some(cookie)) => Ok(Self {
                http: anonymous.http,
                base: anonymous.base,
                cookie: Some(cookie.to_owned()),
            }),
            _ => Err(E2eError::Other(format!(
                "login as {email} answered {} without a session cookie",
                response.status
            ))),
        }
    }

    /// Send one request. `path` is relative to the API root, and `body` is
    /// JSON text.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
        timeout: Duration,
    ) -> Result<Response, E2eError> {
        self.send_with_headers(method, path, body, timeout, &[]).await
    }

    /// Send one request with extra headers (a step-up grant, a bearer key).
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn send_with_headers(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
        timeout: Duration,
        headers: &[(&str, &str)],
    ) -> Result<Response, E2eError> {
        let url =
            self.base.join(path).map_err(|error| E2eError::Other(format!("{path}: {error}")))?;
        let mut request = self.http.request(method, url).timeout(timeout);
        if let Some(cookie) = &self.cookie {
            request = request.header(COOKIE, format!("{SESSION_COOKIE}={cookie}"));
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        if let Some(body) = body {
            request = request.header(CONTENT_TYPE, "application/json").body(body);
        }
        let response = request.send().await?;
        let status = response.status();
        let set_cookie = response
            .headers()
            .get(SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = response.text().await?;
        Ok(Response { status, body, set_cookie })
    }

    /// Send one request with raw bytes and an explicit content type.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn send_bytes_with_headers(
        &self,
        method: Method,
        path: &str,
        body: Vec<u8>,
        content_type: &str,
        timeout: Duration,
        headers: &[(&str, &str)],
    ) -> Result<Response, E2eError> {
        let url =
            self.base.join(path).map_err(|error| E2eError::Other(format!("{path}: {error}")))?;
        let mut request = self.http.request(method, url).timeout(timeout);
        if let Some(cookie) = &self.cookie {
            request = request.header(COOKIE, format!("{SESSION_COOKIE}={cookie}"));
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request = request.header(CONTENT_TYPE, content_type).body(body);
        let response = request.send().await?;
        let status = response.status();
        let set_cookie = response
            .headers()
            .get(SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = response.text().await?;
        Ok(Response { status, body, set_cookie })
    }

    /// The `Cookie` header this client sends, for a WebSocket handshake the
    /// session cookie authenticates the same way a request does.
    #[must_use]
    pub fn cookie_header(&self) -> Option<String> {
        self.cookie.as_ref().map(|cookie| format!("{SESSION_COOKIE}={cookie}"))
    }

    /// The WebSocket URL for `path` at the server root (the `/ws/...` routes
    /// live beside `/api/v1`, not under it), on this client's origin.
    ///
    /// # Errors
    ///
    /// When the origin cannot be turned into a WebSocket URL.
    pub fn ws_url(&self, path: &str) -> Result<String, E2eError> {
        let mut url = self.base.clone();
        url.set_scheme(if url.scheme() == "https" { "wss" } else { "ws" })
            .map_err(|()| E2eError::Other("the API origin has no host".to_owned()))?;
        let (route, query) =
            path.split_once('?').map_or((path, None), |(route, query)| (route, Some(query)));
        url.set_path(route.trim_start_matches('/'));
        url.set_query(query);
        Ok(url.to_string())
    }

    /// `GET path`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn get(&self, path: &str) -> Result<Response, E2eError> {
        self.send(Method::GET, path, None, DEFAULT_TIMEOUT).await
    }

    /// `GET path` at the root of the server, not under the API's: the
    /// Prometheus scrape at `/metrics` (P12.S03). The session cookie
    /// travels as it does on every other request.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn get_root(&self, path: &str) -> Result<Response, E2eError> {
        let url =
            self.base.join(path).map_err(|error| E2eError::Other(format!("{path}: {error}")))?;
        let mut request = self.http.request(Method::GET, url).timeout(DEFAULT_TIMEOUT);
        if let Some(cookie) = &self.cookie {
            request = request.header(COOKIE, format!("{SESSION_COOKIE}={cookie}"));
        }
        let response = request.send().await?;
        let status = response.status();
        let set_cookie = response
            .headers()
            .get(SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = response.text().await?;
        Ok(Response { status, body, set_cookie })
    }

    /// `POST path` with a JSON body, to read a status the typed methods decode away.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn post(&self, path: &str, body: Value) -> Result<Response, E2eError> {
        self.send(Method::POST, path, Some(body.to_string()), DEFAULT_TIMEOUT).await
    }

    /// `POST path` with a JSON body, answered with the raw bytes: an export
    /// archive is binary, and [`Response`] would read it as lossy text.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn post_bytes(&self, path: &str, body: Value) -> Result<Vec<u8>, E2eError> {
        self.post_bytes_timeout(path, body, DEFAULT_TIMEOUT).await
    }

    /// [`ApiClient::post_bytes`] with a timeout of the caller's own.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn post_bytes_timeout(
        &self,
        path: &str,
        body: Value,
        timeout: Duration,
    ) -> Result<Vec<u8>, E2eError> {
        let url =
            self.base.join(path).map_err(|error| E2eError::Other(format!("{path}: {error}")))?;
        let mut request = self.http.request(Method::POST, url).timeout(timeout);
        if let Some(cookie) = &self.cookie {
            request = request.header(COOKIE, format!("{SESSION_COOKIE}={cookie}"));
        }
        let response =
            request.header(CONTENT_TYPE, "application/json").body(body.to_string()).send().await?;
        let status = response.status();
        let bytes = response.bytes().await?.to_vec();
        if status.is_success() {
            Ok(bytes)
        } else {
            Err(E2eError::Other(format!(
                "{path} answered {status}: {}",
                String::from_utf8_lossy(&bytes)
            )))
        }
    }

    /// `POST path` with one file field, the way the zip upload route takes
    /// it: the body is assembled here, byte for byte, so no multipart
    /// feature has to be enabled for one route.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn post_multipart_file(
        &self,
        path: &str,
        filename: &str,
        bytes: &[u8],
    ) -> Result<Response, E2eError> {
        let boundary = format!("----oxploy-e2e-{}", ulid::Ulid::new());
        let mut body = Vec::new();
        body.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: application/zip\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let url =
            self.base.join(path).map_err(|error| E2eError::Other(format!("{path}: {error}")))?;
        let mut request = self
            .http
            .request(Method::POST, url)
            .timeout(DEFAULT_TIMEOUT)
            .header(CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
            .body(body);
        if let Some(cookie) = &self.cookie {
            request = request.header(COOKIE, format!("{SESSION_COOKIE}={cookie}"));
        }
        let response = request.send().await?;
        let status = response.status();
        let set_cookie = response
            .headers()
            .get(SET_COOKIE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = response.text().await?;
        Ok(Response { status, body, set_cookie })
    }

    /// `PUT path` with a JSON body.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn put(&self, path: &str, body: Value) -> Result<Response, E2eError> {
        self.send(Method::PUT, path, Some(body.to_string()), DEFAULT_TIMEOUT).await
    }

    /// `DELETE path`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn delete(&self, path: &str) -> Result<Response, E2eError> {
        self.send(Method::DELETE, path, None, DEFAULT_TIMEOUT).await
    }

    /// `DELETE path` with one extra header (the step-up grant, P14.S11).
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn delete_with_header(
        &self,
        path: &str,
        name: &str,
        value: &str,
    ) -> Result<Response, E2eError> {
        self.send_with_headers(Method::DELETE, path, None, DEFAULT_TIMEOUT, &[(name, value)]).await
    }

    async fn change(
        &self,
        method: Method,
        path: &str,
        body: impl Serialize,
    ) -> Result<Response, E2eError> {
        self.send(method, path, Some(serde_json::to_string(&body)?), DEFAULT_TIMEOUT).await
    }

    async fn change_slow(
        &self,
        method: Method,
        path: &str,
        body: impl Serialize,
        timeout: Duration,
    ) -> Result<Response, E2eError> {
        self.send(method, path, Some(serde_json::to_string(&body)?), timeout).await
    }

    async fn get_decoded<T: DeserializeOwned>(&self, path: &str) -> Result<T, E2eError> {
        self.get(path).await?.decode()
    }

    async fn change_decoded<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: impl Serialize,
    ) -> Result<T, E2eError> {
        self.change(method, path, body).await?.decode()
    }

    /// `GET /health`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the health document.
    pub async fn health(&self) -> Result<Health, E2eError> {
        self.get_decoded("health").await
    }

    /// `POST /admin/setup`: the first admin, on a server that has none.
    ///
    /// `setup_token` is the one the fresh panel printed once (IAM-037).
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn admin_setup(
        &self,
        email: &str,
        password: &str,
        name: &str,
        setup_token: &str,
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            "admin/setup",
            json!({ "email": email, "password": password, "name": name, "setup_token": setup_token }),
        )
        .await
    }

    /// `POST /projects`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the project.
    pub async fn create_project(&self, name: &str) -> Result<Project, E2eError> {
        self.change_decoded(Method::POST, "projects", json!({ "name": name })).await
    }

    /// `GET /projects`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer a page.
    pub async fn list_projects(&self) -> Result<Page<Project>, E2eError> {
        self.get_decoded("projects").await
    }

    /// `GET /projects/{id}/environments`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer a page.
    pub async fn environments(&self, project: &str) -> Result<Page<ProjectEnvironment>, E2eError> {
        self.get_decoded(&format!("projects/{project}/environments")).await
    }

    /// `POST /applications`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the application.
    pub async fn create_application(
        &self,
        application: &CreateApplication,
    ) -> Result<Application, E2eError> {
        self.change_decoded(Method::POST, "applications", &application).await
    }

    /// `GET /applications/{id}`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the application.
    pub async fn get_application(&self, id: &str) -> Result<Application, E2eError> {
        self.get_decoded(&format!("applications/{id}")).await
    }

    /// `PATCH /applications/{id}` with a body of the scenario's own, to send a field the API does not have.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn patch_application_raw(
        &self,
        id: &str,
        patch: Value,
    ) -> Result<Response, E2eError> {
        self.change(Method::PATCH, &format!("applications/{id}"), patch).await
    }

    /// `PATCH /applications/{id}`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the application.
    pub async fn patch_application(
        &self,
        id: &str,
        update: &UpdateApplication,
    ) -> Result<Application, E2eError> {
        self.change_decoded(Method::PATCH, &format!("applications/{id}"), update).await
    }

    /// `POST /applications/{id}/save-environment`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn save_environment(
        &self,
        id: &str,
        variables: BTreeMap<String, String>,
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            &format!("applications/{id}/save-environment"),
            json!({ "env_vars": variables }),
        )
        .await
    }

    /// `GET /applications/{id}/environment`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the variables.
    pub async fn environment(&self, id: &str) -> Result<Environment, E2eError> {
        self.get_decoded(&format!("applications/{id}/environment")).await
    }

    /// `POST /applications/{id}/save-git-provider`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn save_git_provider(
        &self,
        id: &str,
        provider: &SaveGitProvider,
    ) -> Result<Response, E2eError> {
        self.change(Method::POST, &format!("applications/{id}/save-git-provider"), &provider).await
    }

    /// `POST /applications/{id}/{deploy|redeploy|stop|start}`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn application(
        &self,
        id: &str,
        action: ApplicationAction,
    ) -> Result<Response, E2eError> {
        self.change(Method::POST, &format!("applications/{id}/{}", action.path()), json!({})).await
    }

    /// `DELETE /applications/{id}`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn delete_application(&self, id: &str) -> Result<Response, E2eError> {
        self.send(Method::DELETE, &format!("applications/{id}"), None, DEFAULT_TIMEOUT).await
    }

    /// `GET /deployments/{application|compose}/{id}`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer a list.
    pub async fn deployments(
        &self,
        kind: DeploymentKind,
        id: &str,
    ) -> Result<Vec<Deployment>, E2eError> {
        self.get_decoded(&format!("deployments/{}/{}", kind.as_str(), id)).await
    }

    /// `POST /domains`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn create_domain(&self, domain: &CreateDomain) -> Result<Response, E2eError> {
        self.change(Method::POST, "domains", &domain).await
    }

    /// `POST /compose`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the stack.
    pub async fn create_compose(&self, compose: &CreateCompose) -> Result<Id, E2eError> {
        self.change_decoded(Method::POST, "compose", &compose).await
    }

    /// `PATCH /compose/{id}`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn update_compose(
        &self,
        id: &str,
        update: &UpdateCompose,
    ) -> Result<Response, E2eError> {
        self.change(Method::PATCH, &format!("compose/{id}"), &update).await
    }

    /// `POST /compose/{id}/deploy`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn deploy_compose(&self, id: &str) -> Result<Response, E2eError> {
        self.change(Method::POST, &format!("compose/{id}/deploy"), json!({})).await
    }

    /// `POST /{kind}`: create a managed database.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the database.
    pub async fn create_database(
        &self,
        kind: DatabaseKind,
        request: &CreateDatabase,
    ) -> Result<Id, E2eError> {
        self.change_decoded(Method::POST, kind.as_str(), &request).await
    }

    /// `POST /{kind}/{id}/deploy`. A database pulls an image, so this may take minutes.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn deploy_database(
        &self,
        kind: DatabaseKind,
        id: &str,
        timeout: Duration,
    ) -> Result<Response, E2eError> {
        self.change_slow(
            Method::POST,
            &format!("{}/{id}/deploy", kind.as_str()),
            json!({}),
            timeout,
        )
        .await
    }

    /// `POST /postgres/{id}/rebuild`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn rebuild_postgres(
        &self,
        id: &str,
        timeout: Duration,
    ) -> Result<Response, E2eError> {
        self.change_slow(Method::POST, &format!("postgres/{id}/rebuild"), json!({}), timeout).await
    }

    /// `POST /{kind}/{id}/rebuild`. A database pulls an image, so this may take minutes.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn rebuild_database(
        &self,
        kind: DatabaseKind,
        id: &str,
        timeout: Duration,
    ) -> Result<Response, E2eError> {
        self.change_slow(
            Method::POST,
            &format!("{}/{id}/rebuild", kind.as_str()),
            json!({}),
            timeout,
        )
        .await
    }

    /// `POST /{kind}/{id}/change-password`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn change_database_password(
        &self,
        kind: DatabaseKind,
        id: &str,
        new_password: &str,
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            &format!("{}/{id}/change-password", kind.as_str()),
            json!({ "new_password": new_password }),
        )
        .await
    }

    /// `DELETE /{kind}/{id}`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn delete_database(
        &self,
        kind: DatabaseKind,
        id: &str,
    ) -> Result<Response, E2eError> {
        self.send(Method::DELETE, &format!("{}/{id}", kind.as_str()), None, DEFAULT_TIMEOUT).await
    }

    /// `GET /{kind}/{id}`: the database's `application_status`, in the server's words.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time, or its answer has no such field.
    pub async fn database_status(&self, kind: DatabaseKind, id: &str) -> Result<String, E2eError> {
        let answer = self.get(&format!("{}/{id}", kind.as_str())).await?;
        answer
            .decode::<Value>()?
            .get("application_status")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| {
                E2eError::Other(format!("the answer {} has no application_status", answer.status))
            })
    }

    /// `POST /redis/{id}/change-password`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn change_redis_password(
        &self,
        id: &str,
        new_password: &str,
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            &format!("redis/{id}/change-password"),
            json!({ "new_password": new_password }),
        )
        .await
    }

    /// `POST /{kind}/{id}/save-environment` with an extra environment text.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn save_database_environment(
        &self,
        kind: DatabaseKind,
        id: &str,
        env: &str,
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            &format!("{}/{id}/save-environment", kind.as_str()),
            json!({ "env": env }),
        )
        .await
    }

    /// `POST /{kind}/{id}/update` with a JSON body a scenario builds itself.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn update_database(
        &self,
        kind: DatabaseKind,
        id: &str,
        body: Value,
    ) -> Result<Response, E2eError> {
        self.change(Method::POST, &format!("{}/{id}/update", kind.as_str()), body).await
    }

    /// `POST /{kind}/{id}/flush`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn flush_database(
        &self,
        kind: DatabaseKind,
        id: &str,
        confirm_flush: bool,
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            &format!("{}/{id}/flush", kind.as_str()),
            json!({ "confirm_flush": confirm_flush }),
        )
        .await
    }

    /// `POST /{kind}/{id}/save-connection`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn save_database_connection(
        &self,
        kind: DatabaseKind,
        id: &str,
        external_port: i32,
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            &format!("{}/{id}/save-connection", kind.as_str()),
            json!({ "external_port": external_port }),
        )
        .await
    }

    /// `GET /{kind}/{id}/connection`, as JSON.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time, or does not answer JSON.
    pub async fn database_connection(
        &self,
        kind: DatabaseKind,
        id: &str,
    ) -> Result<Value, E2eError> {
        self.get_decoded(&format!("{}/{id}/connection", kind.as_str())).await
    }

    /// `GET /{kind}/{id}/ca`: the CA certificate, as the PEM text it is.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn database_ca(&self, kind: DatabaseKind, id: &str) -> Result<Response, E2eError> {
        self.get(&format!("{}/{id}/ca", kind.as_str())).await
    }

    /// `POST /{kind}/{id}/import`: a dump uploaded as `multipart/form-data`.
    ///
    /// The dump travels in a field named `file`, and `overwrite` says whether it may replace
    /// what the database holds (P07.S05).
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn import_database(
        &self,
        kind: DatabaseKind,
        id: &str,
        dump: &[u8],
        overwrite: bool,
    ) -> Result<Response, E2eError> {
        self.import_at(&format!("{}/{id}/import", kind.as_str()), dump, overwrite).await
    }

    /// `POST /{kind}/{id}/databases/{database}/import`: a dump into one logical database
    /// (P07.S07), as [`Self::import_database`] does into the database of the row.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn import_database_logical(
        &self,
        kind: DatabaseKind,
        id: &str,
        database: &str,
        dump: &[u8],
        overwrite: bool,
    ) -> Result<Response, E2eError> {
        self.import_at(
            &format!("{}/{id}/databases/{database}/import", kind.as_str()),
            dump,
            overwrite,
        )
        .await
    }

    /// One multipart import POST to `path`.
    async fn import_at(
        &self,
        path: &str,
        dump: &[u8],
        overwrite: bool,
    ) -> Result<Response, E2eError> {
        let boundary = "----OxployE2eBoundary7MA4YWxkTrZu0gW";
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; \
                 filename=\"dump\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(dump);
        body.extend_from_slice(
            format!(
                "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"overwrite\"\r\n\r\n{}\r\n--{boundary}--\r\n",
                if overwrite { "true" } else { "false" }
            )
            .as_bytes(),
        );
        let url =
            self.base.join(path).map_err(|error| E2eError::Other(format!("{path}: {error}")))?;
        let mut request = self
            .http
            .post(url)
            .timeout(DEFAULT_TIMEOUT)
            .header(CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
            .body(body);
        if let Some(cookie) = &self.cookie {
            request = request.header(COOKIE, format!("{SESSION_COOKIE}={cookie}"));
        }
        let response = request.send().await?;
        let status = response.status();
        let set_cookie = response
            .headers()
            .get("set-cookie")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let body = response.text().await?;
        Ok(Response { status, body, set_cookie })
    }

    /// `GET /tasks/{id}`: the status of one queued job (`queued`, `done`, ...).
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time, or its answer has no `status`.
    pub async fn task_status(&self, id: &str) -> Result<String, E2eError> {
        let answer: Value = self.get_decoded(&format!("tasks/{id}")).await?;
        answer
            .get("status")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| E2eError::Other("the task answer has no status".to_owned()))
    }

    /// `POST /tasks/{id}/cancel`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn cancel_task(&self, id: &str) -> Result<Response, E2eError> {
        self.change(Method::POST, &format!("tasks/{id}/cancel"), json!({})).await
    }

    /// `POST /{kind}/{id}/databases`: make one logical database (P07.S07).
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn create_logical_database(
        &self,
        kind: DatabaseKind,
        id: &str,
        name: &str,
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            &format!("{}/{id}/databases", kind.as_str()),
            json!({ "name": name }),
        )
        .await
    }

    /// `GET /{kind}/{id}/databases`: the logical databases of the server.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn list_logical_databases(
        &self,
        kind: DatabaseKind,
        id: &str,
    ) -> Result<Response, E2eError> {
        self.get(&format!("{}/{id}/databases", kind.as_str())).await
    }

    /// `POST /{kind}/{id}/databases/{name}/drop`: drop a logical database (P07.S07).
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn drop_logical_database(
        &self,
        kind: DatabaseKind,
        id: &str,
        name: &str,
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            &format!("{}/{id}/databases/{name}/drop", kind.as_str()),
            json!({ "confirm_drop": true }),
        )
        .await
    }

    /// `POST /{kind}/{id}/users`: make a user, let into `database` when it is named (P07.S07).
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn create_database_user(
        &self,
        kind: DatabaseKind,
        id: &str,
        username: &str,
        password: &str,
        database: Option<&str>,
        privileges: &[&str],
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            &format!("{}/{id}/users", kind.as_str()),
            json!({
                "username": username,
                "password": password,
                "database": database,
                "privileges": privileges,
            }),
        )
        .await
    }

    /// `POST /{kind}/{id}/users/{username}/drop`: drop a user (P07.S07).
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn drop_database_user(
        &self,
        kind: DatabaseKind,
        id: &str,
        username: &str,
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            &format!("{}/{id}/users/{username}/drop", kind.as_str()),
            json!({ "confirm_drop": true }),
        )
        .await
    }

    /// `GET /{kind}/{id}/query-stats` (P07.S07).
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn database_query_stats(
        &self,
        kind: DatabaseKind,
        id: &str,
    ) -> Result<Response, E2eError> {
        self.get(&format!("{}/{id}/query-stats", kind.as_str())).await
    }
    /// `POST /destinations`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the destination.
    pub async fn create_destination(
        &self,
        destination: &CreateDestination,
    ) -> Result<Id, E2eError> {
        self.change_decoded(Method::POST, "destinations", &destination).await
    }

    /// `POST /destinations/{id}/test`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn test_destination(&self, id: &str) -> Result<Response, E2eError> {
        self.change(Method::POST, &format!("destinations/{id}/test"), json!({})).await
    }

    /// `POST /backups`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the backup.
    pub async fn create_backup(&self, backup: &CreateBackup) -> Result<Id, E2eError> {
        self.change_decoded(Method::POST, "backups", &backup).await
    }

    /// `POST /backups/{id}/manual/postgres`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn run_postgres_backup(
        &self,
        id: &str,
        timeout: Duration,
    ) -> Result<Response, E2eError> {
        self.change_slow(Method::POST, &format!("backups/{id}/manual/postgres"), json!({}), timeout)
            .await
    }

    /// `GET /backups/{id}/files`: the files of one backup.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the file list.
    pub async fn backup_files(&self, id: &str) -> Result<BackupFiles, E2eError> {
        self.get_decoded(&format!("backups/{id}/files")).await
    }

    /// `POST /backups/{id}/restore`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn restore_backup(&self, id: &str, timeout: Duration) -> Result<Response, E2eError> {
        self.change_slow(Method::POST, &format!("backups/{id}/restore"), json!({}), timeout).await
    }

    /// `POST /notifications/custom`: a webhook channel.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the channel.
    pub async fn create_custom_notification(
        &self,
        name: &str,
        endpoint: &str,
    ) -> Result<Notification, E2eError> {
        self.change_decoded(
            Method::POST,
            "notifications/custom",
            json!({ "name": name, "endpoint": endpoint }),
        )
        .await
    }

    /// `GET /notifications/{id}`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the channel.
    pub async fn get_notification(&self, id: &str) -> Result<NotificationChannel, E2eError> {
        self.get_decoded(&format!("notifications/{id}")).await
    }

    /// `POST /notifications/{id}/test`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn test_notification(&self, id: &str) -> Result<Response, E2eError> {
        self.change(Method::POST, &format!("notifications/{id}/test"), json!({})).await
    }

    /// `POST /users`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn create_user(&self, email: &str, password: &str) -> Result<Response, E2eError> {
        self.change(Method::POST, "users", json!({ "email": email, "password": password })).await
    }

    /// `POST /servers`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the server.
    pub async fn create_server(&self, server: &CreateServer) -> Result<Id, E2eError> {
        self.change_decoded(Method::POST, "servers", &server).await
    }

    /// `POST path` with a typed body. The answer keeps its status and its
    /// body, which the methods that decode lose: for a request whose refusal
    /// has to be reported as the server worded it.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn post_typed<T: Serialize + Sync>(
        &self,
        path: &str,
        body: &T,
    ) -> Result<Response, E2eError> {
        self.change(Method::POST, path, body).await
    }

    /// `POST /servers/{id}/test`: whether the server's SSH port takes a
    /// TCP connection.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn test_server(&self, id: &str) -> Result<Response, E2eError> {
        self.change(Method::POST, &format!("servers/{id}/test"), json!({})).await
    }

    /// `POST /servers/{id}/validate`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn validate_server(&self, id: &str) -> Result<Response, E2eError> {
        self.change(Method::POST, &format!("servers/{id}/validate"), json!({})).await
    }

    /// `GET /organizations`: every organization, the first page.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer a page.
    pub async fn organizations(&self) -> Result<Page<Organization>, E2eError> {
        self.get_decoded("organizations").await
    }

    /// `PATCH path` with a JSON body, to change something no typed method covers.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn patch(&self, path: &str, body: Value) -> Result<Response, E2eError> {
        self.send(Method::PATCH, path, Some(body.to_string()), DEFAULT_TIMEOUT).await
    }

    /// `GET /organizations/{id}/members`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer a list.
    pub async fn members(&self, organization_id: &str) -> Result<Vec<Member>, E2eError> {
        self.get_decoded(&format!("organizations/{organization_id}/members")).await
    }

    /// `POST /organizations/{id}/invitations`: ask `email` to join as `role`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer the invitation.
    pub async fn invite(
        &self,
        organization_id: &str,
        email: &str,
        role: &str,
    ) -> Result<Invitation, E2eError> {
        self.change_decoded(
            Method::POST,
            &format!("organizations/{organization_id}/invitations"),
            json!({ "email": email, "role": role }),
        )
        .await
    }

    /// `POST /auth/accept-invitation`: the invited user joins the organization.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn accept_invitation(&self, token: &str, email: &str) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            "auth/accept-invitation",
            json!({ "token": token, "email": email }),
        )
        .await
    }

    /// `PATCH /organizations/{id}/members/{member_id}/permissions`, so the
    /// member may touch these projects and no others.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn restrict_member_to_projects(
        &self,
        organization_id: &str,
        member_id: &str,
        projects: &[String],
    ) -> Result<Response, E2eError> {
        self.patch(
            &format!("organizations/{organization_id}/members/{member_id}/permissions"),
            json!({ "accessed_projects": projects }),
        )
        .await
    }

    /// `GET /settings/openapi`: the OpenAPI document.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer JSON.
    pub async fn openapi(&self) -> Result<Value, E2eError> {
        self.get_decoded("settings/openapi").await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::body::Body;
    use axum::extract::Request;
    use axum::http::HeaderValue;
    use axum::response::Response;
    use axum::routing::any;
    use std::collections::VecDeque;
    use std::sync::Arc;
    use tokio::net::TcpListener;
    use tokio::sync::Mutex as AsyncMutex;

    /// What the stand-in API received.
    #[derive(Debug, Clone)]
    struct Seen {
        method: String,
        path: String,
        cookie: Option<String>,
        content_type: Option<String>,
        body: String,
    }

    /// One scripted answer: the status, a `Set-Cookie` value, and the body.
    type Answer = (StatusCode, Option<&'static str>, &'static str);

    type Script = Arc<AsyncMutex<VecDeque<Answer>>>;

    async fn answer(
        request: Request,
        script: Script,
        seen: Arc<AsyncMutex<Vec<Seen>>>,
    ) -> Response {
        let (parts, body) = request.into_parts();
        let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
        seen.lock().await.push(Seen {
            method: parts.method.to_string(),
            path: parts.uri.path().to_string(),
            cookie: parts
                .headers
                .get(COOKIE)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
            content_type: parts
                .headers
                .get(CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned),
            body: String::from_utf8_lossy(&body).to_string(),
        });
        let (status, set_cookie, body) =
            script.lock().await.pop_front().unwrap_or((StatusCode::NOT_FOUND, None, "{}"));
        let mut response = Response::builder()
            .status(status)
            .header(CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap();
        if let Some(set_cookie) = set_cookie {
            response.headers_mut().insert(SET_COOKIE, HeaderValue::from_str(set_cookie).unwrap());
        }
        response
    }

    /// A stand-in for the real API on a loopback port. It records every request
    /// and answers in the order scripted.
    async fn fake_api(answers: Vec<Answer>) -> (String, Arc<AsyncMutex<Vec<Seen>>>) {
        let script = Arc::new(AsyncMutex::new(VecDeque::from(answers)));
        let seen = Arc::new(AsyncMutex::new(Vec::new()));
        let router = Router::new().fallback(any({
            let script = script.clone();
            let seen = seen.clone();
            move |request: Request| {
                let script = script.clone();
                let seen = seen.clone();
                async move { answer(request, script, seen).await }
            }
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/api/v1/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        (base, seen)
    }

    const OK_COOKIE: Answer = (
        StatusCode::OK,
        Some("__Host-oxploy_session=tok123; Path=/; Secure; HttpOnly"),
        r#"{"mfa_required":false}"#,
    );

    #[tokio::test]
    async fn login_keeps_the_host_session_cookie_and_sends_it_back() {
        let (base, seen) = fake_api(vec![
            OK_COOKIE,
            (
                StatusCode::OK,
                None,
                r#"{"data":[{"id":"p1","name":"smoke","organization_id":"o1"}],"page":1,"per_page":10,"total":1,"total_pages":1}"#,
            ),
        ])
        .await;
        let client =
            ApiClient::login(&base, "admin@example.com", "Sm0ke-Test-Passw0rd!").await.unwrap();
        let projects = client.list_projects().await.unwrap();
        assert_eq!(projects.data[0].id, "p1");
        assert_eq!(projects.data[0].organization_id, "o1");

        let seen = seen.lock().await;
        let (login, projects) = (&seen[0], &seen[1]);
        assert_eq!((login.method.as_str(), login.path.as_str()), ("POST", "/api/v1/auth/login"));
        assert_eq!(login.content_type.as_deref(), Some("application/json"));
        assert_eq!(
            login.body,
            r#"{"email":"admin@example.com","password":"Sm0ke-Test-Passw0rd!"}"#
        );
        assert_eq!((projects.method.as_str(), projects.path.as_str()), ("GET", "/api/v1/projects"));
        assert_eq!(projects.cookie.as_deref(), Some("__Host-oxploy_session=tok123"));
        drop(seen);
    }

    #[tokio::test]
    async fn login_without_a_session_cookie_is_an_error_that_keeps_the_password_out() {
        let (base, _) =
            fake_api(vec![(StatusCode::UNAUTHORIZED, None, r#"{"title":"Unauthorized"}"#)]).await;
        let error = ApiClient::login(&base, "member@example.com", "hunter2").await.unwrap_err();
        assert!(error.to_string().contains("401"), "{error}");
        assert!(!error.to_string().contains("hunter2"), "{error}");
    }

    #[tokio::test]
    async fn a_typed_request_carries_only_the_fields_it_sets() {
        let (base, seen) = fake_api(vec![(
            StatusCode::OK,
            None,
            r#"{"id":"a1","name":"whoami","app_name":"whoami","environment_id":"e1","server_id":null,"build_type":"","source_type":"docker","application_status":"","repo_url":null,"branch":null,"docker_image":"traefik/whoami:v1.10","registry_url":null,"created_at":"2026-11-23","updated_at":"2026-11-23"}"#,
        )])
        .await;
        let client = ApiClient::anonymous(&base).unwrap();
        let application = client
            .create_application(&CreateApplication {
                name: "whoami".to_owned(),
                project_id: "p1".to_owned(),
                source_type: Some(Source::Docker),
                docker_image: Some("traefik/whoami:v1.10".to_owned()),
                ..CreateApplication::default()
            })
            .await
            .unwrap();
        assert_eq!((application.id.as_str(), application.environment_id.as_str()), ("a1", "e1"));

        let seen = seen.lock().await;
        assert_eq!(
            (seen[0].method.as_str(), seen[0].path.as_str()),
            ("POST", "/api/v1/applications")
        );
        assert_eq!(
            seen[0].body,
            r#"{"name":"whoami","project_id":"p1","source_type":"docker","docker_image":"traefik/whoami:v1.10"}"#
        );
    }

    #[tokio::test]
    async fn patching_limits_sends_exactly_what_was_set_and_reads_the_application_back() {
        let (base, first) = fake_api(vec![(
            StatusCode::OK,
            None,
            r#"{"id":"a1","name":"whoami","app_name":"whoami","environment_id":"e1","source_type":"docker","application_status":"running","cpu_limit":"0.5","memory_limit":"256"}"#,
        )])
        .await;
        let client = ApiClient::anonymous(&base).unwrap();
        let application = client
            .patch_application(
                "a1",
                &UpdateApplication {
                    cpu_limit: Some("0.5".to_owned()),
                    memory_limit: Some("256".to_owned()),
                },
            )
            .await
            .unwrap();
        assert_eq!(
            (
                application.app_name.as_deref(),
                application.cpu_limit.as_deref(),
                application.memory_limit.as_deref()
            ),
            (Some("whoami"), Some("0.5"), Some("256"))
        );
        // Nothing is sent that the scenario did not set: an empty patch must not blank the app.
        let (base, seen) = fake_api(vec![(
            StatusCode::OK,
            None,
            r#"{"id":"a1","name":"whoami","environment_id":"e1"}"#,
        )])
        .await;
        ApiClient::anonymous(&base)
            .unwrap()
            .patch_application("a1", &UpdateApplication::default())
            .await
            .unwrap();
        let first = first.lock().await;
        assert_eq!(
            (first[0].method.as_str(), first[0].path.as_str(), first[0].body.as_str()),
            ("PATCH", "/api/v1/applications/a1", r#"{"cpu_limit":"0.5","memory_limit":"256"}"#)
        );
        let seen = seen.lock().await;
        assert_eq!(
            (seen[0].method.as_str(), seen[0].path.as_str(), seen[0].body.as_str()),
            ("PATCH", "/api/v1/applications/a1", "{}")
        );
    }

    #[tokio::test]
    async fn a_members_access_is_narrowed_through_the_permissions_route() {
        let (base, seen) = fake_api(vec![
            (StatusCode::OK, None, r#"[{"id":"m1","organization_id":"o1","user_id":"u1","role":"member","email":"member@example.com","is_default":true,"created_at":"2026-11-23T20:00:00Z"}]"#),
            (StatusCode::OK, None, r#"{"ok":true}"#),
        ])
        .await;
        let client = ApiClient::anonymous(&base).unwrap();
        let members = client.members("o1").await.unwrap();
        assert_eq!(
            (members[0].id.as_str(), members[0].email.as_deref()),
            ("m1", Some("member@example.com"))
        );
        let response =
            client.restrict_member_to_projects("o1", "m1", &["p1".to_owned()]).await.unwrap();
        assert_eq!(response.code(), 200);
        let seen = seen.lock().await;
        assert_eq!(seen[0].path, "/api/v1/organizations/o1/members");
        assert_eq!(
            (seen[1].method.as_str(), seen[1].path.as_str(), seen[1].body.as_str()),
            (
                "PATCH",
                "/api/v1/organizations/o1/members/m1/permissions",
                r#"{"accessed_projects":["p1"]}"#
            )
        );
    }

    /// One request the stand-in saw: its method, path and body.
    fn request(seen: &Seen) -> (String, String, String) {
        (seen.method.clone(), seen.path.clone(), seen.body.clone())
    }

    #[tokio::test]
    async fn a_remote_server_is_registered_with_the_key_the_server_generated() {
        let (base, seen) = fake_api(vec![
            (
                StatusCode::OK,
                None,
                r#"{"id":"k1","name":"node-b","description":null,"public_key":"ssh-ed25519 AAAAC3NzaC1lZDI1N5 e2e","last_used_at":null,"created_at":"2026-11-24T00:00:00Z"}"#,
            ),
            (
                StatusCode::OK,
                None,
                r#"{"id":"s1","name":"node-b","ip_address":"172.18.0.2","port":22,"username":"root","status":"active","server_type":"deploy","organization_id":"o1","created_at":"2026-11-24T00:00:00Z","updated_at":"2026-11-24T00:00:00Z"}"#,
            ),
            (
                StatusCode::OK,
                None,
                r#"{"id":"s2","name":"remote","ip_address":"203.0.113.10","port":22,"username":"root","status":"active","server_type":"deploy","organization_id":"o1","created_at":"2026-11-24T00:00:00Z","updated_at":"2026-11-24T00:00:00Z"}"#,
            ),
        ])
        .await;
        let client = ApiClient::anonymous(&base).unwrap();
        // The answer keeps its status: a server that has no `ssh-keygen` refuses this, in its own words.
        let made = client
            .post_typed(
                "ssh-keys/generate",
                &GenerateSshKey {
                    name: "node-b".to_owned(),
                    organization_id: Some("o1".to_owned()),
                },
            )
            .await
            .unwrap();
        assert_eq!(made.code(), 200);
        let key: SshKey = made.decode().unwrap();
        assert_eq!(
            (key.id.as_str(), key.public_key.as_str()),
            ("k1", "ssh-ed25519 AAAAC3NzaC1lZDI1N5 e2e")
        );

        let registered = client
            .post_typed(
                "servers",
                &CreateServer {
                    name: "node-b".to_owned(),
                    ip_address: "172.18.0.2".to_owned(),
                    port: Some(22),
                    username: "root".to_owned(),
                    ssh_key_id: Some(key.id.clone()),
                    organization_id: "o1".to_owned(),
                    jump_server_id: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(registered.code(), 200);
        let server: Id = registered.decode().unwrap();
        assert_eq!(server.id, "s1");

        // A server with no key sends no key field: an empty id is not one.
        let server = client
            .create_server(&CreateServer {
                name: "remote".to_owned(),
                ip_address: "203.0.113.10".to_owned(),
                port: Some(22),
                username: "root".to_owned(),
                ssh_key_id: None,
                organization_id: "o1".to_owned(),
                jump_server_id: None,
            })
            .await
            .unwrap();
        assert_eq!(server.id, "s2");

        let seen = seen.lock().await;
        assert_eq!(
            request(&seen[0]),
            (
                "POST".to_owned(),
                "/api/v1/ssh-keys/generate".to_owned(),
                r#"{"name":"node-b","organization_id":"o1"}"#.to_owned()
            )
        );
        assert_eq!(
            request(&seen[1]),
            (
                "POST".to_owned(),
                "/api/v1/servers".to_owned(),
                r#"{"name":"node-b","ip_address":"172.18.0.2","port":22,"username":"root","ssh_key_id":"k1","organization_id":"o1"}"#
                    .to_owned()
            )
        );
        assert_eq!(
            request(&seen[2]),
            (
                "POST".to_owned(),
                "/api/v1/servers".to_owned(),
                r#"{"name":"remote","ip_address":"203.0.113.10","port":22,"username":"root","organization_id":"o1"}"#
                    .to_owned()
            )
        );
    }

    /// A clean install has no organization until its first project, and its
    /// admin is a member of none. A server has to name one, so the harness
    /// takes the first the product has, or makes the one the first project
    /// would make, with the admin as its owner.
    #[tokio::test]
    async fn an_organization_is_listed_or_made_with_the_admin_as_its_owner() {
        let (base, seen) = fake_api(vec![
            (
                StatusCode::OK,
                None,
                r#"{"data":[{"id":"o1","name":"Default Organization","slug":null,"logo":null,"owner_id":"u1","default_role":null}],"page":1,"per_page":10,"total":1,"total_pages":1}"#,
            ),
            (
                StatusCode::OK,
                None,
                r#"{"id":"o2","name":"Default Organization","slug":null,"logo":null,"owner_id":"u1","default_role":null}"#,
            ),
            (
                StatusCode::OK,
                None,
                r#"{"user_id":"u1","email":"admin@example.com","is_admin":true}"#,
            ),
        ])
        .await;
        let client = ApiClient::anonymous(&base).unwrap();
        let page = client.organizations().await.unwrap();
        assert_eq!(
            (page.data[0].id.as_str(), page.data[0].name.as_str()),
            ("o1", "Default Organization")
        );

        let made = client
            .post_typed(
                "organizations",
                &CreateOrganization {
                    name: "Default Organization".to_owned(),
                    owner_id: "u1".to_owned(),
                },
            )
            .await
            .unwrap();
        let organization: Organization = made.decode().unwrap();
        assert_eq!(organization.id, "o2");

        let setup = client
            .admin_setup("admin@example.com", "Sm0ke-Test-Passw0rd!", "admin", "setup-token")
            .await
            .unwrap();
        let setup: AdminSetup = setup.decode().unwrap();
        assert_eq!(setup.user_id, "u1");

        let seen = seen.lock().await;
        assert_eq!(
            request(&seen[1]),
            (
                "POST".to_owned(),
                "/api/v1/organizations".to_owned(),
                r#"{"name":"Default Organization","owner_id":"u1"}"#.to_owned()
            )
        );
    }

    #[tokio::test]
    async fn what_the_server_says_about_a_remote_node_is_read_as_it_answered_it() {
        let (base, seen) = fake_api(vec![
            (
                StatusCode::OK,
                None,
                r#"{"docker_version":"Docker version 29.10.0, build fdd4b8e","swarm_active":false,"disk_available":"68 GB","memory_available":"1500000 kB","checks":[{"name":"docker","passed":true,"detail":"Docker version 29.10.0, build fdd4b8e"}]}"#,
            ),
            (
                StatusCode::OK,
                None,
                r#"{"ok":true,"connected":true,"message":"Successfully connected to 172.18.0.2:22"}"#,
            ),
            (
                StatusCode::OK,
                None,
                r#"{"ssh":true,"docker":null,"valid":false,"message":"SSH to 172.18.0.2:22 was checked"}"#,
            ),
        ])
        .await;
        let client = ApiClient::anonymous(&base).unwrap();

        // The report of a command the server ran on the node, over SSH. It is
        // read raw, so that a refusal keeps the server's words.
        let answer = client.get("servers/s1/prerequisites").await.unwrap();
        assert_eq!(answer.code(), 200);
        let report: Prerequisites = answer.decode().unwrap();
        assert_eq!(report.docker_version, "Docker version 29.10.0, build fdd4b8e");
        assert!(!report.swarm_active);
        assert_eq!(report.checks.len(), 1);
        assert_eq!((report.checks[0].name.as_str(), report.checks[0].passed), ("docker", true));

        // The two answer a JSON document of their own: the scenario reads what it needs.
        let tested = client.test_server("s1").await.unwrap();
        assert_eq!(tested.decode::<Value>().unwrap()["connected"], true);
        let validated = client.validate_server("s1").await.unwrap();
        assert_eq!(validated.decode::<Value>().unwrap()["valid"], false);

        let seen = seen.lock().await;
        assert_eq!(
            seen.iter()
                .map(|entry| (entry.method.as_str(), entry.path.as_str()))
                .collect::<Vec<_>>(),
            [
                ("GET", "/api/v1/servers/s1/prerequisites"),
                ("POST", "/api/v1/servers/s1/test"),
                ("POST", "/api/v1/servers/s1/validate"),
            ]
        );
    }

    #[test]
    fn a_deployment_is_known_by_its_id_under_either_spelling() {
        let snake: Deployment = serde_json::from_str(
            r#"{"deployment_id":"d1","status":"done","created_at":"2026-11-23 12:00:00"}"#,
        )
        .unwrap();
        let camel: Deployment = serde_json::from_str(
            r#"{"deploymentId":"d1","status":"running","created_at":"2026-11-23 12:00:01"}"#,
        )
        .unwrap();
        assert_eq!(snake.deployment_id.as_deref(), Some("d1"));
        assert_eq!(camel.deployment_id.as_deref(), Some("d1"));
        assert_eq!(newest(&[snake, camel]).unwrap().status.as_deref(), Some("running"));
    }

    #[tokio::test]
    async fn an_unexpected_status_comes_back_as_the_status_and_the_problem() {
        let (base, _) = fake_api(vec![(
            StatusCode::FORBIDDEN,
            None,
            r#"{"title":"Forbidden","detail":"not yours"}"#,
        )])
        .await;
        let client = ApiClient::anonymous(&base).unwrap();
        let response = client.delete_application("a1").await.unwrap();
        assert_eq!(response.code(), 403);
        assert!(response.problem().contains("not yours"), "{}", response.problem());
    }

    #[tokio::test]
    async fn a_body_that_is_not_the_expected_json_is_an_error() {
        let (base, _) = fake_api(vec![(StatusCode::OK, None, "<html>login</html>")]).await;
        let client = ApiClient::anonymous(&base).unwrap();
        let error = client.list_projects().await.unwrap_err();
        assert!(error.to_string().contains("json"), "{error}");
    }

    #[tokio::test]
    async fn the_backup_file_list_is_read_as_the_server_answers_it() {
        // The handler answers `files` and `total`, not a page with `data`. The
        // first E2E run on the Docker test bed read 0 files here.
        let (base, _) = fake_api(vec![(
            StatusCode::OK,
            None,
            r#"{"files":[{"path":"backups/pg1/dump.sql.gz","name":"dump.sql.gz","size":420,"is_dir":false}],"total":1}"#,
        )])
        .await;
        let listed = ApiClient::anonymous(&base).unwrap().backup_files("bk1").await;
        assert!(
            listed.as_ref().is_ok_and(|files| files.total == 1),
            "the one file the backup wrote: {listed:?}"
        );
    }

    #[test]
    fn an_invitation_token_is_read_out_of_the_url_the_server_answers() {
        assert_eq!(
            invitation_token("http://127.0.0.1:3000/accept-invitation?token=abc.def"),
            Some("abc.def")
        );
        assert_eq!(invitation_token("http://x/accept-invitation?a=1&token=t&b=2"), Some("t"));
        assert_eq!(invitation_token("http://x/accept-invitation?notthe=1"), None);
        assert_eq!(invitation_token("http://x/accept-invitation?token="), None, "no token at all");
        assert_eq!(invitation_token("http://x/accept-invitation"), None);
    }

    #[tokio::test]
    async fn a_member_is_invited_and_joins_through_the_invitation_routes() {
        let (base, seen) = fake_api(vec![
            (StatusCode::OK, None, r#"{"invitation":{"id":"h1","email":"m@example.com","status":"pending"},"invite_url":"http://127.0.0.1:3000/accept-invitation?token=tok.1"}"#),
            (StatusCode::OK, None, r#"{"ok":true,"organization_id":"o1"}"#),
        ])
        .await;
        let client = ApiClient::anonymous(&base).unwrap();
        let invitation = client.invite("o1", "m@example.com", "member").await.unwrap();
        let token = invitation_token(&invitation.invite_url).unwrap();
        let response = client.accept_invitation(token, "m@example.com").await.unwrap();
        assert_eq!(response.code(), 200);
        let seen = seen.lock().await;
        assert_eq!(
            (seen[0].method.as_str(), seen[0].path.as_str(), seen[0].body.as_str()),
            (
                "POST",
                "/api/v1/organizations/o1/invitations",
                r#"{"email":"m@example.com","role":"member"}"#
            )
        );
        assert_eq!(
            (seen[1].method.as_str(), seen[1].path.as_str(), seen[1].body.as_str()),
            (
                "POST",
                "/api/v1/auth/accept-invitation",
                r#"{"email":"m@example.com","token":"tok.1"}"#
            )
        );
    }

    #[test]
    fn the_session_cookie_is_read_from_the_host_prefixed_cookie_only() {
        let set = "__Host-oxploy_session=abc.def; Path=/; Secure; HttpOnly; SameSite=Lax";
        assert_eq!(session_cookie(set), Some("abc.def"));
        assert_eq!(session_cookie("theme=dark; __Host-oxploy_session=t; Path=/"), Some("t"));
        assert_eq!(session_cookie("__Host-oxploy_session="), None);
        assert_eq!(session_cookie("oxploy_session=not-host"), None);
    }

    #[test]
    fn the_newest_deployment_is_the_one_created_last() {
        let deployment = |created_at: &str, status: &str| Deployment {
            deployment_id: Some(format!("d-{created_at}")),
            created_at: created_at.to_owned(),
            status: Some(status.to_owned()),
            error_message: None,
            parent_deployment_id: None,
            servers: Vec::new(),
        };
        let deployments = [
            deployment("2026-11-23 10:00:00", "done"),
            deployment("2026-11-23 12:00:00", "running"),
            deployment("2026-11-23 11:00:00", "done"),
        ];
        assert_eq!(newest(&deployments).unwrap().status.as_deref(), Some("running"));
        assert!(newest(&[]).is_none());
    }

    #[test]
    fn a_failed_request_leaves_an_empty_id_for_the_next_check_to_report() {
        let failed: Result<Id, E2eError> = Err(E2eError::Other("no answer".to_owned()));
        assert_eq!(failed.or_empty().id, "");
        assert_eq!(Ok(Id { id: "a1".to_owned() }).or_empty().id, "a1");
    }
}
