//! Importers for Dokploy and Coolify instances (P18.S06, REL-007/REL-008),
//! and the P22.S05 sources: CapRover and Portainer read through their APIs.
//!
//! Kamal, Kubernetes and plain Docker are planned from pasted content by
//! the oxploy-import planners.
//!
//! The source field sets follow the models captured in Temps' importers
//! (`temps-import-dokploy`, `temps-import-coolify`: MIT OR Apache-2.0,
//! (c) Temps Contributors; see NOTICE). The implementation here is
//! Oxploy's own: it reads a source instance through its API, shows a
//! preview of what would be created, and on confirm creates native
//! Oxploy projects, applications, databases, domains and variables.
//! Every request to the source is a GET; the source credential is used
//! for the call that carries it and is never stored or echoed.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::{application, database, domain, env_vars, project};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::databases::{MariadbStore, MongoStore, MysqlStore, PostgresStore, RedisStore};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tracing::instrument;

/// What the caller sends: where the source is and the credential for it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportSourceRequest {
    /// `legacy` (the upstream Dokploy panel API) or `coolify`.
    pub source_type: String,
    pub base_url: String,
    /// The source API token. Sent to the source only; never stored.
    pub token: String,
    /// Create, then deploy, the imported resources.
    #[serde(default)]
    pub deploy: bool,
    /// The pasted manifest or configuration for a file-based source
    /// (kamal, kubernetes, docker). Never stored.
    #[serde(default)]
    pub content: Option<String>,
}

/// One thing the import could not carry over, and why.
#[derive(Debug, Serialize)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

/// A database kind the import recognizes, with its Oxploy engine slug.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DbKind {
    Postgres,
    Mysql,
    Mariadb,
    Mongo,
    Redis,
}

impl DbKind {
    fn slug(self) -> &'static str {
        match self {
            Self::Postgres => "postgres",
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
            Self::Mongo => "mongo",
            Self::Redis => "redis",
        }
    }

    fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "postgres" | "postgresql" => Some(Self::Postgres),
            "mysql" => Some(Self::Mysql),
            "mariadb" => Some(Self::Mariadb),
            "mongo" | "mongodb" => Some(Self::Mongo),
            "redis" => Some(Self::Redis),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
enum AppSource {
    DockerImage(String),
    Git { url: String, branch: String, build_type: Option<String> },
}

#[derive(Debug, Clone)]
struct SourceDomain {
    host: String,
    https: bool,
    path: Option<String>,
    port: Option<i32>,
}

#[derive(Debug, Clone)]
struct SourceApp {
    source_name: String,
    source: AppSource,
    env: Vec<(String, String)>,
    domains: Vec<SourceDomain>,
    build_path: Option<String>,
}

#[derive(Debug, Clone)]
struct SourceDb {
    source_name: String,
    kind: DbKind,
    app_name: String,
    database_name: Option<String>,
    database_user: Option<String>,
    password: Option<String>,
    image: Option<String>,
}

#[derive(Debug, Clone)]
struct SourceProject {
    source_name: String,
    applications: Vec<SourceApp>,
    databases: Vec<SourceDb>,
}

struct Snapshot {
    projects: Vec<SourceProject>,
    skipped: Vec<Skipped>,
}

fn skip(path: impl Into<String>, reason: impl Into<String>) -> Skipped {
    Skipped { path: path.into(), reason: reason.into() }
}

/// The address rule the transfer endpoint uses for a credential-bearing
/// instance URL (`oxploy_infra::server::transfer::instance_url`): https,
/// or http to a literal private or loopback address. A domain name that
/// resolves inward is not chased further here; the caller must hold the
/// Destination create permission, as for every credential the panel dials.
fn source_base(raw: &str) -> Result<String, ApiError> {
    let refuse = |why: &str| ApiError::BadRequest(format!("base_url {why}"));
    let trimmed = raw.trim().trim_end_matches('/');
    let url = reqwest::Url::parse(trimmed).map_err(|_| refuse("is not an address"))?;
    let private = match url.host_str() {
        Some("localhost") => true,
        Some(host) => match host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private(),
            Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.segments()[0] & 0xfe00 == 0xfc00,
            Err(_) => false,
        },
        None => false,
    };
    if url.scheme() != "https" && !(url.scheme() == "http" && private) {
        return Err(refuse(
            "must use https, because the call sends a credential: plain http is taken for a private address only",
        ));
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(refuse("must not carry credentials, a query or a fragment"));
    }
    Ok(url.to_string().trim_end_matches('/').to_string())
}

struct SourceClient {
    http: reqwest::Client,
    base: String,
    token: String,
    api_key: bool,
}

impl SourceClient {
    fn new(base: String, token: String, api_key: bool) -> Result<Self, ApiError> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| {
                ApiError::Upstream(format!("could not build the source client: {error}"))
            })?;
        Ok(Self { http, base, token, api_key })
    }

    async fn get_text(&self, path: &str) -> Result<String, ApiError> {
        let url = format!("{}{path}", self.base);
        let mut request = self.http.get(&url).header("Accept", "application/json");
        request = if self.api_key {
            request.header("x-api-key", &self.token)
        } else {
            request.bearer_auth(&self.token)
        };
        let response = request
            .send()
            .await
            .map_err(|error| ApiError::Upstream(format!("GET {path} failed: {error}")))?;
        let status = response.status().as_u16();
        let body = response.text().await.map_err(|error| {
            ApiError::Upstream(format!("reading the answer of GET {path} failed: {error}"))
        })?;
        if status != 200 {
            return Err(ApiError::Upstream(format!("the source answered {status} for GET {path}")));
        }
        Ok(body)
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, ApiError> {
        let body = self.get_text(path).await?;
        serde_json::from_str(&body).map_err(|error| {
            ApiError::Upstream(format!(
                "the source answer for GET {path} was not the expected shape: {error}"
            ))
        })
    }
}

fn err_text(error: &ApiError) -> String {
    match error {
        ApiError::BadRequest(detail)
        | ApiError::Forbidden(detail)
        | ApiError::NotFound(detail)
        | ApiError::Conflict(detail)
        | ApiError::PayloadTooLarge(detail)
        | ApiError::TooManyRequests(detail)
        | ApiError::Internal(detail)
        | ApiError::Upstream(detail)
        | ApiError::Unavailable(detail)
        | ApiError::NotImplemented(detail) => detail.clone(),
        ApiError::Unauthorized => "unauthorized".to_string(),
        ApiError::RateLimited => "rate limited".to_string(),
        ApiError::Validation { fields } => {
            let first = fields.values().next().and_then(|v| v.first()).cloned().unwrap_or_default();
            format!("validation failed: {first}")
        }
    }
}

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

fn map_build_type(raw: Option<&str>) -> Option<String> {
    match raw {
        Some("dockerfile") => Some("dockerfile".to_string()),
        Some("nixpacks") => Some("nixpacks".to_string()),
        Some("railpack") => Some("railpack".to_string()),
        Some("heroku_buildpacks" | "heroku") => Some("heroku".to_string()),
        Some("paketo") => Some("paketo".to_string()),
        Some("static") => Some("static".to_string()),
        _ => None,
    }
}

// ---------------------------------------------------------------- Dokploy

#[derive(Debug, Deserialize)]
struct DProject {
    #[serde(rename = "projectId")]
    #[allow(dead_code)]
    project_id: String,
    name: String,
    #[serde(default)]
    environments: Vec<DEnvironment>,
}

#[derive(Debug, Deserialize)]
struct DEnvironment {
    #[serde(rename = "environmentId")]
    #[allow(dead_code)]
    environment_id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default, rename = "isDefault")]
    is_default: bool,
    #[serde(default)]
    applications: Vec<DAppRef>,
    #[serde(default)]
    postgres: Vec<serde_json::Value>,
    #[serde(default)]
    mysql: Vec<serde_json::Value>,
    #[serde(default)]
    mariadb: Vec<serde_json::Value>,
    #[serde(default)]
    mongo: Vec<serde_json::Value>,
    #[serde(default)]
    redis: Vec<serde_json::Value>,
    #[serde(default)]
    compose: Vec<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct DAppRef {
    #[serde(rename = "applicationId")]
    application_id: String,
}

#[derive(Debug, Deserialize)]
struct DApplication {
    #[serde(rename = "applicationId")]
    #[allow(dead_code)]
    application_id: String,
    name: String,
    #[serde(default, rename = "sourceType")]
    source_type: Option<String>,
    #[serde(default, rename = "customGitUrl")]
    custom_git_url: Option<String>,
    #[serde(default, rename = "customGitBranch")]
    custom_git_branch: Option<String>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default, rename = "dockerImage")]
    docker_image: Option<String>,
    #[serde(default, rename = "buildType")]
    build_type: Option<String>,
    #[serde(default)]
    env: Option<String>,
    #[serde(default)]
    domains: Vec<DDomain>,
}

#[derive(Debug, Deserialize)]
struct DDomain {
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    https: Option<bool>,
    #[serde(default)]
    port: Option<i32>,
}

#[derive(Debug, Deserialize)]
struct DDatabase {
    name: String,
    #[serde(default, rename = "appName")]
    app_name: Option<String>,
    #[serde(default, rename = "databaseName")]
    database_name: Option<String>,
    #[serde(default, rename = "databaseUser")]
    database_user: Option<String>,
    #[serde(default, rename = "databasePassword")]
    database_password: Option<String>,
    #[serde(default, rename = "dockerImage")]
    docker_image: Option<String>,
}

fn parse_env_block(block: Option<&str>) -> Vec<(String, String)> {
    block
        .unwrap_or("")
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let (key, value) = line.split_once('=')?;
            let key = key.trim();
            if key.is_empty() {
                return None;
            }
            Some((key.to_string(), value.trim().to_string()))
        })
        .collect()
}

async fn legacy_snapshot(client: &SourceClient) -> Result<Snapshot, ApiError> {
    let projects: Vec<DProject> = client.get("/api/project.all").await?;
    let mut snapshot = Snapshot { projects: Vec::new(), skipped: Vec::new() };
    for project in projects {
        let mut imported = SourceProject {
            source_name: project.name.clone(),
            applications: Vec::new(),
            databases: Vec::new(),
        };
        for env in &project.environments {
            let env_name = env.name.clone().unwrap_or_else(|| "environment".to_string());
            if !env.is_default {
                snapshot.skipped.push(skip(
                    format!("{}/{env_name}", project.name),
                    "this environment is merged into the imported project's default environment",
                ));
            }
            for entry in &env.applications {
                let path = format!("{}/{env_name}/{}", project.name, entry.application_id);
                let app: DApplication = match client
                    .get(&format!("/api/application.one?applicationId={}", entry.application_id))
                    .await
                {
                    Ok(app) => app,
                    Err(error) => {
                        snapshot
                            .skipped
                            .push(skip(path, format!("could not be read: {}", err_text(&error))));
                        continue;
                    }
                };
                let source = match app_source_legacy(&app) {
                    Ok(source) => source,
                    Err(reason) => {
                        snapshot.skipped.push(skip(
                            format!("{}/{env_name}/{}", project.name, app.name),
                            reason,
                        ));
                        continue;
                    }
                };
                let domains = app
                    .domains
                    .iter()
                    .filter_map(|domain| {
                        domain.host.as_ref().map(|host| SourceDomain {
                            host: host.clone(),
                            https: domain.https.unwrap_or(false),
                            path: domain.path.clone(),
                            port: domain.port,
                        })
                    })
                    .collect();
                imported.applications.push(SourceApp {
                    source_name: app.name.clone(),
                    source,
                    env: parse_env_block(app.env.as_deref()),
                    domains,
                    build_path: None,
                });
            }
            for (kind, entries) in [
                (DbKind::Postgres, &env.postgres),
                (DbKind::Mysql, &env.mysql),
                (DbKind::Mariadb, &env.mariadb),
                (DbKind::Mongo, &env.mongo),
                (DbKind::Redis, &env.redis),
            ] {
                for entry in entries {
                    let id_key = format!("{}Id", kind.slug());
                    let Some(id) = entry
                        .get(&id_key)
                        .and_then(|v| v.as_str())
                        .or_else(|| entry.get("id").and_then(|v| v.as_str()))
                    else {
                        snapshot.skipped.push(skip(
                            format!("{}/{env_name}/{}", project.name, kind.slug()),
                            "the database entry carried no id",
                        ));
                        continue;
                    };
                    let detail: DDatabase = match client
                        .get(&format!("/api/{}.one?{}Id={id}", kind.slug(), kind.slug()))
                        .await
                    {
                        Ok(db) => db,
                        Err(error) => {
                            snapshot.skipped.push(skip(
                                format!(
                                    "{}/{env_name}/{kind}/{id}",
                                    project.name,
                                    kind = kind.slug()
                                ),
                                format!("could not be read: {}", err_text(&error)),
                            ));
                            continue;
                        }
                    };
                    imported.databases.push(SourceDb {
                        source_name: detail.name.clone(),
                        kind,
                        app_name: detail.app_name.clone().unwrap_or_else(|| slugify(&detail.name)),
                        database_name: detail.database_name.clone(),
                        database_user: detail.database_user.clone(),
                        password: detail.database_password.clone(),
                        image: detail.docker_image,
                    });
                }
            }
            for compose in &env.compose {
                let name = compose
                    .get("name")
                    .and_then(|v| v.as_str())
                    .or_else(|| compose.get("composeId").and_then(|v| v.as_str()))
                    .unwrap_or("compose stack");
                snapshot.skipped.push(skip(
                    format!("{}/{env_name}/{name}", project.name),
                    "compose stacks are not imported yet",
                ));
            }
        }
        snapshot.projects.push(imported);
    }
    Ok(snapshot)
}

fn app_source_legacy(app: &DApplication) -> Result<AppSource, String> {
    match app.source_type.as_deref() {
        Some("docker") => app
            .docker_image
            .clone()
            .map(AppSource::DockerImage)
            .ok_or_else(|| "a docker application without an image".to_string()),
        Some("git") => match &app.custom_git_url {
            Some(url) if !url.is_empty() => Ok(AppSource::Git {
                url: url.clone(),
                branch: app.custom_git_branch.clone().unwrap_or_else(|| "main".to_string()),
                build_type: map_build_type(app.build_type.as_deref()),
            }),
            _ => Err("a git application without a repository URL".to_string()),
        },
        Some("github") => match (&app.owner, &app.repository) {
            (Some(owner), Some(repo)) => Ok(AppSource::Git {
                url: format!("https://github.com/{owner}/{repo}.git"),
                branch: app.branch.clone().unwrap_or_else(|| "main".to_string()),
                build_type: map_build_type(app.build_type.as_deref()),
            }),
            _ => Err("a GitHub application without owner and repository".to_string()),
        },
        Some(other) => {
            Err(format!("source type {other} is not imported; add it by hand in Oxploy"))
        }
        None => Err("an application without a source type".to_string()),
    }
}

// ---------------------------------------------------------------- Coolify

#[derive(Debug, Deserialize)]
struct CProject {
    uuid: String,
    name: String,
}

#[derive(Debug, Deserialize)]
struct CProjectDetail {
    #[serde(default)]
    environments: Vec<CEnvironment>,
}

#[derive(Debug, Deserialize)]
struct CEnvironment {
    id: i64,
}

#[derive(Debug, Deserialize)]
struct CApplication {
    uuid: String,
    name: String,
    #[serde(default)]
    environment_id: Option<i64>,
    #[serde(default)]
    git_repository: Option<String>,
    #[serde(default)]
    git_branch: Option<String>,
    #[serde(default)]
    build_pack: Option<String>,
    #[serde(default)]
    fqdn: Option<String>,
    #[serde(default)]
    ports_exposes: Option<String>,
    #[serde(default)]
    docker_registry_image_name: Option<String>,
    #[serde(default)]
    docker_registry_image_tag: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CEnvVar {
    key: String,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    real_value: Option<String>,
    #[serde(default)]
    is_preview: bool,
    #[serde(default)]
    is_coolify: bool,
}

#[derive(Debug, Deserialize)]
struct CDatabase {
    name: String,
    #[serde(default)]
    database_type: Option<String>,
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    environment_id: Option<i64>,
    #[serde(default)]
    postgres_user: Option<String>,
    #[serde(default)]
    postgres_db: Option<String>,
}

fn coolify_domains(app: &CApplication) -> Vec<SourceDomain> {
    let first_port = app
        .ports_exposes
        .as_deref()
        .and_then(|ports| ports.split(',').next())
        .and_then(|port| port.trim().parse::<i32>().ok());
    app.fqdn
        .as_deref()
        .unwrap_or("")
        .split(',')
        .filter_map(|raw| {
            let raw = raw.trim();
            if raw.is_empty() {
                return None;
            }
            let (https, rest) = if let Some(rest) = raw.strip_prefix("https://") {
                (true, rest)
            } else if let Some(rest) = raw.strip_prefix("http://") {
                (false, rest)
            } else {
                (false, raw)
            };
            let host = rest.split(['/', ':']).next()?.to_string();
            Some(SourceDomain { host, https, path: None, port: first_port })
        })
        .collect()
}

async fn coolify_snapshot(client: &SourceClient) -> Result<Snapshot, ApiError> {
    let projects: Vec<CProject> = client.get("/api/v1/projects").await?;
    let applications: Vec<CApplication> = client.get("/api/v1/applications").await?;
    let databases: Vec<CDatabase> = client.get("/api/v1/databases").await?;
    let mut snapshot = Snapshot { projects: Vec::new(), skipped: Vec::new() };
    for project in projects {
        let detail: CProjectDetail =
            client.get(&format!("/api/v1/projects/{}", project.uuid)).await?;
        let env_ids: Vec<i64> = detail.environments.iter().map(|env| env.id).collect();
        let mut imported = SourceProject {
            source_name: project.name.clone(),
            applications: Vec::new(),
            databases: Vec::new(),
        };
        for app in applications
            .iter()
            .filter(|app| app.environment_id.is_some_and(|id| env_ids.contains(&id)))
        {
            let path = format!("{}/{}", project.name, app.name);
            if app.build_pack.as_deref() == Some("dockerimage") {
                let Some(image_name) = &app.docker_registry_image_name else {
                    snapshot
                        .skipped
                        .push(skip(path, "a dockerimage application without an image name"));
                    continue;
                };
                let tag = app
                    .docker_registry_image_tag
                    .as_deref()
                    .filter(|tag| !tag.is_empty())
                    .unwrap_or("latest");
                imported.applications.push(SourceApp {
                    source_name: app.name.clone(),
                    source: AppSource::DockerImage(format!("{image_name}:{tag}")),
                    env: coolify_envs(client, app).await,
                    domains: coolify_domains(app),
                    build_path: None,
                });
                continue;
            }
            match &app.git_repository {
                Some(url) if !url.is_empty() => imported.applications.push(SourceApp {
                    source_name: app.name.clone(),
                    source: AppSource::Git {
                        url: url.clone(),
                        branch: app.git_branch.clone().unwrap_or_else(|| "main".to_string()),
                        build_type: map_build_type(app.build_pack.as_deref()),
                    },
                    env: coolify_envs(client, app).await,
                    domains: coolify_domains(app),
                    build_path: None,
                }),
                _ => snapshot
                    .skipped
                    .push(skip(path, "an application without an image or a git repository")),
            }
        }
        for db in
            databases.iter().filter(|db| db.environment_id.is_some_and(|id| env_ids.contains(&id)))
        {
            let slug = db
                .database_type
                .as_deref()
                .unwrap_or("")
                .trim_start_matches("standalone-")
                .to_string();
            match DbKind::from_slug(&slug) {
                Some(kind) => imported.databases.push(SourceDb {
                    source_name: db.name.clone(),
                    kind,
                    app_name: slugify(&db.name),
                    database_name: db.postgres_db.clone(),
                    database_user: db.postgres_user.clone(),
                    password: None,
                    image: db.image.clone(),
                }),
                None => snapshot.skipped.push(skip(
                    format!("{}/{}", project.name, db.name),
                    format!(
                        "database type {} is not imported",
                        db.database_type.as_deref().unwrap_or("?")
                    ),
                )),
            }
        }
        snapshot.projects.push(imported);
    }
    Ok(snapshot)
}

async fn coolify_envs(client: &SourceClient, app: &CApplication) -> Vec<(String, String)> {
    let Ok(vars) =
        client.get::<Vec<CEnvVar>>(&format!("/api/v1/applications/{}/envs", app.uuid)).await
    else {
        return Vec::new();
    };
    vars.into_iter()
        .filter(|var| !var.is_preview && !var.is_coolify)
        .filter_map(|var| {
            let value = var.real_value.filter(|value| !value.is_empty()).or(var.value)?;
            Some((var.key, value))
        })
        .collect()
}

/// Turn one oxploy-import plan (P22.S05) into the snapshot the import
/// executes, listing every setting the plan could not carry.
fn snapshot_from_plan(plan: oxploy_import::ImportPlan) -> Snapshot {
    let mut snapshot = Snapshot {
        projects: Vec::new(),
        skipped: plan
            .skipped
            .into_iter()
            .map(|item| Skipped { path: item.path, reason: item.reason })
            .collect(),
    };
    for project in plan.projects {
        let mut imported = SourceProject {
            source_name: project.name.clone(),
            applications: Vec::new(),
            databases: Vec::new(),
        };
        for app in project.applications {
            let source = if let Some(image) = &app.image {
                AppSource::DockerImage(image.clone())
            } else if let Some(url) = &app.git_url {
                AppSource::Git { url: url.clone(), branch: app.branch.clone(), build_type: None }
            } else {
                snapshot.skipped.push(skip(
                    format!("{}/{}", project.name, app.name),
                    "the planned application has neither an image nor a repository",
                ));
                continue;
            };
            imported.applications.push(SourceApp {
                source_name: app.name.clone(),
                source,
                env: app.env.clone(),
                domains: app
                    .domains
                    .iter()
                    .map(|domain| SourceDomain {
                        host: domain.host.clone(),
                        https: domain.https,
                        path: domain.path.clone(),
                        port: domain.port,
                    })
                    .collect(),
                build_path: app.build_path.clone(),
            });
        }
        for db in project.databases {
            match DbKind::from_slug(&db.kind) {
                Some(kind) => imported.databases.push(SourceDb {
                    source_name: db.name.clone(),
                    kind,
                    app_name: if db.app_name.is_empty() {
                        slugify(&db.name)
                    } else {
                        db.app_name.clone()
                    },
                    database_name: db.database_name.clone(),
                    database_user: db.database_user.clone(),
                    password: db.password.clone(),
                    image: db.image.clone(),
                }),
                None => snapshot.skipped.push(skip(
                    format!("{}/{}", project.name, db.name),
                    format!("database kind {} is not imported", db.kind),
                )),
            }
        }
        snapshot.projects.push(imported);
    }
    snapshot
}

async fn fetch_snapshot(body: &ImportSourceRequest) -> Result<Snapshot, ApiError> {
    // File-based sources (P22.S05): the caller pastes the configuration;
    // nothing is fetched, and no credential is needed or sent anywhere.
    if matches!(body.source_type.as_str(), "kamal" | "kubernetes" | "docker") {
        let content =
            body.content.as_deref().map(str::trim).filter(|text| !text.is_empty()).ok_or_else(
                || ApiError::BadRequest("content is required for this source".to_string()),
            )?;
        if content.len() > 5 * 1024 * 1024 {
            return Err(ApiError::BadRequest("content is at most 5 MiB".to_string()));
        }
        let plan = match body.source_type.as_str() {
            "kamal" => oxploy_import::kamal_plan(content),
            "kubernetes" => oxploy_import::kubernetes_plan(content),
            _ => oxploy_import::docker_plan(content),
        }
        .map_err(ApiError::BadRequest)?;
        return Ok(snapshot_from_plan(plan));
    }
    let base = source_base(&body.base_url)?;
    if body.token.trim().is_empty() {
        return Err(ApiError::BadRequest("token must not be empty".to_string()));
    }
    match body.source_type.as_str() {
        "legacy" => {
            let client = SourceClient::new(base, body.token.clone(), true)?;
            legacy_snapshot(&client).await
        }
        "coolify" => {
            let client = SourceClient::new(base, body.token.clone(), false)?;
            coolify_snapshot(&client).await
        }
        "caprover" => {
            let client = SourceClient::new(base, body.token.clone(), false)?;
            let text = client.get_text("/api/v2/user/apps").await?;
            let plan = oxploy_import::caprover_plan(&text).map_err(ApiError::BadRequest)?;
            Ok(snapshot_from_plan(plan))
        }
        "portainer" => {
            let client = SourceClient::new(base, body.token.clone(), true)?;
            let stacks_text = client.get_text("/api/stacks").await?;
            let stacks: serde_json::Value =
                serde_json::from_str(&stacks_text).map_err(|error| {
                    ApiError::Upstream(format!(
                        "the Portainer stacks answer was unreadable: {error}"
                    ))
                })?;
            let mut files: std::collections::BTreeMap<String, String> =
                std::collections::BTreeMap::new();
            if let Some(items) = stacks.as_array() {
                for stack in items {
                    let id = stack.get("Id").or_else(|| stack.get("id"));
                    let Some(id) = id.and_then(|value| {
                        value
                            .as_i64()
                            .map(|n| n.to_string())
                            .or_else(|| value.as_str().map(str::to_owned))
                    }) else {
                        continue;
                    };
                    let name = stack
                        .get("Name")
                        .or_else(|| stack.get("name"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    if name.is_empty() {
                        continue;
                    }
                    if let Ok(file_text) = client.get_text(&format!("/api/stacks/{id}/file")).await
                        && let Ok(file) = serde_json::from_str::<serde_json::Value>(&file_text)
                        && let Some(content) =
                            file.get("content").and_then(serde_json::Value::as_str)
                    {
                        files.insert(name, content.to_owned());
                    }
                }
            }
            let plan = oxploy_import::portainer_plan(&stacks_text, &files)
                .map_err(ApiError::BadRequest)?;
            Ok(snapshot_from_plan(plan))
        }
        other => Err(ApiError::BadRequest(format!(
            "source_type {other:?} is not legacy, coolify, caprover, portainer, kamal, kubernetes or docker"
        ))),
    }
}

// ---------------------------------------------------------------- preview

#[derive(Debug, Serialize)]
pub struct PreviewApp {
    name: String,
    source: PreviewSource,
    env_names: Vec<String>,
    domains: Vec<PreviewDomain>,
}

#[derive(Debug, Serialize)]
pub struct PreviewSource {
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PreviewDomain {
    host: String,
    https: bool,
    port: Option<i32>,
}

#[derive(Debug, Serialize)]
pub struct PreviewDb {
    name: String,
    kind: &'static str,
    image: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PreviewProject {
    name: String,
    applications: Vec<PreviewApp>,
    databases: Vec<PreviewDb>,
}

#[derive(Debug, Serialize)]
pub struct PreviewResponse {
    source_type: String,
    projects: Vec<PreviewProject>,
    skipped: Vec<Skipped>,
}

/// `POST /imports/preview`: read the source and show what an import would
/// create. Env values and database passwords never leave the panel here.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/imports/preview",
    operation_id = "imports_preview",
    tag = "imports",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn preview(
    auth: AuthUser,
    State(_state): State<AppState>,
    Json(body): Json<ImportSourceRequest>,
) -> Result<Json<PreviewResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Destination)?;
    let snapshot = fetch_snapshot(&body).await?;
    Ok(Json(PreviewResponse {
        source_type: body.source_type.clone(),
        projects: snapshot
            .projects
            .iter()
            .map(|project| PreviewProject {
                name: project.source_name.clone(),
                applications: project
                    .applications
                    .iter()
                    .map(|app| PreviewApp {
                        name: app.source_name.clone(),
                        source: match &app.source {
                            AppSource::DockerImage(image) => PreviewSource {
                                kind: "docker_image",
                                image: Some(image.clone()),
                                repository: None,
                                branch: None,
                            },
                            AppSource::Git { url, branch, .. } => PreviewSource {
                                kind: "git",
                                image: None,
                                repository: Some(url.clone()),
                                branch: Some(branch.clone()),
                            },
                        },
                        env_names: app.env.iter().map(|(key, _)| key.clone()).collect(),
                        domains: app
                            .domains
                            .iter()
                            .map(|domain| PreviewDomain {
                                host: domain.host.clone(),
                                https: domain.https,
                                port: domain.port,
                            })
                            .collect(),
                    })
                    .collect(),
                databases: project
                    .databases
                    .iter()
                    .map(|db| PreviewDb {
                        name: db.source_name.clone(),
                        kind: db.kind.slug(),
                        image: db.image.clone(),
                    })
                    .collect(),
            })
            .collect(),
        skipped: snapshot.skipped,
    }))
}

// ---------------------------------------------------------------- import

#[derive(Debug, Serialize)]
pub struct CreatedApp {
    source_name: String,
    id: String,
}

#[derive(Debug, Serialize)]
pub struct CreatedDb {
    source_name: String,
    id: String,
    kind: &'static str,
    /// True when Oxploy issued a fresh password because the source would
    /// not disclose the database's own (data is not migrated by an import).
    password_issued: bool,
}

#[derive(Debug, Serialize)]
pub struct ImportResponse {
    projects: Vec<CreatedProject>,
    applications: Vec<CreatedApp>,
    databases: Vec<CreatedDb>,
    skipped: Vec<Skipped>,
    failures: Vec<Skipped>,
}

#[derive(Debug, Serialize)]
pub struct CreatedProject {
    source_name: String,
    id: String,
}

fn new_password() -> String {
    let mut bytes = [0u8; 16];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = file.read_exact(&mut bytes);
    }
    hex::encode(bytes)
}

async fn create_project(auth: &AuthUser, state: &AppState, name: &str) -> Result<String, ApiError> {
    let request = project::CreateProjectRequest {
        name: name.to_string(),
        description: None,
        // The caller's active organization when they have one; otherwise
        // the handler's own default-organization path applies.
        organization_id: auth.auth_context().organization_id.clone().map(|id| id.to_string()),
    };
    let Json(created) =
        project::create_project(auth.clone(), State(state.clone()), Json(request)).await?;
    Ok(created.id)
}

async fn default_environment(state: &AppState, project_id: &str) -> Result<String, ApiError> {
    let rows =
        oxploy_infra::db::services::core::find_environments_by_project(&state.db, project_id)
            .await
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    rows.into_iter()
        .next()
        .map(|row| row.environment_id)
        .ok_or_else(|| ApiError::Internal(format!("project {project_id} has no environment")))
}

async fn create_app(
    auth: &AuthUser,
    state: &AppState,
    project_id: &str,
    app: &SourceApp,
) -> Result<String, ApiError> {
    let name = slugify(&app.source_name);
    if name.is_empty() {
        return Err(ApiError::BadRequest("the source name has no usable characters".to_string()));
    }
    let mut payload = serde_json::json!({
        "name": name,
        "project_id": project_id,
    });
    match &app.source {
        AppSource::DockerImage(image) => {
            payload["source_type"] = serde_json::json!("docker");
            payload["docker_image"] = serde_json::json!(image);
        }
        AppSource::Git { build_type, .. } => {
            payload["source_type"] = serde_json::json!("git");
            if let Some(build_type) = build_type {
                payload["build_type"] = serde_json::json!(build_type);
            }
        }
    }
    let request: application::CreateApplicationRequest =
        serde_json::from_value(payload).map_err(|error| {
            ApiError::Internal(format!("building the application request: {error}"))
        })?;
    let Json(created) = Box::pin(application::create_application(
        auth.clone(),
        State(state.clone()),
        Json(request),
    ))
    .await?;
    let app_id = created.id;
    if let AppSource::Git { url, branch, .. } = &app.source {
        let git_request: application::SaveGitProviderRequest =
            serde_json::from_value(serde_json::json!({
                "custom_git_url": url,
                "custom_git_branch": branch,
                "custom_git_build_path": app.build_path.as_deref().unwrap_or("/"),
            }))
            .map_err(|error| {
                ApiError::Internal(format!("building the git source request: {error}"))
            })?;
        let _ = application::save_git_provider(
            auth.clone(),
            State(state.clone()),
            Path(app_id.clone()),
            Json(git_request),
        )
        .await?;
    }
    if !app.env.is_empty() {
        let variables = app
            .env
            .iter()
            .map(|(key, value)| env_vars::BulkVariable {
                id: None,
                key: key.clone(),
                value: value.clone(),
                build_time: Some(true),
                runtime: Some(true),
                literal: None,
                sort_order: None,
            })
            .collect();
        let _ = Box::pin(env_vars::bulk_application(
            auth.clone(),
            State(state.clone()),
            Path(app_id.clone()),
            Json(env_vars::BulkRequest { variables, preview: false }),
        ))
        .await?;
    }
    for domain in &app.domains {
        let request: domain::CreateDomainRequest = serde_json::from_value(serde_json::json!({
            "host": domain.host,
            "https": domain.https,
            "port": domain.port,
            "path": domain.path,
            "certificate_type": if domain.https { "letsencrypt" } else { "none" },
            "certificate_id": null,
            "application_id": app_id,
            "compose_id": null,
            "service_name": null,
            "custom_entrypoint": null,
            "internal_path": null,
            "custom_cert_resolver": null,
            "preview_deployment_id": null,
        }))
        .map_err(|error| ApiError::Internal(format!("building the domain request: {error}")))?;
        let _ = domain::create_domain(auth.clone(), State(state.clone()), Json(request)).await?;
    }
    Ok(app_id)
}

async fn create_database(
    auth: &AuthUser,
    state: &AppState,
    environment_id: &str,
    db: &SourceDb,
) -> Result<(String, bool), ApiError> {
    let password_issued = db.password.is_none();
    let password = db.password.clone().unwrap_or_else(new_password);
    let app_name =
        if db.app_name.is_empty() { slugify(&db.source_name) } else { db.app_name.clone() };
    let mut payload = serde_json::json!({
        "name": slugify(&db.source_name),
        "app_name": app_name,
        "database_password": password,
        "environment_id": environment_id,
    });
    if matches!(db.kind, DbKind::Postgres | DbKind::Mysql | DbKind::Mariadb | DbKind::Mongo) {
        // These engines require a database name and user when their row is
        // created; a compose file that leaves them to the image's defaults
        // gets the same defaults Oxploy uses for a new database.
        payload["database_name"] =
            serde_json::json!(db.database_name.clone().unwrap_or_else(|| "app".to_owned()));
        payload["database_user"] =
            serde_json::json!(db.database_user.clone().unwrap_or_else(|| "app".to_owned()));
        if matches!(db.kind, DbKind::Mysql | DbKind::Mariadb) {
            payload["database_root_password"] = serde_json::json!(new_password());
        }
    }
    if let Some(image) = &db.image {
        payload["docker_image"] = serde_json::json!(image);
    }
    let request: database::CreateDatabaseRequest = serde_json::from_value(payload)
        .map_err(|error| ApiError::Internal(format!("building the database request: {error}")))?;
    let id = match db.kind {
        DbKind::Postgres => {
            let Json(created) = database::create::<PostgresStore>(
                auth.clone(),
                State(state.clone()),
                Json(request),
            )
            .await?;
            created.id
        }
        DbKind::Mysql => {
            let Json(created) =
                database::create::<MysqlStore>(auth.clone(), State(state.clone()), Json(request))
                    .await?;
            created.id
        }
        DbKind::Mariadb => {
            let Json(created) =
                database::create::<MariadbStore>(auth.clone(), State(state.clone()), Json(request))
                    .await?;
            created.id
        }
        DbKind::Mongo => {
            let Json(created) =
                database::create::<MongoStore>(auth.clone(), State(state.clone()), Json(request))
                    .await?;
            created.id
        }
        DbKind::Redis => {
            let Json(created) =
                database::create::<RedisStore>(auth.clone(), State(state.clone()), Json(request))
                    .await?;
            created.id
        }
    };
    Ok((id, password_issued))
}

/// `POST /imports`: read the source again and create what the preview
/// showed. The source is never written to; a resource that fails to
/// create is reported under `failures` and the rest still import.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/imports",
    operation_id = "imports_create",
    tag = "imports",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ImportSourceRequest>,
) -> Result<Json<ImportResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Destination)?;
    let mut snapshot = fetch_snapshot(&body).await?;
    let mut response = ImportResponse {
        projects: Vec::new(),
        applications: Vec::new(),
        databases: Vec::new(),
        skipped: std::mem::take(&mut snapshot.skipped),
        failures: Vec::new(),
    };
    for source_project in &snapshot.projects {
        let project_id = match create_project(&auth, &state, &source_project.source_name).await {
            Ok(id) => id,
            Err(error) => {
                response.failures.push(skip(
                    source_project.source_name.clone(),
                    format!("project could not be created: {}", err_text(&error)),
                ));
                continue;
            }
        };
        response.projects.push(CreatedProject {
            source_name: source_project.source_name.clone(),
            id: project_id.clone(),
        });
        let environment_id = match default_environment(&state, &project_id).await {
            Ok(id) => id,
            Err(error) => {
                response.failures.push(skip(
                    source_project.source_name.clone(),
                    format!("the new project has no environment: {}", err_text(&error)),
                ));
                continue;
            }
        };
        for app in &source_project.applications {
            match Box::pin(create_app(&auth, &state, &project_id, app)).await {
                Ok(id) => {
                    response
                        .applications
                        .push(CreatedApp { source_name: app.source_name.clone(), id: id.clone() });
                    if body.deploy
                        && let Err(error) =
                            application::deploy(auth.clone(), State(state.clone()), Path(id)).await
                    {
                        response.failures.push(skip(
                            app.source_name.clone(),
                            format!(
                                "created but could not be queued for deploy: {}",
                                err_text(&error)
                            ),
                        ));
                    }
                }
                Err(error) => response.failures.push(skip(
                    app.source_name.clone(),
                    format!("could not be created: {}", err_text(&error)),
                )),
            }
        }
        for db in &source_project.databases {
            match create_database(&auth, &state, &environment_id, db).await {
                Ok((id, password_issued)) => {
                    response.databases.push(CreatedDb {
                        source_name: db.source_name.clone(),
                        id: id.clone(),
                        kind: db.kind.slug(),
                        password_issued,
                    });
                    if body.deploy {
                        let deploy_error = match db.kind {
                            DbKind::Postgres => {
                                database::deploy::<PostgresStore>(
                                    auth.clone(),
                                    State(state.clone()),
                                    Path(id.clone()),
                                )
                                .await
                            }
                            DbKind::Mysql => {
                                database::deploy::<MysqlStore>(
                                    auth.clone(),
                                    State(state.clone()),
                                    Path(id.clone()),
                                )
                                .await
                            }
                            DbKind::Mariadb => {
                                database::deploy::<MariadbStore>(
                                    auth.clone(),
                                    State(state.clone()),
                                    Path(id.clone()),
                                )
                                .await
                            }
                            DbKind::Mongo => {
                                database::deploy::<MongoStore>(
                                    auth.clone(),
                                    State(state.clone()),
                                    Path(id.clone()),
                                )
                                .await
                            }
                            DbKind::Redis => {
                                database::deploy::<RedisStore>(
                                    auth.clone(),
                                    State(state.clone()),
                                    Path(id.clone()),
                                )
                                .await
                            }
                        }
                        .err();
                        if let Some(error) = deploy_error {
                            response.failures.push(skip(
                                db.source_name.clone(),
                                format!(
                                    "created but could not be queued for deploy: {}",
                                    err_text(&error)
                                ),
                            ));
                        }
                    }
                }
                Err(error) => response.failures.push(skip(
                    db.source_name.clone(),
                    format!("could not be created: {}", err_text(&error)),
                )),
            }
        }
    }
    Ok(Json(response))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(source_type: &str, content: Option<&str>) -> ImportSourceRequest {
        ImportSourceRequest {
            source_type: source_type.to_owned(),
            base_url: String::new(),
            token: String::new(),
            deploy: false,
            content: content.map(str::to_owned),
        }
    }

    #[tokio::test]
    async fn importers_kamal_snapshot_from_pasted_content() {
        let kamal = "service: myapp
image: example/myapp:1
env:
  clear:
    - MODE=prod
  secret:
    - SECRET_KEY_BASE
accessories:
  - label: db
    image: postgres:16
";
        let snapshot = fetch_snapshot(&request("kamal", Some(kamal))).await.unwrap();
        assert_eq!(snapshot.projects.len(), 1);
        assert_eq!(snapshot.projects[0].applications.len(), 1);
        assert_eq!(snapshot.projects[0].databases.len(), 1);
        assert!(snapshot.skipped.iter().any(|item| item.path.contains("SECRET_KEY_BASE")));
    }

    #[tokio::test]
    async fn importers_kubernetes_snapshot_resolves_env() {
        let manifest = "apiVersion: v1
kind: ConfigMap
metadata:
  name: cfg
data:
  MODE: prod
---
apiVersion: apps/v1
kind: Deployment
metadata:
  name: web
spec:
  template:
    spec:
      containers:
        - name: web
          image: example/web:1
          envFrom:
            - configMapRef:
                name: cfg
";
        let snapshot = fetch_snapshot(&request("kubernetes", Some(manifest))).await.unwrap();
        let app = &snapshot.projects[0].applications[0];
        assert!(app.env.contains(&("MODE".to_owned(), "prod".to_owned())));
    }

    #[tokio::test]
    async fn importers_docker_snapshot_lists_unsupported() {
        let compose = "services:
  web:
    image: nginx:1
    build:
      context: .
";
        let snapshot = fetch_snapshot(&request("docker", Some(compose))).await.unwrap();
        assert_eq!(snapshot.projects[0].applications.len(), 1);
        assert!(snapshot.skipped.iter().any(|item| item.path == "web/build"));
    }

    #[tokio::test]
    async fn importers_file_source_without_content_is_refused() {
        assert!(fetch_snapshot(&request("kamal", None)).await.is_err());
    }
}
