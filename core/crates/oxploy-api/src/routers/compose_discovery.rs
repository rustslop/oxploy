//! Compose projects found on a server, and adopting one (CMP-022, P06.S07).
//!
//! `GET /compose/discover` lists the compose projects and Swarm stacks a
//! server's daemon holds, read from the labels Docker gives their containers
//! and services. `POST /compose/adopt` makes a compose project Oxploy's own:
//! the compose file Docker recorded, the `.env` of its directory and the files
//! it reads are copied into a new compose, on the same server and under the
//! same project name, so that a deploy replaces the containers where they are.
//! Nothing on the server changes at adoption, and the new compose is `idle`
//! until someone deploys it.

#![allow(missing_docs)]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use axum::{
    Json,
    extract::{Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{
    compose,
    enums::{ApplicationStatus, ComposeType, MountType, ServiceType, SourceTypeCompose},
};
use oxploy_infra::db::services::{core, infra};
use oxploy_infra::server::{FileApi, ServerContext};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::compose::ComposeResponse;
use crate::state::AppState;
use crate::tenancy;

/// Label that names the compose project a container belongs to.
const PROJECT_LABEL: &str = "com.docker.compose.project";

/// Label that names the service a container runs in its project.
const SERVICE_LABEL: &str = "com.docker.compose.service";

/// Label that holds the directory the project was started from.
const WORKING_DIR_LABEL: &str = "com.docker.compose.project.working_dir";

/// Label that holds the compose files the project was started with, comma-separated.
const CONFIG_FILES_LABEL: &str = "com.docker.compose.project.config_files";

/// Label that marks a container `docker compose run` started, which is no service.
const ONEOFF_LABEL: &str = "com.docker.compose.oneoff";

/// Label that names the stack a Swarm service belongs to.
const STACK_LABEL: &str = "com.docker.stack.namespace";

/// The largest file adoption reads from a server.
const MAX_READ_BYTES: usize = 4 * 1024 * 1024;

/// The value of `key` under `labels`.
fn label<'a>(labels: Option<&'a HashMap<String, String>>, key: &str) -> Option<&'a str> {
    labels.and_then(|labels| labels.get(key)).map(String::as_str)
}

/// A compose project as the daemon holds it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DiscoveredProject {
    /// The project name, which is also the Docker project.
    pub name: String,
    /// `docker-compose` for a compose project, `stack` for a Swarm stack.
    pub kind: &'static str,
    /// The services Docker holds, sorted.
    pub services: Vec<String>,
    /// How many containers the project has, stopped ones included.
    pub containers: usize,
    /// How many of them run.
    pub running: usize,
    /// The directory the project was started from, when Docker recorded it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    /// The compose files the project was started with, when Docker recorded them.
    pub config_files: Vec<String>,
    /// The Oxploy compose that has this project name already, when one does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub managed_by_compose_id: Option<String>,
}

impl DiscoveredProject {
    fn new(name: &str, kind: &'static str) -> Self {
        Self {
            name: name.to_owned(),
            kind,
            services: Vec::new(),
            containers: 0,
            running: 0,
            working_dir: None,
            config_files: Vec::new(),
            managed_by_compose_id: None,
        }
    }
}

/// Sort the services of every project and drop the doubles.
fn sort_services(projects: &mut BTreeMap<String, DiscoveredProject>) {
    for project in projects.values_mut() {
        project.services.sort();
        project.services.dedup();
    }
}

/// Query parameters for `GET /compose/discover`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct DiscoverQuery {
    /// The server to look at: the local one when not set.
    #[serde(default)]
    pub server_id: Option<String>,
}

/// What `GET /compose/discover` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DiscoverResponse {
    /// The server that was asked; `null` for the local one.
    pub server_id: Option<String>,
    /// The projects, by name.
    pub projects: Vec<DiscoveredProject>,
}

/// Group the containers by their compose project. A one-off container of
/// `docker compose run` is no service and is left out.
fn compose_projects_of(
    containers: &[bollard::models::ContainerSummary],
) -> BTreeMap<String, DiscoveredProject> {
    let mut projects: BTreeMap<String, DiscoveredProject> = BTreeMap::new();
    for container in containers {
        let Some(name) =
            label(container.labels.as_ref(), PROJECT_LABEL).filter(|name| !name.is_empty())
        else {
            continue;
        };
        if label(container.labels.as_ref(), ONEOFF_LABEL) == Some("True") {
            continue;
        }
        let project = projects
            .entry(name.to_owned())
            .or_insert_with(|| DiscoveredProject::new(name, "docker-compose"));
        project.containers += 1;
        if matches!(container.state, Some(bollard::models::ContainerSummaryStateEnum::RUNNING)) {
            project.running += 1;
        }
        if let Some(service) = label(container.labels.as_ref(), SERVICE_LABEL) {
            project.services.push(service.to_owned());
        }
        if project.working_dir.is_none() {
            project.working_dir =
                label(container.labels.as_ref(), WORKING_DIR_LABEL).map(str::to_owned);
        }
        if project.config_files.is_empty()
            && let Some(files) = label(container.labels.as_ref(), CONFIG_FILES_LABEL)
        {
            project.config_files = files
                .split(',')
                .map(str::trim)
                .filter(|file| !file.is_empty())
                .map(str::to_owned)
                .collect();
        }
    }
    sort_services(&mut projects);
    projects
}

/// Add the Swarm stacks the services belong to.
fn add_stacks(
    projects: &mut BTreeMap<String, DiscoveredProject>,
    services: &[bollard::models::Service],
) {
    for service in services {
        let Some(spec) = service.spec.as_ref() else { continue };
        let Some(name) = label(spec.labels.as_ref(), STACK_LABEL).filter(|name| !name.is_empty())
        else {
            continue;
        };
        let project = projects
            .entry(name.to_owned())
            .or_insert_with(|| DiscoveredProject::new(name, "stack"));
        if let Some(service_name) =
            spec.name.as_deref().and_then(|n| n.strip_prefix(&format!("{name}_")))
        {
            project.services.push(service_name.to_owned());
        }
    }
    sort_services(projects);
}

/// `GET /compose/discover`: the compose projects and Swarm stacks of a server.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/compose/discover",
    operation_id = "compose_discovery_discover",
    tag = "compose_discovery",
    params(DiscoverQuery),
    responses((status = OK, body = DiscoverResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn discover(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<DiscoverQuery>,
) -> Result<Json<DiscoverResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    tenancy::require_host(&auth, &state.db, query.server_id.as_deref()).await?;
    let ctx = ServerContext::resolve(&state.db, query.server_id.as_deref()).await?;
    let containers = ctx.docker().list_containers().await;
    let services = match ctx.runtime_target() {
        oxploy_domain::RuntimeTarget::Swarm => ctx.docker().list_services(None).await,
        oxploy_domain::RuntimeTarget::Standalone => Ok(Vec::new()),
    };
    ctx.close().await;
    let containers = containers.map_err(|e| {
        ApiError::Upstream(format!("failed to list the containers of the server: {e}"))
    })?;
    let services = services.map_err(|e| {
        ApiError::Upstream(format!("failed to list the Swarm services of the server: {e}"))
    })?;

    let mut projects = compose_projects_of(&containers);
    add_stacks(&mut projects, &services);
    let managed: HashMap<String, String> = compose::Entity::find()
        .all(&state.db)
        .await?
        .into_iter()
        .map(|compose| (compose.app_name, compose.compose_id))
        .collect();
    for project in projects.values_mut() {
        project.managed_by_compose_id = managed.get(&project.name).cloned();
    }
    Ok(Json(DiscoverResponse {
        server_id: oxploy_domain::transfer::canonical_server_id(query.server_id.as_deref()),
        projects: projects.into_values().collect(),
    }))
}

/// Request body for adopting a compose project.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AdoptComposeProjectRequest {
    /// The server the project runs on: the local one when not set.
    #[garde(skip)]
    pub server_id: Option<String>,
    /// The project name as Docker holds it. It stays the Docker project of the
    /// compose, so that a deploy replaces the containers where they are.
    #[garde(length(min = 1, max = 100))]
    pub project_name: String,
    /// The compose's display name; the project's when not set.
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    /// The project the compose is created in.
    #[garde(length(min = 1))]
    pub project_id: String,
    /// Environment to create in. The project's default when not set.
    #[garde(skip)]
    pub environment_id: Option<String>,
}

/// What an adoption read on the server. Nothing there is written.
struct CopiedProject {
    /// The directory the project was started from.
    working_dir: String,
    /// The compose files read, as Docker recorded them.
    config_files: Vec<String>,
    /// The services Docker holds.
    services: Vec<String>,
    /// The compose file as the compose stores it.
    compose_file: String,
    /// The `.env` of the directory, when there is one.
    env: Option<String>,
    /// The files the document reads from its directory, by relative path.
    files: Vec<(String, String)>,
    /// What was not copied and why.
    skipped: Vec<String>,
}

/// What the daemon holds of one project.
enum Read {
    /// Nothing carries its name.
    Nothing,
    /// A Swarm stack, which keeps no compose file to adopt.
    Stack,
    /// A compose project, as read.
    Project(Box<CopiedProject>),
}

/// Read a text file of the server `ctx` reaches.
async fn read_text(ctx: &ServerContext, path: &std::path::Path) -> Result<String, ApiError> {
    let shown = path.display();
    let bytes =
        ctx.files().read(path).await.map_err(|e| {
            ApiError::Upstream(format!("{shown} cannot be read on the server: {e}"))
        })?;
    if bytes.len() > MAX_READ_BYTES {
        return Err(ApiError::Upstream(format!(
            "{shown} is larger than {MAX_READ_BYTES} bytes, so it is not adopted"
        )));
    }
    String::from_utf8(bytes).map_err(|_| {
        ApiError::Upstream(format!("{shown} is not a text file, so it cannot be adopted"))
    })
}

/// A path the compose document reads as one relative to the directory of the
/// compose file. `None` when it is empty or absolute: a relative path that
/// climbs out with `..` is not one adoption follows either.
fn relative_file(path: &str) -> Option<String> {
    let path = path.trim();
    let relative = path.trim_start_matches("./");
    let climbs = std::path::Path::new(relative)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir));
    (!relative.is_empty()
        && !std::path::Path::new(relative).is_absolute()
        && !relative.contains('\0')
        && !climbs)
        .then(|| relative.to_owned())
}

/// The files the compose document reads: the `env_file` of a service, and a
/// config or a secret with a `file`. The first set holds the ones in the
/// directory of the compose file, the second the ones outside it, which stay
/// where they are. The `.env` of the directory is left out: it is carried as
/// the compose's environment.
fn referenced_files(document: &serde_yaml::Mapping) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut files = BTreeSet::new();
    let mut outside = BTreeSet::new();
    let mut take = |path: &str| match relative_file(path) {
        Some(path) => {
            files.insert(path);
        }
        None if !path.trim().is_empty() => {
            outside.insert(path.trim().to_owned());
        }
        None => {}
    };
    let key = |name: &str| serde_yaml::Value::String(name.to_owned());
    if let Some(serde_yaml::Value::Mapping(services)) = document.get(&key("services")) {
        for service in services.values().filter_map(serde_yaml::Value::as_mapping) {
            match service.get(&key("env_file")) {
                Some(serde_yaml::Value::String(one)) => take(one),
                Some(serde_yaml::Value::Sequence(many)) => {
                    for one in many.iter().filter_map(serde_yaml::Value::as_str) {
                        take(one);
                    }
                }
                _ => {}
            }
        }
    }
    for section in ["configs", "secrets"] {
        if let Some(serde_yaml::Value::Mapping(entries)) = document.get(&key(section)) {
            for file in entries
                .values()
                .filter_map(serde_yaml::Value::as_mapping)
                .filter_map(|entry| entry.get(&key("file")))
                .filter_map(serde_yaml::Value::as_str)
            {
                take(file);
            }
        }
    }
    files.remove(".env");
    (files, outside)
}

/// The services that build an image, which adoption cannot copy the files of.
fn build_services(document: &serde_yaml::Mapping) -> Vec<String> {
    let key = |name: &str| serde_yaml::Value::String(name.to_owned());
    let Some(serde_yaml::Value::Mapping(services)) = document.get(&key("services")) else {
        return Vec::new();
    };
    services
        .iter()
        .filter(|(_, service)| {
            service.as_mapping().is_some_and(|service| service.contains_key(&key("build")))
        })
        .map(|(name, _)| name.as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The bind mounts the services read relative to the compose file (CMP-031):
/// the service and the source of each, in the order of the document, in
/// either mount syntax. Compose reads a source that starts with a dot as
/// such a path; an absolute path and a `~` stay where they say, and a bare
/// name is a volume.
fn relative_bind_mounts(document: &serde_yaml::Mapping) -> Vec<(String, String)> {
    let key = |name: &str| serde_yaml::Value::String(name.to_owned());
    let relative = |source: &str| {
        let source = source.trim();
        source.starts_with('.').then(|| source.to_owned())
    };
    let Some(serde_yaml::Value::Mapping(services)) = document.get(&key("services")) else {
        return Vec::new();
    };
    services
        .iter()
        .filter_map(|(name, service)| {
            let mounts = service.as_mapping()?.get(&key("volumes"))?.as_sequence()?;
            Some((name.as_str().unwrap_or_default(), mounts))
        })
        .flat_map(|(service, mounts)| {
            mounts.iter().filter_map(move |mount| {
                let source = match mount {
                    serde_yaml::Value::String(short) => {
                        short.split(':').next().and_then(relative)?
                    }
                    serde_yaml::Value::Mapping(long) => {
                        if long.get(&key("type")).and_then(serde_yaml::Value::as_str)
                            != Some("bind")
                        {
                            return None;
                        }
                        long.get(&key("source"))
                            .and_then(serde_yaml::Value::as_str)
                            .and_then(relative)?
                    }
                    _ => return None,
                };
                Some((service.to_owned(), source))
            })
        })
        .collect()
}

/// The directory a deploy of a compose under the project name writes its file
/// to and runs `docker compose` in, which is the one it resolves a relative
/// path in: `{data_dir}/compose/{project_name}/code`, as `run_compose_deploy`
/// builds it.
fn deploy_code_dir(data_dir: &str, project_name: &str) -> std::path::PathBuf {
    std::path::Path::new(data_dir)
        .join(oxploy_domain::constants::COMPOSE_PATH)
        .join(project_name)
        .join("code")
}

/// What `skipped` says of a bind mount a service reads relative to the
/// compose file: the directory the project resolves it to, and the one a
/// deploy of the compose does. The project's directory is not copied, so
/// nothing of it is there.
fn relative_bind_skipped(
    service: &str,
    source: &str,
    working_dir: &str,
    code_dir: &std::path::Path,
) -> String {
    let in_project = std::path::Path::new(working_dir).join(source);
    let on_deploy = code_dir.join(source);
    format!(
        "service `{service}` mounts `{source}` relative to the compose file: in the project it \
         resolves to {}; a deploy of the compose writes the file to its code directory {} and \
         resolves the mount to {}, where nothing of the project is; bring its files into the \
         compose, or mount the absolute path, before a deploy",
        in_project.display(),
        code_dir.display(),
        on_deploy.display()
    )
}

/// The `.env` of the project as the compose's stored environment: each value
/// encrypted when a data key is configured, as a generated credential is
/// (TPL-007), and in plain text without one, as every stored value is.
fn protected_env(state: &AppState, text: &str) -> Result<String, ApiError> {
    text.lines()
        .map(|line| match line.split_once('=') {
            Some((key, value)) if !key.trim_start().starts_with('#') => Ok(format!(
                "{key}={}",
                crate::crypto::encrypt_value(state.encryption_key.as_deref(), value)?
            )),
            _ => Ok(line.to_owned()),
        })
        .collect::<Result<Vec<String>, ApiError>>()
        .map(|lines| lines.join("\n"))
}

/// Read the compose project `name` on the server `ctx` reaches. Nothing there
/// is written. `code_dir` is where a deploy of the compose resolves a relative
/// path, which the lines on relative bind mounts name.
async fn read_project(
    ctx: &ServerContext,
    name: &str,
    code_dir: &std::path::Path,
) -> Result<Read, ApiError> {
    let containers =
        ctx.docker().list_containers_by_label(&format!("{PROJECT_LABEL}={name}")).await?;
    let Some(found) = compose_projects_of(&containers).remove(name).filter(|p| p.containers > 0)
    else {
        let mut filters = HashMap::new();
        filters.insert("label".to_owned(), vec![format!("{STACK_LABEL}={name}")]);
        let stacks = ctx.docker().list_services(Some(filters)).await?;
        return Ok(if stacks.is_empty() { Read::Nothing } else { Read::Stack });
    };
    let Some(working_dir) = found.working_dir.clone() else {
        return Err(ApiError::Upstream(format!(
            "Docker recorded no directory for compose project {name}, so there is no file to \
             adopt; import its compose file with POST /compose/import instead"
        )));
    };
    if found.config_files.is_empty() {
        return Err(ApiError::Upstream(format!(
            "Docker recorded no compose file for project {name}, so there is no file to adopt; \
             import it with POST /compose/import instead"
        )));
    }

    let mut texts = Vec::with_capacity(found.config_files.len());
    for file in &found.config_files {
        texts.push(read_text(ctx, std::path::Path::new(file)).await?);
    }
    let compose_file = if texts.len() == 1 {
        texts.first().cloned().unwrap_or_default()
    } else {
        oxploy_jobs::compose_builder::merge_compose_files(
            &texts.iter().map(String::as_str).collect::<Vec<_>>(),
        )
        .map_err(|e| {
            ApiError::Upstream(format!("the compose files of project {name} cannot be merged: {e}"))
        })?
    };
    let mut document: serde_yaml::Value = serde_yaml::from_str(&compose_file).map_err(|e| {
        ApiError::Upstream(format!("the compose file of project {name} is not YAML: {e}"))
    })?;
    document.apply_merge().map_err(|e| {
        ApiError::Upstream(format!(
            "the compose file of project {name} has a merge key that cannot be resolved: {e}"
        ))
    })?;
    let Some(document) = document.as_mapping().cloned() else {
        return Err(ApiError::Upstream(format!(
            "the compose file of project {name} is not a mapping, so it cannot be adopted"
        )));
    };

    let env_path = std::path::Path::new(&working_dir).join(".env");
    let env = if ctx.files().exists(&env_path).await? {
        Some(read_text(ctx, &env_path).await?)
    } else {
        None
    };

    let (relative, outside) = referenced_files(&document);
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    for path in relative {
        let full = std::path::Path::new(&working_dir).join(&path);
        if ctx.files().exists(&full).await? {
            files.push((path, read_text(ctx, &full).await?));
        } else {
            skipped.push(format!(
                "`{path}` is read by the compose and is not in {working_dir}; add it as a file \
                 of the compose before a deploy"
            ));
        }
    }
    skipped.extend(outside.into_iter().map(|path| {
        format!("`{path}` is read by the compose from outside {working_dir}; it stays where it is")
    }));
    skipped.extend(build_services(&document).into_iter().map(|service| {
        format!(
            "service `{service}` builds its image: its build files stay in {working_dir}; bring \
             them into the compose before a deploy that builds"
        )
    }));
    skipped.extend(
        relative_bind_mounts(&document).into_iter().map(|(service, source)| {
            relative_bind_skipped(&service, &source, &working_dir, code_dir)
        }),
    );

    Ok(Read::Project(Box::new(CopiedProject {
        working_dir,
        config_files: found.config_files,
        services: found.services,
        compose_file,
        env,
        files,
        skipped,
    })))
}

/// The environment an adopted compose is created in: the one asked for, when
/// it is in the project, else the project's default.
async fn adopt_environment(
    db: &sea_orm::DatabaseConnection,
    project_id: &str,
    environment_id: Option<&str>,
) -> Result<String, ApiError> {
    let environments = core::find_environments_by_project(db, project_id).await?;
    match environment_id {
        Some(requested) => environments
            .iter()
            .find(|e| e.environment_id == requested)
            .map(|e| e.environment_id.clone())
            .ok_or_else(|| {
                super::field_validation_error(
                    "environment_id",
                    format!("environment {requested} is not in project {project_id}"),
                )
            }),
        None => environments
            .iter()
            .find(|e| e.is_default)
            .or_else(|| environments.first())
            .map(|e| e.environment_id.clone())
            .ok_or_else(|| {
                ApiError::BadRequest(format!("project {project_id} has no environment"))
            }),
    }
}

/// What an adoption copied, and what it left on the server.
#[derive(Debug, Serialize)]
pub struct AdoptedProject {
    /// The project name, now the compose's Docker project.
    pub project_name: String,
    /// The server the project was found on; `null` for the local one.
    pub server_id: Option<String>,
    /// The compose files read on the server.
    pub compose_files: Vec<String>,
    /// The directory the project was started from.
    pub working_dir: String,
    /// The services Docker holds.
    pub services: Vec<String>,
    /// Whether the `.env` of the directory was copied into the compose.
    pub env_file_copied: bool,
    /// The other files copied, by their path relative to the directory.
    pub files_copied: Vec<String>,
    /// What was found and left on the server.
    pub skipped: Vec<String>,
}

/// `POST /compose/adopt`: make a compose project of a server Oxploy's own.
///
/// The compose file is the file Docker recorded for the project, merged as
/// `docker compose -f a -f b` reads them when there are several; the `.env` of
/// the project directory becomes the compose's environment, written back as
/// `.env` on a deploy; every `env_file`, config and secret file the document
/// reads from its directory is copied as a file of the compose. What stays on
/// the server is said in `skipped`: the build files of a service that builds
/// its image, a file read from outside the directory or not found in it, and
/// a bind mount a service reads relative to the compose file, which the
/// project resolves in its directory and a deploy in the code directory
/// (CMP-031). Adoption is allowed all the same.
///
/// A Swarm stack answers `501`: Docker keeps no stack file to adopt. A project
/// Docker holds nothing of is a `404`, and one Oxploy has already is a `409`.
#[instrument(skip_all, fields(project_name = %body.project_name))]
#[utoipa::path(
    post,
    path = "/compose/adopt",
    operation_id = "compose_discovery_adopt_project",
    tag = "compose_discovery",
    request_body = AdoptComposeProjectRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn adopt_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AdoptComposeProjectRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Compose)?;
    tenancy::require_host(&auth, &state.db, body.server_id.as_deref()).await?;
    tenancy::require_project(&auth, &state.db, &body.project_id).await?;
    let target =
        adopt_environment(&state.db, &body.project_id, body.environment_id.as_deref()).await?;
    tenancy::require_target_environment(&auth, &state.db, &target, Action::Create).await?;
    body.validate()?;
    let project_name = body.project_name.trim().to_owned();
    super::validate_name_arg(&project_name)?;

    if compose::Entity::find()
        .filter(compose::Column::AppName.eq(project_name.clone()))
        .one(&state.db)
        .await?
        .is_some()
    {
        return Err(ApiError::Conflict(format!(
            "a compose with the project name {project_name} exists already; a project cannot be \
             adopted twice"
        )));
    }

    let server_id = oxploy_domain::transfer::canonical_server_id(body.server_id.as_deref());
    let ctx = ServerContext::resolve(&state.db, body.server_id.as_deref()).await?;
    let code_dir = deploy_code_dir(&state.config.data_dir, &project_name);
    let read = read_project(&ctx, &project_name, &code_dir).await;
    ctx.close().await;
    let mut copied = match read? {
        Read::Project(copied) => copied,
        Read::Stack => {
            return Err(ApiError::NotImplemented(format!(
                "adopting the Swarm stack {project_name} is not built: Docker keeps no stack \
                 file. Create a stack compose from that file instead, on the same server and \
                 under the same name"
            )));
        }
        Read::Nothing => {
            return Err(ApiError::NotFound(format!(
                "compose project {project_name} not found on the server"
            )));
        }
    };

    let environment_id =
        adopt_environment(&state.db, &body.project_id, body.environment_id.as_deref()).await?;
    let name = body
        .name
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| project_name.clone());
    let env = match &copied.env {
        Some(text) => Some(protected_env(&state, text)?),
        None => None,
    };

    let created = core::create_compose(
        &state.db,
        name,
        project_name.clone(),
        environment_id,
        copied.compose_file.clone(),
        SourceTypeCompose::Raw,
    )
    .await?;
    let mut active: compose::ActiveModel = created.clone().into();
    active.description = Set(body.description.clone());
    active.compose_type = Set(ComposeType::DockerCompose);
    active.compose_status = Set(ApplicationStatus::Idle);
    active.server_id = Set(server_id.clone());
    active.env = Set(env.clone());
    active.create_env_file = Set(env.is_some());

    // The row and its files: a failure after the row exists removes it, so a
    // half-adopted project is not left behind.
    let stored: Result<compose::Model, ApiError> = async {
        let compose = core::update_compose(&state.db, active).await?;
        for (path, content) in &copied.files {
            infra::create_mount(
                &state.db,
                MountType::File,
                ServiceType::Compose,
                path.clone(),
                None,
                Some(compose.compose_id.clone()),
                None,
                None,
                Some(path.clone()),
                Some(content.clone()),
            )
            .await?;
        }
        Ok(compose)
    }
    .await;
    let compose = match stored {
        Ok(compose) => compose,
        Err(e) => {
            let _ = core::delete_compose(&state.db, &created.compose_id).await;
            return Err(e);
        }
    };

    copied.skipped.sort();
    let files_copied = copied.files.iter().map(|(path, _)| path.clone()).collect();
    let response = ComposeResponse::read(&state.db, compose).await?;
    Ok(Json(serde_json::json!({
        "compose": response,
        "adopted": AdoptedProject {
            project_name,
            server_id,
            compose_files: copied.config_files,
            working_dir: copied.working_dir,
            services: copied.services,
            env_file_copied: env.is_some(),
            files_copied,
            skipped: copied.skipped,
        }
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document(yaml: &str) -> serde_yaml::Mapping {
        let value: serde_yaml::Value = serde_yaml::from_str(yaml).unwrap();
        value.as_mapping().unwrap().clone()
    }

    #[test]
    fn adopted_relative_bind_mounts_in_both_syntaxes() {
        let doc = document(
            "services:\n  web:\n    image: busybox\n    volumes:\n      - ./html:/var/www/html\n      - data:/data\n      - /abs:/abs\n  api:\n    image: busybox\n    volumes:\n      - type: bind\n        source: ../shared\n        target: /shared\n      - type: volume\n        source: ./not-a-bind\n        target: /x\n",
        );
        assert_eq!(
            relative_bind_mounts(&doc),
            vec![
                ("web".to_owned(), "./html".to_owned()),
                ("api".to_owned(), "../shared".to_owned()),
            ]
        );
    }

    #[test]
    fn adopted_relative_bind_skipped_names_both_directories() {
        let line = relative_bind_skipped(
            "web",
            "./html",
            "/srv/site",
            std::path::Path::new("/data/compose/site/code"),
        );
        assert!(line.contains("`./html`"), "{line}");
        assert!(line.contains("/srv/site/./html"), "{line}");
        assert!(line.contains("/data/compose/site/code/./html"), "{line}");
        assert!(line.contains("`web`"), "{line}");
    }
}
