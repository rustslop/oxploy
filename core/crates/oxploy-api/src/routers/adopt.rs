//! Adopt a container as a managed application (APP-021, P05.S11).
//!
//! `POST /applications/adopt` creates an application from a container found
//! on a server.
//!
//! The container is read on its server and nothing is done to it. What it
//! runs becomes an application of its own: the image, the environment, the
//! published ports, the bind and volume mounts, the labels and, when the
//! container set them, the entrypoint and the command. The application is
//! `idle` until someone deploys it, so that the container keeps serving until
//! its replacement is wanted, and a container Oxploy already manages cannot
//! be adopted twice.

#![allow(missing_docs)]

use std::collections::HashMap;

use axum::{Json, extract::State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_domain::types::RuntimeTarget;
use oxploy_infra::db::entities::application;
use oxploy_infra::db::entities::enums::{
    ApplicationStatus, MountType, ProtocolType, PublishModeType, ServiceType, SourceType,
};
use oxploy_infra::db::services::{core, infra};
use oxploy_infra::error::InfraError;
use oxploy_infra::server::{ServerContext, resolve_server_runtime_target};
use sea_orm::Set;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::application::application_with_servers;
use crate::state::AppState;

/// The label every container Oxploy manages carries
/// (`deploy.rs`, with the application's name).
const MANAGED_LABEL: &str = "com.oxploy.managed";

/// Labels that belong to a proxy or to Docker and describe how this one
/// container is wired, which the managed application wires anew on a deploy.
const NOT_COPIED_LABEL_PREFIXES: [&str; 3] = ["traefik.", "caddy.", "com.docker."];

/// Request body for adopting a container.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AdoptContainerRequest {
    /// The server the container runs on: the local one when not set.
    #[garde(skip)]
    pub server_id: Option<String>,
    /// The container's id or name, as that server's daemon knows it.
    #[garde(length(min = 1))]
    pub container_id: String,
    /// The application's name; the container's when not set.
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    /// The project the application is created in.
    #[garde(length(min = 1))]
    pub project_id: String,
    /// Environment to create in. The project's default when not set.
    #[garde(skip)]
    pub environment_id: Option<String>,
    /// The registry to pull the image from, when it is a private one.
    #[garde(skip)]
    pub registry_id: Option<String>,
}

/// What the new application took from the container.
#[derive(Debug, Serialize)]
pub struct AdoptedContainer {
    /// The container's id.
    pub container_id: String,
    /// The container's name, without the slash.
    pub container_name: String,
    /// Published ports copied.
    pub ports: usize,
    /// Bind and volume mounts copied.
    pub mounts: usize,
    /// Labels copied.
    pub labels: usize,
    /// What was left out because an application cannot hold it.
    pub skipped: Vec<String>,
}

/// `POST /applications/adopt`: create an application from a container on a
/// server. The container itself is not touched.
#[instrument(skip_all, fields(container_id = %body.container_id))]
#[utoipa::path(
    post,
    path = "/applications/adopt",
    operation_id = "adopt_adopt_container",
    tag = "adopt",
    request_body = AdoptContainerRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn adopt_container(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AdoptContainerRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    crate::tenancy::require_host(&auth, &state.db, body.server_id.as_deref()).await?;
    crate::tenancy::require_registry(&auth, &state.db, body.registry_id.as_deref()).await?;
    crate::tenancy::require_project(&auth, &state.db, &body.project_id).await?;
    body.validate()?;

    let container_id = body.container_id.trim().to_owned();
    let ctx = ServerContext::resolve(&state.db, body.server_id.as_deref()).await?;
    let inspected = ctx.docker().inspect_container(&container_id).await;
    ctx.close().await;
    let inspected = match inspected {
        Ok(inspected) => inspected,
        Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })) => {
            return Err(ApiError::NotFound(format!("container {container_id} not found")));
        }
        Err(e) => {
            return Err(ApiError::Upstream(format!(
                "failed to inspect container {container_id}: {e}"
            )));
        }
    };
    let Some(config) = inspected.config.as_ref() else {
        return Err(ApiError::Upstream(format!(
            "the daemon said nothing about the config of container {container_id}"
        )));
    };
    let Some(image) = config.image.as_deref().map(str::trim).filter(|i| !i.is_empty()) else {
        return Err(ApiError::Upstream(format!("container {container_id} names no image")));
    };
    if config.labels.as_ref().is_some_and(|labels| labels.contains_key(MANAGED_LABEL)) {
        return Err(ApiError::Conflict(format!(
            "container {container_id} is already managed by Oxploy"
        )));
    }
    let container_name =
        inspected.name.as_deref().unwrap_or_default().trim_start_matches('/').to_owned();

    // The application's environment, as a create request picks it.
    let envs = core::find_environments_by_project(&state.db, &body.project_id).await?;
    let environment_id = match body.environment_id.as_deref() {
        Some(requested) => envs
            .iter()
            .find(|e| e.environment_id == requested)
            .map(|e| e.environment_id.clone())
            .ok_or_else(|| ApiError::Validation {
                fields: HashMap::from([(
                    "environment_id".to_owned(),
                    vec![format!("environment {requested} is not in this project")],
                )]),
            })?,
        None => envs
            .iter()
            .find(|e| e.is_default)
            .or_else(|| envs.first())
            .map(|e| e.environment_id.clone())
            .ok_or_else(|| {
                ApiError::Internal(format!("no environment found for project {}", body.project_id))
            })?,
    };

    let name = body.name.clone().unwrap_or_else(|| container_name.clone());
    crate::tenancy::require_target_environment(&auth, &state.db, &environment_id, Action::Create)
        .await?;
    let app = core::create_application(&state.db, name.clone(), name, environment_id).await?;

    let mut skipped = Vec::new();
    let mut active: application::ActiveModel = app.clone().into();
    active.description = Set(body.description.clone());
    active.source_type = Set(SourceType::Docker);
    active.docker_image = Set(Some(image.to_owned()));
    active.application_status = Set(ApplicationStatus::Idle);
    active.server_id = Set(body.server_id.clone());
    active.registry_id = Set(body.registry_id.clone());
    // The adopted container's environment is stored sealed (P15.S03), as
    // every other write of the blob seals it.
    let env_key = state.encryption_key.as_deref().map(Vec::as_slice);
    active.env = Set(config
        .env
        .as_ref()
        .map(|env| oxploy_infra::db::services::env_var::seal_env_text(env_key, &env.join("\n")))
        .transpose()?);
    // The entrypoint is stored as one shell line, so only one that parses
    // back into the same words is taken.
    active.command = Set(config.entrypoint.as_ref().and_then(|entrypoint| {
        if entrypoint.is_empty() || !entrypoint.iter().all(|word| is_one_shell_word(word)) {
            skipped.push("entrypoint".to_owned());
            return None;
        }
        Some(entrypoint.join(" "))
    }));
    active.args = Set(config.cmd.as_ref().filter(|cmd| !cmd.is_empty()).map(|cmd| {
        serde_json::to_value(cmd).unwrap_or_else(|_| serde_json::Value::Array(Vec::new()))
    }));
    let labels: HashMap<String, String> = config
        .labels
        .iter()
        .flat_map(|labels| labels.iter())
        .filter(|(key, _)| !NOT_COPIED_LABEL_PREFIXES.iter().any(|prefix| key.starts_with(prefix)))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    active.custom_labels = Set(serde_json::to_value(&labels).ok());
    let app = match core::update_application(&state.db, active).await {
        Ok(app) => app,
        Err(e) => {
            let _ = core::delete_application(&state.db, &app.application_id).await;
            return Err(e.into());
        }
    };

    let adopted = match copy_ports_and_mounts(&state, &app, &inspected).await {
        Ok(adopted) => adopted,
        Err(e) => {
            let _ = core::delete_application(&state.db, &app.application_id).await;
            return Err(e);
        }
    };
    let mut adopted = adopted;
    adopted.skipped.splice(0..0, skipped);

    Ok(Json(serde_json::json!({
        "application": application_with_servers(&state.db, app).await?,
        "adopted": adopted,
    })))
}

/// Whether `word` survives being joined with spaces and split again by the
/// shell-word rules a deploy parses the command with.
fn is_one_shell_word(word: &str) -> bool {
    !word.is_empty()
        && word.chars().all(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '\\' | '$' | '`'))
}

/// The port and protocol of a binding key such as `80/tcp`.
fn split_port_key(key: &str) -> Option<(i32, ProtocolType)> {
    let (port, protocol) = key.split_once('/')?;
    let port = port.parse().ok()?;
    let protocol = match protocol {
        "udp" => ProtocolType::Udp,
        _ => ProtocolType::Tcp,
    };
    Some((port, protocol))
}

/// Write the container's published ports and its mounts as the application's.
async fn copy_ports_and_mounts(
    state: &AppState,
    app: &application::Model,
    inspected: &bollard::models::ContainerInspectResponse,
) -> Result<AdoptedContainer, ApiError> {
    use bollard::models::MountPointTypeEnum;

    let mut skipped = Vec::new();
    let application_id = app.application_id.clone();

    let publish_mode = if matches!(
        resolve_server_runtime_target(&state.db, app.server_id.as_deref()).await?,
        RuntimeTarget::Swarm
    ) {
        PublishModeType::Ingress
    } else {
        PublishModeType::Host
    };
    let mut ports = 0;
    let bindings = inspected.host_config.as_ref().and_then(|host| host.port_bindings.as_ref());
    for (key, bound) in bindings.into_iter().flat_map(|bindings| bindings.iter()) {
        let Some(bound) = bound else { continue };
        for binding in bound {
            // A binding with no host port is given one when the container
            // starts, which an application's port cannot say.
            let Some(host_port) = binding.host_port.as_deref().and_then(|p| p.parse::<i32>().ok())
            else {
                skipped.push(format!("port {key}: the daemon picks its host port"));
                continue;
            };
            let Some((target_port, protocol)) = split_port_key(key) else {
                skipped.push(format!("port {key}"));
                continue;
            };
            infra::create_port(
                &state.db,
                host_port,
                target_port,
                protocol,
                publish_mode,
                application_id.clone(),
            )
            .await?;
            ports += 1;
        }
    }

    let mut mounts = 0;
    for mount in inspected.mounts.iter().flatten() {
        let Some(path) = mount.destination.as_deref().filter(|p| !p.is_empty()) else {
            continue;
        };
        let (mount_type, host_path, volume_name) = match mount.typ {
            Some(MountPointTypeEnum::BIND) => {
                let Some(source) = mount.source.as_deref().filter(|s| !s.is_empty()) else {
                    skipped.push(format!("bind mount {path}: it names no host path"));
                    continue;
                };
                (MountType::Bind, Some(source.to_owned()), None)
            }
            Some(MountPointTypeEnum::VOLUME) => {
                let Some(name) = mount.name.as_deref().filter(|n| !n.is_empty()) else {
                    skipped.push(format!("volume mount {path}: the volume has no name"));
                    continue;
                };
                (MountType::Volume, None, Some(name.to_owned()))
            }
            _ => {
                skipped.push(format!("mount {path}: not a bind or a volume"));
                continue;
            }
        };
        infra::create_mount(
            &state.db,
            mount_type,
            ServiceType::Application,
            path.to_owned(),
            Some(application_id.clone()),
            None,
            host_path,
            volume_name,
            None,
            None,
        )
        .await?;
        mounts += 1;
    }

    let labels = inspected.config.as_ref().and_then(|c| c.labels.as_ref()).map_or(0, |labels| {
        labels
            .keys()
            .filter(|key| !NOT_COPIED_LABEL_PREFIXES.iter().any(|p| key.starts_with(p)))
            .count()
    });
    Ok(AdoptedContainer {
        container_id: inspected.id.clone().unwrap_or_default(),
        container_name: inspected
            .name
            .as_deref()
            .unwrap_or_default()
            .trim_start_matches('/')
            .to_owned(),
        ports,
        mounts,
        labels,
        skipped,
    })
}
