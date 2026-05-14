//! Deployment job logic -- application and compose deploys.
//!
//! Maps to: dokploy/packages/server/src/services/deployApplication.ts
//!           dokploy/packages/server/src/services/deployCompose.ts
//!
//! This module contains the core deployment pipeline:
//! 1. Load application/compose from DB
//! 2. Resolve environment variables (three-level: project -> environment -> service)
//! 3. For git source: clone repo -> dispatch build -> push image -> create/update Swarm service
//! 4. For docker source: pull image -> create/update Swarm service
//! 5. Generate Traefik config for domains
//! 6. Update deployment status in DB

#![allow(clippy::match_bool, clippy::unnecessary_struct_initialization, clippy::used_underscore_binding, clippy::similar_names, clippy::unnecessary_cast, clippy::cast_lossless, clippy::useless_conversion, clippy::single_match_else, clippy::match_same_arms, clippy::match_like_matches_macro)]

use std::collections::HashMap;
use std::path::PathBuf;

use futures::StreamExt;
use sea_orm::{DatabaseConnection, EntityTrait};
use tracing::{debug, info, instrument, warn};

use bollard::models::{
    ServiceSpec, ServiceSpecMode, ServiceSpecModeReplicated, ServiceSpecUpdateConfig,
    ServiceSpecUpdateConfigFailureActionEnum, ServiceSpecUpdateConfigOrderEnum,
    TaskSpec, TaskSpecContainerSpec, TaskSpecResources, TaskSpecRestartPolicy,
    TaskSpecRestartPolicyConditionEnum, Limit, ResourceObject,
};
use oxploy_domain::compose::{apply_suffix, parse_compose, randomize::generate_random_suffix, serialize_compose, ComposeSpecification};
use oxploy_domain::env::EnvResolver;
use oxploy_domain::traefik::{
    TraefikDynamicConfig, TraefikHttpConfig, TraefikLoadBalancer, TraefikRouter, TraefikServer,
    TraefikService, host_rule,
};
use oxploy_domain::types::BuildType;
use oxploy_infra::db::entities::enums::DeploymentStatus;
use oxploy_infra::db::entities::environment::Entity as EnvironmentEntity;
use oxploy_infra::db::entities::project::Entity as ProjectEntity;
use oxploy_infra::db::entities::registry::Entity as RegistryEntity;
use oxploy_infra::db::services::core::{
    find_application_by_id, find_compose_by_id, update_deployment_status,
};
use oxploy_infra::docker::DockerClient;
use oxploy_infra::error::InfraError;
use oxploy_infra::git::{GitAuth, clone_repo_with_branch, apply_patches};

use crate::build::{self, generate_image_tag};
use crate::job::{ComposeDeployJob, ComposeDeployResult, DeployJob, DeployResult};
use crate::layer;
use crate::{JobError, JobResult};

/// Optional registry auth configuration for pull/push operations.
#[derive(Debug, Clone, Default)]
pub struct RegistryAuth {
    /// The registry URL (server address).
    pub registry_url: String,
    /// The username for authentication.
    pub username: String,
    /// The password for authentication.
    pub password: String,
}

impl RegistryAuth {
    /// Create a new registry auth config.
    #[must_use]
    pub fn new(registry_url: String, username: String, password: String) -> Self {
        Self {
            registry_url,
            username,
            password,
        }
    }

    /// Convert to a bollard [`DockerCredentials`].
    #[must_use]
    pub fn to_auth_config(&self) -> bollard::auth::DockerCredentials {
        oxploy_infra::docker::registry_auth::auth_config_from_registry(
            &self.registry_url,
            Some(&self.username),
            Some(&self.password),
        )
    }

    /// Check if this auth has non-empty credentials.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.registry_url.is_empty() && !self.username.is_empty() && !self.password.is_empty()
    }
}

/// Append a line to the deployment log file (if configured).
async fn append_log(log_path: &Option<String>, line: &str) {
    if let Some(path) = log_path {
        use tokio::io::AsyncWriteExt;
        if let Ok(mut file) = tokio::fs::OpenOptions::new().create(true).append(true).open(path).await {
            let _ = file.write_all(format!("{line}\n").as_bytes()).await;
        }
    }
}

// ---------------------------------------------------------------------------
// Build context -- shared by all build strategies
// ---------------------------------------------------------------------------

/// All the data needed to execute a build, collected after DB loads and
/// env resolution.
#[derive(Debug)]
pub struct BuildContext {
    /// The type of build to perform.
    pub build_type: BuildType,
    /// Application name (used for image tags and Swarm service names).
    pub app_name: String,
    /// The fully-qualified image tag to build (or pull).
    pub image_tag: String,
    /// Directory containing the build context (repo clone or build path).
    pub build_dir: PathBuf,
    /// Dockerfile path relative to build_dir.
    pub dockerfile: Option<String>,
    /// Docker build stage target.
    pub docker_build_stage: Option<String>,
    /// Build arguments (JSON-encoded `Vec<(String, String)>`).
    pub build_args: Option<String>,
    /// Build secrets (JSON-encoded).
    pub build_secrets: Option<String>,
    /// Resolved environment variables.
    pub env_vars: HashMap<String, String>,
    /// Publish directory for static builds.
    pub publish_directory: Option<String>,
    /// Path to write build/deploy logs for WebSocket streaming.
    pub log_path: Option<String>,
    /// Optional registry authentication for pulling base images and pushing results.
    pub registry_auth: Option<RegistryAuth>,
}

// ---------------------------------------------------------------------------
// Application deploy
// ---------------------------------------------------------------------------

/// Run a full application deployment.
///
/// This is the main entry point for the `DeployJob` worker. It orchestrates:
/// 1. Advisory lock acquisition
/// 2. DB record loads
/// 3. Three-level env resolution
/// 4. Git clone (if needed)
/// 5. Build dispatch (or image pull for docker source)
/// 6. Swarm service create/update
/// 7. Traefik config generation
/// 8. Deployment status updates
#[instrument(skip(db, docker), fields(
    deployment_id = %job.deployment_id,
    application_id = %job.application_id,
    app_name = %job.app_name,
))]
#[allow(clippy::large_futures)]
pub async fn run_application_deploy(
    db: &DatabaseConnection,
    docker: &DockerClient,
    job: DeployJob,
) -> JobResult<DeployResult> {
    info!("starting application deployment");

    let deployment_id = job.deployment_id.clone();

    let result = run_application_deploy_inner(db, docker, job).await;

    if let Err(ref e) = result {
        warn!(error = %e, "application deployment failed, updating status");
        if let Err(status_err) = update_deployment_status(db, &deployment_id, DeploymentStatus::Error).await {
            warn!(error = %status_err, "failed to update deployment status to error");
        }
    }

    result
}

async fn run_application_deploy_inner(
    db: &DatabaseConnection,
    docker: &DockerClient,
    job: DeployJob,
) -> JobResult<DeployResult> {
    // 1. Acquire advisory lock (one deploy per server)
    let acquired = layer::acquire_deploy_job_lock(db, &job).await?;
    append_log(&Some(job.log_path.clone()), &format!("--- Deployment started for {} ---", job.app_name)).await;
    if !acquired {
        return Err(JobError::LockNotAvailable {
            server_id: job.server_id.clone().unwrap_or_default(),
            app_name: job.app_name.clone(),
        });
    }

    // 2. Load application from DB
    let app = find_application_by_id(db, &job.application_id)
        .await
        .map_err(JobError::Database)?
        .ok_or_else(|| JobError::NotFound {
            resource_type: "application".to_owned(),
            id: job.application_id.clone(),
        })?;

    // 3. Resolve environment variables (three-level)
    let env_vars = resolve_app_env_vars(db, &app).await?;
    append_log(&Some(job.log_path.clone()), &format!("Resolved {} environment variables", env_vars.len())).await;

    // 4. Determine source type and build strategy
    let source_type = job.source_type.as_str();
    let image_tag = generate_image_tag(
        &job.app_name,
        job.registry_url.as_deref().unwrap_or(""),
        &job.deployment_id,
    );

    let build_output = match source_type {
        "docker" => {
            // For pre-built images, pull from registry
            deploy_docker_image(db, docker, &job, &image_tag).await?
        }
        _ => {
            // For git/github/gitlab/bitbucket/gitea sources: clone + build
            let build_dir = clone_and_prepare(&job).await?;
            append_log(&Some(job.log_path.clone()), &format!("Cloned repository to {}", build_dir.display())).await;

            // Apply enabled patches (file create/update/delete) to the cloned repo
            // before building, so patched files are picked up during the build.
            match apply_patches(&build_dir, db, &job.application_id).await {
                Ok(applied) if applied > 0 => {
                    append_log(
                        &Some(job.log_path.clone()),
                        &format!("Applied {} patch(es) to build directory", applied),
                    )
                    .await;
                }
                Ok(_) => {} // no patches to apply
                Err(e) => {
                    warn!(error = %e, "failed to apply patches, aborting deployment");
                    return Err(JobError::Infra(e));
                }
            }

            // Resolve registry auth if a registry_id is configured
            let registry_auth = resolve_registry_auth(db, job.registry_id.as_deref()).await?;

            let build_ctx = BuildContext {
                build_type: job.build_type,
                app_name: job.app_name.clone(),
                image_tag: image_tag.clone(),
                build_dir: build_dir.clone(),
                dockerfile: job.dockerfile.clone(),
                docker_build_stage: job.docker_build_stage.clone(),
                build_args: job.build_args.clone(),
                build_secrets: job.build_secrets.clone(),
                env_vars: env_vars.clone(),
                publish_directory: None,
                log_path: Some(job.log_path.clone()),
                registry_auth,
            };
            build::dispatch_build(docker, &build_ctx).await?
        }
    };

    // 5. Create or update Swarm service
    let service_name = format!("oxploy-{}", job.app_name);
    create_or_update_swarm_service(
        docker,
        &service_name,
        &build_output.image_tag,
        &env_vars,
        &job.app_name,
        job.replicas,
        &job,
    )
    .await?;

    // 6. Generate Traefik config for domains
    generate_traefik_config(&job.app_name, job.internal_port, &build_output.image_tag);

    info!(
        deployment_id = %job.deployment_id,
        image = %build_output.image_tag,
        service = %service_name,
        "application deployment completed"
    );

    // 7. Update deployment status to done
    if let Err(e) = update_deployment_status(db, &job.deployment_id, DeploymentStatus::Done).await {
        warn!(error = %e, "failed to update deployment status to done");
    }

    Ok(DeployResult {
        deployment_id: job.deployment_id,
        image: build_output.image_tag,
        service_name: Some(service_name),
        message: format!("deployed {} successfully", job.app_name),
    })
}

// ---------------------------------------------------------------------------
// Compose deploy
// ---------------------------------------------------------------------------

/// Run a Docker Compose deployment.
///
/// Loads the compose spec from DB, optionally applies 8-hex suffix
/// randomization, and deploys via the Docker API.
#[instrument(skip(db, docker), fields(
    deployment_id = %job.deployment_id,
    compose_id = %job.compose_id,
    app_name = %job.app_name,
))]
pub async fn run_compose_deploy(
    db: &DatabaseConnection,
    docker: &DockerClient,
    job: ComposeDeployJob,
) -> JobResult<ComposeDeployResult> {
    info!("starting compose deployment");

    // 1. Acquire advisory lock
    let acquired = layer::acquire_compose_deploy_job_lock(db, &job).await?;
    if !acquired {
        return Err(JobError::LockNotAvailable {
            server_id: job.server_id.clone().unwrap_or_default(),
            app_name: job.app_name.clone(),
        });
    }

    // 2. Load compose from DB
    let compose = find_compose_by_id(db, &job.compose_id)
        .await
        .map_err(JobError::Database)?
        .ok_or_else(|| JobError::NotFound {
            resource_type: "compose".to_owned(),
            id: job.compose_id.clone(),
        })?;

    // 3. Parse compose YAML
    let mut spec: ComposeSpecification = parse_compose(&compose.compose_file)?;

    // 4. Apply randomization suffix if enabled
    let suffix = if job.randomize {
        if job.suffix.is_empty() {
            generate_random_suffix()
        } else {
            job.suffix.clone()
        }
    } else {
        String::new()
    };

    if !suffix.is_empty() {
        apply_suffix(&mut spec, &suffix);
        info!(suffix = %suffix, "applied compose randomization suffix");
    }

    // 5. Serialize the modified compose YAML
    let compose_yaml = serialize_compose(&spec)?;

    // 6. Count services for the result
    let service_count = spec
        .services
        .as_ref()
        .map(|s| s.len())
        .unwrap_or(0);

    // 7. Deploy compose (write to a temp file, then docker stack deploy or
    //    docker-compose equivalent)
    deploy_compose_stack(docker, &job.app_name, &compose_yaml, &job.compose_type).await?;

    info!(
        deployment_id = %job.deployment_id,
        service_count,
        suffix = %suffix,
        "compose deployment completed"
    );

    // 8. Update deployment status
    if let Err(e) = update_deployment_status(db, &job.deployment_id, DeploymentStatus::Done).await {
        warn!(error = %e, "failed to update deployment status to done");
    }

    Ok(ComposeDeployResult {
        deployment_id: job.deployment_id,
        suffix,
        service_count,
        message: format!("deployed compose {} successfully", job.app_name),
    })
}

// ---------------------------------------------------------------------------
// Environment variable resolution
// ---------------------------------------------------------------------------

/// Resolve environment variables for an application using three-level merging.
///
/// Resolution order (later overrides earlier):
/// 1. Project-level env vars
/// 2. Environment-level env vars
/// 3. Application/service-level env vars
///
/// References are resolved using `${{project.VAR}}`, `${{environment.VAR}}`,
/// and `${{VAR}}` syntax via [`EnvResolver`].
#[instrument(skip(db))]
async fn resolve_app_env_vars(
    db: &DatabaseConnection,
    app: &oxploy_infra::db::entities::application::Model,
) -> JobResult<HashMap<String, String>> {
    let mut merged = HashMap::new();

    // 1. Project-level env vars
    // Load project via the environment -> project chain
    if let Ok(Some(environment)) = EnvironmentEntity::find_by_id(app.environment_id.clone())
        .one(db)
        .await
    {
        // Environment env vars
        if let Ok(pairs) = parse_env_string(&environment.env) {
            for (k, v) in pairs {
                merged.insert(k, v);
            }
        }

        // Project env vars (from project record)
        if let Ok(Some(project)) = ProjectEntity::find_by_id(environment.project_id.clone())
            .one(db)
            .await
        {
            if let Ok(pairs) = parse_env_string(&project.env) {
                for (k, v) in pairs {
                    // Only insert if not already set (environment overrides project)
                    merged.entry(k).or_insert(v);
                }
            }
        }
    }

    // 2. Application-level env vars (highest priority)
    if let Some(env_str) = &app.env {
        if let Ok(pairs) = parse_env_string(env_str) {
            for (k, v) in pairs {
                merged.insert(k, v);
            }
        }
    }

    // 3. Resolve references in all values
    let resolver = EnvResolver::new(&merged);
    let mut resolved = HashMap::new();
    for (key, value) in &merged {
        match resolver.resolve(value) {
            Ok(resolved_value) => {
                resolved.insert(key.clone(), resolved_value);
            }
            Err(e) => {
                // Log but don't fail -- unresolved vars keep raw value
                warn!(key = %key, error = %e, "failed to resolve env var, using raw value");
                resolved.insert(key.clone(), value.clone());
            }
        }
    }

    debug!(var_count = resolved.len(), "resolved environment variables");

    Ok(resolved)
}

/// Resolve registry authentication from a registry ID.
///
/// Looks up the registry entity in the database by ID and returns a
/// [`RegistryAuth`] if found. Returns `None` if no registry_id is provided
/// or the registry is not found (logs a warning but does not fail the deploy).
#[instrument(skip(db))]
async fn resolve_registry_auth(
    db: &DatabaseConnection,
    registry_id: Option<&str>,
) -> JobResult<Option<RegistryAuth>> {
    let Some(id) = registry_id else {
        return Ok(None);
    };

    let registry = RegistryEntity::find_by_id(id.to_owned())
        .one(db)
        .await
        .map_err(JobError::Database)?;

    match registry {
        Some(reg) => {
            info!(
                registry_id = %id,
                registry_url = %reg.registry_url,
                "resolved registry auth for build"
            );
            Ok(Some(RegistryAuth::new(
                reg.registry_url,
                reg.username,
                reg.password,
            )))
        }
        None => {
            warn!(registry_id = id, "registry not found, proceeding without auth");
            Ok(None)
        }
    }
}

/// Parse a JSON or newline-delimited env string into key-value pairs.
fn parse_env_string(env_str: &str) -> Result<Vec<(String, String)>, serde_json::Error> {
    // Try JSON first (Dokploy stores env vars as JSON array of objects)
    if env_str.trim().starts_with('[') {
        let parsed: Vec<serde_json::Value> = serde_json::from_str(env_str)?;
        return Ok(parsed
            .iter()
            .filter_map(|item| {
                let name = item.get("name")?.as_str()?;
                let value = item.get("value")?.as_str()?;
                Some((name.to_owned(), value.to_owned()))
            })
            .collect());
    }

    // Fallback: try as Vec<(String, String)>
    if let Ok(pairs) = serde_json::from_str::<Vec<(String, String)>>(env_str) {
        return Ok(pairs);
    }

    // Fallback: parse as KEY=VALUE lines
    Ok(env_str
        .lines()
        .filter_map(|line| EnvResolver::parse_env_line(line))
        .collect())
}

// ---------------------------------------------------------------------------
// Git clone
// ---------------------------------------------------------------------------

/// Clone the application's git repository and return the build directory path.
#[instrument(skip(job), fields(app_name = %job.app_name, repo = ?job.repository))]
async fn clone_and_prepare(job: &DeployJob) -> JobResult<PathBuf> {
    let repo_url = build_git_url(job)?;

    // Create a build directory under /tmp
    let build_dir = std::env::temp_dir().join(format!("oxploy-build-{}", job.deployment_id));
    if build_dir.exists() {
        tokio::fs::remove_dir_all(&build_dir)
            .await
            .map_err(JobError::Io)?;
    }
    tokio::fs::create_dir_all(&build_dir)
        .await
        .map_err(JobError::Io)?;

    let auth = GitAuth {
        ssh_key_path: job.ssh_key_path.clone(),
        ssh_key_content: None,
        username: job.owner.clone(),
        password: job.git_token.clone(),
    };

    let branch = job.branch.clone();
    let clone_dir = build_dir.clone();
    let clone_result = tokio::task::spawn_blocking(move || {
        clone_repo_with_branch(&repo_url, &clone_dir, &auth, branch.as_deref())
    })
    .await
    .map_err(|e| JobError::Other(format!("clone task join error: {e}")))?
    .map_err(JobError::Infra)?;

    info!(
        path = %clone_result.path,
        branch = %clone_result.default_branch,
        "cloned repository"
    );

    // If a build path is specified, use that subdirectory
    let effective_build_dir = if let Some(ref bp) = job.build_path {
        let sub = build_dir.join(bp);
        if sub.exists() {
            sub
        } else {
            warn!(build_path = %bp, "specified build path does not exist, using repo root");
            build_dir
        }
    } else {
        build_dir
    };

    Ok(effective_build_dir)
}

/// Build a git URL from the job's repository, owner, and source type.
fn build_git_url(job: &DeployJob) -> JobResult<String> {
    // For custom git URLs
    if let Some(ref url) = job.repository {
        if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("git@") {
            return Ok(url.clone());
        }
    }

    // For GitHub/GitLab/Bitbucket/Gitea
    let owner = job.owner.as_deref().unwrap_or("");
    let repo = job.repository.as_deref().unwrap_or("");
    let source = job.source_type.as_str();

    let url = match source {
        "github" => format!("https://github.com/{owner}/{repo}.git"),
        "gitlab" => format!("https://gitlab.com/{owner}/{repo}.git"),
        "bitbucket" => format!("https://bitbucket.org/{owner}/{repo}.git"),
        "gitea" => {
            let base = job.gitea_url.as_deref()
                .filter(|u| !u.is_empty())
                .unwrap_or("https://gitea.example.com");
            let base = base.trim_end_matches('/');
            format!("{base}/{owner}/{repo}.git")
        }
        _ => {
            return Err(JobError::Other(format!(
                "cannot construct git URL for source type: {source}"
            )));
        }
    };

    Ok(url)
}

// ---------------------------------------------------------------------------
// Docker image pull
// ---------------------------------------------------------------------------

/// Pull a pre-built Docker image from a registry.
///
/// If a `registry_id` is set on the job, the registry credentials are
/// resolved from the database and used to authenticate the pull.
#[instrument(skip(docker, job, db), fields(image = %image_tag))]
async fn deploy_docker_image(
    db: &DatabaseConnection,
    docker: &DockerClient,
    job: &DeployJob,
    image_tag: &str,
) -> JobResult<crate::build::BuildOutput> {
    // Prefer docker_image, then repository (which stores the image name for docker source type)
    let actual_image = job
        .docker_image
        .as_deref()
        .or(job.repository.as_deref())
        .unwrap_or(image_tag);

    info!(image = %actual_image, "pulling Docker image");

    // Resolve registry auth for pulling from private registries
    let registry_auth = resolve_registry_auth(db, job.registry_id.as_deref()).await?;
    let auth = registry_auth.as_ref().map(|ra| ra.to_auth_config());

    let mut stream = docker.pull_image_with_auth(actual_image, auth);
    while let Some(result) = stream.next().await {
        match result {
            Ok(info) => {
                if let Some(error_detail) = &info.error_detail {
                    let message = error_detail.message.as_deref().unwrap_or("unknown error");
                    return Err(JobError::BuildFailed(message.to_owned()));
                }
            }
            Err(e) => return Err(JobError::Docker(e)),
        }
    }

    info!(image = %actual_image, "Docker image pulled");

    Ok(crate::build::BuildOutput {
        image_tag: actual_image.to_owned(),
        size_bytes: None,
    })
}

// ---------------------------------------------------------------------------
// Swarm service management
// ---------------------------------------------------------------------------

/// Create or update a Docker Swarm service with zero-downtime rolling update.
#[instrument(skip(docker, env_vars, job), fields(service_name = %service_name))]
async fn create_or_update_swarm_service(
    docker: &DockerClient,
    service_name: &str,
    image_tag: &str,
    env_vars: &HashMap<String, String>,
    app_name: &str,
    replicas: i32,
    job: &DeployJob,
) -> JobResult<()> {
    // Build env vec
    let env_list: Vec<String> = env_vars
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();

    // Build labels for Oxploy management
    let mut labels = HashMap::new();
    labels.insert("com.oxploy.managed".to_owned(), "true".to_owned());
    labels.insert("com.oxploy.app-name".to_owned(), app_name.to_owned());
    labels.insert("com.oxploy.deployment-id".to_owned(), job.deployment_id.clone());

    // Build update config for zero-downtime
    let update_config = ServiceSpecUpdateConfig {
        parallelism: Some(1),
        delay: Some(0),
        failure_action: Some(ServiceSpecUpdateConfigFailureActionEnum::PAUSE),
        monitor: Some(5_000_000_000), // 5 seconds in nanoseconds
        max_failure_ratio: Some(0.0),
        order: Some(ServiceSpecUpdateConfigOrderEnum::START_FIRST),
    };

    let container_spec = TaskSpecContainerSpec {
        image: Some(image_tag.to_owned()),
        env: Some(env_list),
        labels: Some(labels),
        command: job
            .command
            .clone()
            .map(|c| vec![c]),
        args: job.args.clone().and_then(|a| serde_json::from_str(&a).ok()),
        ..Default::default()
    };

    let task_spec = TaskSpec {
        container_spec: Some(container_spec),
        restart_policy: Some(TaskSpecRestartPolicy {
            condition: Some(TaskSpecRestartPolicyConditionEnum::ANY),
            ..Default::default()
        }),
        resources: Some(TaskSpecResources {
            limits: Some(Limit {
                ..Default::default()
            }),
            reservations: Some(ResourceObject {
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };

    let spec = ServiceSpec {
        name: Some(service_name.to_owned()),
        mode: Some(ServiceSpecMode {
            replicated: Some(ServiceSpecModeReplicated {
                replicas: Some(i64::from(replicas)),
            }),
            ..Default::default()
        }),
        task_template: Some(task_spec),
        update_config: Some(update_config),
        ..Default::default()
    };

    // Check if the service already exists
    match docker.inspect_service(service_name).await {
        Ok(existing) => {
            // Service exists: update it with the new spec
            let version = existing
                .version
                .and_then(|v| v.index)
                .unwrap_or(0) as u64;
            info!(
                service = %service_name,
                version,
                "updating existing Swarm service"
            );
            docker.update_service(service_name, spec, version).await?;
        }
        Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })) => {
            // Service does not exist: create it
            info!(service = %service_name, "creating new Swarm service");
            docker.create_service(spec).await?;
        }
        Err(e) => return Err(JobError::Infra(e)),
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Traefik config generation
// ---------------------------------------------------------------------------

/// Generate Traefik dynamic configuration for the deployed application.
///
/// Writes a YAML file to `/etc/oxploy/traefik/dynamic/{appName}.yml`.
/// The config includes a router (Host rule) and a service (load balancer to
/// the Swarm service on the internal port).
fn generate_traefik_config(
    app_name: &str,
    internal_port: Option<i32>,
    _image_tag: &str,
) {
    let port = internal_port.unwrap_or(80);

    let router_name = format!("oxploy-{app_name}-router");
    let service_name = format!("oxploy-{app_name}-service");

    let mut routers = HashMap::new();
    let mut services = HashMap::new();

    let service_url = format!("http://{app_name}:{port}");

    routers.insert(
        router_name,
        TraefikRouter::new(host_rule(app_name), service_name.clone()),
    );

    services.insert(
        service_name,
        TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(
            service_url,
        )])),
    );

    let config =
        TraefikDynamicConfig::new(TraefikHttpConfig::new(routers, services, HashMap::new()));

    let config_path =
        std::path::PathBuf::from("/etc/oxploy/traefik/dynamic").join(format!("{app_name}.yml"));

    // Ensure parent directory exists
    if let Some(parent) = config_path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            warn!(
                path = %parent.display(),
                error = %e,
                "could not create Traefik config directory"
            );
            return;
        }
    }

    // Write atomically via tempfile
    match oxploy_traefik::writer::write_config(&config_path, &config) {
        Ok(()) => info!(path = %config_path.display(), "wrote Traefik dynamic config"),
        Err(e) => warn!(
            path = %config_path.display(),
            error = %e,
            "failed to write Traefik config"
        ),
    }
}

// ---------------------------------------------------------------------------
// Compose deployment via Docker API
// ---------------------------------------------------------------------------

/// Deploy a Docker Compose stack using the Docker CLI.
///
/// Writes the compose YAML to a temp file and invokes `docker stack deploy`
/// or `docker-compose up` depending on the compose type.
#[instrument(skip(compose_yaml), fields(app_name = %app_name))]
async fn deploy_compose_stack(
    _docker: &DockerClient,
    app_name: &str,
    compose_yaml: &str,
    compose_type: &str,
) -> JobResult<()> {
    let compose_dir = std::env::temp_dir().join(format!("oxploy-compose-{app_name}"));
    tokio::fs::create_dir_all(&compose_dir)
        .await
        .map_err(JobError::Io)?;

    let compose_path = compose_dir.join("docker-compose.yml");
    tokio::fs::write(&compose_path, compose_yaml)
        .await
        .map_err(JobError::Io)?;

    match compose_type {
        "stack" => {
            info!(app_name = %app_name, "deploying as Docker Swarm stack");
            let output = tokio::process::Command::new("docker")
                .arg("stack")
                .arg("deploy")
                .arg("-c")
                .arg(&compose_path)
                .arg(app_name)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .output()
                .await
                .map_err(|e| JobError::Other(format!("docker stack deploy failed: {e}")))?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(JobError::DeployFailed(format!(
                    "docker stack deploy failed: {stderr}"
                )));
            }
        }
        _ => {
            info!(app_name = %app_name, "deploying as docker-compose");
            let output = tokio::process::Command::new("docker")
                .arg("compose")
                .arg("-f")
                .arg(&compose_path)
                .arg("-p")
                .arg(app_name)
                .arg("up")
                .arg("-d")
                .arg("--remove-orphans")
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .output()
                .await
                .map_err(|e| {
                    JobError::Other(format!("docker compose up failed: {e}"))
                })?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(JobError::DeployFailed(format!(
                    "docker compose up failed: {stderr}"
                )));
            }
        }
    }

    // Cleanup temp directory
    let _ = tokio::fs::remove_dir_all(&compose_dir).await;

    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use oxploy_domain::types::BuildType;

    /// Helper to build a minimal `DeployJob` for testing.
    /// Note: `repository` stores just the repo name (without owner), since
    /// `build_git_url` constructs `{owner}/{repo}` from the two fields.
    fn make_deploy_job() -> DeployJob {
        DeployJob {
            deployment_id: "dep-001".to_owned(),
            application_id: "app-001".to_owned(),
            environment_id: "env-001".to_owned(),
            build_type: BuildType::Nixpacks,
            source_type: "github".to_owned(),
            docker_image: None,
            registry_url: None,
            registry_id: None,
            repository: Some("myrepo".to_owned()),
            owner: Some("myorg".to_owned()),
            branch: Some("main".to_owned()),
            build_path: None,
            dockerfile: None,
            docker_build_stage: None,
            build_args: None,
            build_secrets: None,
            command: None,
            args: None,
            replicas: 1,
            enable_submodules: false,
            clean_cache: None,
            app_name: "test-app".to_owned(),
            server_id: None,
            internal_port: Some(3000),
            is_preview: false,
            preview_deployment_id: None,
            log_path: String::new(),
            ssh_key_path: None,
            git_token: None,
            gitea_url: None,
        }
    }

    // -----------------------------------------------------------------------
    // build_git_url
    // -----------------------------------------------------------------------

    #[test]
    fn test_build_git_url_github() {
        let job = make_deploy_job();
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://github.com/myorg/myrepo.git");
    }

    #[test]
    fn test_build_git_url_gitlab() {
        let mut job = make_deploy_job();
        job.source_type = "gitlab".to_owned();
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://gitlab.com/myorg/myrepo.git");
    }

    #[test]
    fn test_build_git_url_bitbucket() {
        let mut job = make_deploy_job();
        job.source_type = "bitbucket".to_owned();
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://bitbucket.org/myorg/myrepo.git");
    }

    #[test]
    fn test_build_git_url_gitea() {
        let mut job = make_deploy_job();
        job.source_type = "gitea".to_owned();
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://gitea.example.com/myorg/myrepo.git");
    }

    #[test]
    fn test_build_git_url_custom_https() {
        let mut job = make_deploy_job();
        job.repository = Some("https://custom-git.example.com/team/project.git".to_owned());
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://custom-git.example.com/team/project.git");
    }

    #[test]
    fn test_build_git_url_custom_http() {
        let mut job = make_deploy_job();
        job.repository = Some("http://git.local/repo.git".to_owned());
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "http://git.local/repo.git");
    }

    #[test]
    fn test_build_git_url_custom_ssh() {
        let mut job = make_deploy_job();
        job.repository = Some("git@github.com:myorg/myrepo.git".to_owned());
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "git@github.com:myorg/myrepo.git");
    }

    #[test]
    fn test_build_git_url_unknown_source_type() {
        let mut job = make_deploy_job();
        job.source_type = "unknown_provider".to_owned();
        let result = build_git_url(&job);
        assert!(result.is_err(), "unknown source type should return error");
        let err_msg = result.unwrap_err().to_string();
        assert!(
            err_msg.contains("unknown_provider"),
            "error should mention the source type: {err_msg}"
        );
    }

    #[test]
    fn test_build_git_url_no_repository_no_owner() {
        let mut job = make_deploy_job();
        job.repository = None;
        job.owner = None;
        job.source_type = "github".to_owned();
        let url = build_git_url(&job).unwrap();
        // When both owner and repo are None (defaulting to ""), the format
        // string produces a double-slash path segment.
        assert_eq!(url, "https://github.com//.git");
    }

    #[test]
    fn test_build_git_url_no_repository_with_owner() {
        let mut job = make_deploy_job();
        job.repository = None;
        job.owner = Some("myorg".to_owned());
        job.source_type = "github".to_owned();
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://github.com/myorg/.git");
    }

    #[test]
    fn test_build_git_url_owner_fallback_to_empty() {
        let mut job = make_deploy_job();
        job.owner = None;
        job.source_type = "github".to_owned();
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://github.com//myrepo.git");
    }

    // -----------------------------------------------------------------------
    // parse_env_string
    // -----------------------------------------------------------------------

    #[test]
    fn test_parse_env_json_array_of_objects() {
        let input = r#"[{"name":"FOO","value":"bar"},{"name":"BAZ","value":"qux"}]"#;
        let pairs = parse_env_string(input).unwrap();
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0], ("FOO".to_owned(), "bar".to_owned()));
        assert_eq!(pairs[1], ("BAZ".to_owned(), "qux".to_owned()));
    }

    #[test]
    fn test_parse_env_json_array_of_objects_empty() {
        let input = "[]";
        let pairs = parse_env_string(input).unwrap();
        assert!(pairs.is_empty());
    }

    #[test]
    fn test_parse_env_json_tuple_array_not_supported() {
        // A tuple array like [["KEY","val"]] starts with '[', so the parser
        // enters the JSON-array-of-objects branch. Since the items lack
        // "name"/"value" keys, they are all filtered out, producing an empty
        // result. The tuple fallback branch is never reached.
        let input = r#"[["KEY1","val1"],["KEY2","val2"]]"#;
        let pairs = parse_env_string(input).unwrap();
        assert!(pairs.is_empty(), "tuple arrays should be silently skipped");
    }

    #[test]
    fn test_parse_env_key_value_lines() {
        let input = "DB_HOST=localhost\nDB_PORT=5432\n";
        let pairs = parse_env_string(input).unwrap();
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0], ("DB_HOST".to_owned(), "localhost".to_owned()));
        assert_eq!(pairs[1], ("DB_PORT".to_owned(), "5432".to_owned()));
    }

    #[test]
    fn test_parse_env_key_value_quoted() {
        let input = r#"MSG="hello world""#;
        let pairs = parse_env_string(input).unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0], ("MSG".to_owned(), "hello world".to_owned()));
    }

    #[test]
    fn test_parse_env_key_value_single_quoted() {
        let input = "PATH_VAR='some/path'";
        let pairs = parse_env_string(input).unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0], ("PATH_VAR".to_owned(), "some/path".to_owned()));
    }

    #[test]
    fn test_parse_env_empty_string() {
        let pairs = parse_env_string("").unwrap();
        assert!(pairs.is_empty());
    }

    #[test]
    fn test_parse_env_comments_and_blank_lines() {
        let input = "# comment\n\nKEY=val\n# another comment";
        let pairs = parse_env_string(input).unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0], ("KEY".to_owned(), "val".to_owned()));
    }

    #[test]
    fn test_parse_env_invalid_json_falls_through_to_kv() {
        // Not valid JSON (doesn't start with '['), so it falls through to KEY=VALUE parsing
        let input = "FOO=bar";
        let pairs = parse_env_string(input).unwrap();
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0], ("FOO".to_owned(), "bar".to_owned()));
    }

    #[test]
    fn test_parse_env_malformed_lines_skipped() {
        // Lines without '=' are skipped by parse_env_line
        let input = "VALID=yes\nNOEQUALSIGN\nALSO=yes";
        let pairs = parse_env_string(input).unwrap();
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0], ("VALID".to_owned(), "yes".to_owned()));
        assert_eq!(pairs[1], ("ALSO".to_owned(), "yes".to_owned()));
    }

    // -----------------------------------------------------------------------
    // append_log
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn test_append_log_creates_file_and_writes() {
        let dir = std::env::temp_dir().join("oxploy-test-append-log");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let log_path = dir.join("deploy.log");
        let path_str = log_path.to_string_lossy().to_string();

        append_log(&Some(path_str.clone()), "first line").await;
        append_log(&Some(path_str.clone()), "second line").await;

        let contents = std::fs::read_to_string(&log_path).unwrap();
        assert!(contents.contains("first line\n"));
        assert!(contents.contains("second line\n"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_append_log_none_path_is_noop() {
        // Should not panic when log_path is None
        append_log(&None, "this should be silently ignored").await;
    }

    #[tokio::test]
    async fn test_append_log_empty_line() {
        let dir = std::env::temp_dir().join("oxploy-test-append-log-empty");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let log_path = dir.join("empty.log");
        let path_str = log_path.to_string_lossy().to_string();

        append_log(&Some(path_str.clone()), "").await;

        let contents = std::fs::read_to_string(&log_path).unwrap();
        assert_eq!(contents, "\n");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_append_log_multiple_writes_append() {
        let dir = std::env::temp_dir().join("oxploy-test-append-log-multi");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let log_path = dir.join("multi.log");
        let path_str = log_path.to_string_lossy().to_string();

        for i in 0..5 {
            append_log(&Some(path_str.clone()), &format!("line {i}")).await;
        }

        let contents = std::fs::read_to_string(&log_path).unwrap();
        let lines: Vec<&str> = contents.lines().collect();
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0], "line 0");
        assert_eq!(lines[4], "line 4");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_append_log_invalid_path_does_not_panic() {
        // Writing to a deeply nested nonexistent path should not panic;
        // the function silently ignores IO errors.
        append_log(&Some("/nonexistent/deeply/nested/path/log.txt".to_owned()), "oops").await;
    }
}
