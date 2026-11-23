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
#[derive(Debug, Clone, Copy)]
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
}

/// `POST /destinations`.
#[derive(Debug, Clone, Serialize)]
pub struct CreateDestination {
    /// Name.
    pub name: String,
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
#[derive(Debug, Clone, Serialize)]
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
    /// The organization that owns it.
    pub organization_id: String,
}

/// `GET /health`.
#[derive(Debug, Default, Deserialize)]
pub struct Health {
    /// `ok` while the server is up.
    pub status: String,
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
}

/// `GET /applications/{id}/environment`.
#[derive(Debug, Default, Deserialize)]
pub struct Environment {
    /// The saved variables, one `KEY=value` per line.
    pub env: String,
}

/// One deployment.
#[derive(Debug, Default, Deserialize)]
pub struct Deployment {
    /// `running`, `done`, `error`, ...
    pub status: Option<String>,
    /// When it was created.
    pub created_at: String,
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
        let url =
            self.base.join(path).map_err(|error| E2eError::Other(format!("{path}: {error}")))?;
        let mut request = self.http.request(method, url).timeout(timeout);
        if let Some(cookie) = &self.cookie {
            request = request.header(COOKIE, format!("{SESSION_COOKIE}={cookie}"));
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

    /// `GET path`.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn get(&self, path: &str) -> Result<Response, E2eError> {
        self.send(Method::GET, path, None, DEFAULT_TIMEOUT).await
    }

    /// `POST path` with a JSON body, to read a status the typed methods decode away.
    ///
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn post(&self, path: &str, body: Value) -> Result<Response, E2eError> {
        self.send(Method::POST, path, Some(body.to_string()), DEFAULT_TIMEOUT).await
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
    /// # Errors
    ///
    /// When the server cannot be reached in time.
    pub async fn admin_setup(
        &self,
        email: &str,
        password: &str,
        name: &str,
    ) -> Result<Response, E2eError> {
        self.change(
            Method::POST,
            "admin/setup",
            json!({ "email": email, "password": password, "name": name }),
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

    ///
    /// # Errors
    ///
    /// When the server cannot be reached, or does not answer a page.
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
            created_at: created_at.to_owned(),
            status: Some(status.to_owned()),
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
