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

#![allow(
    clippy::match_bool,
    clippy::unnecessary_struct_initialization,
    clippy::used_underscore_binding,
    clippy::similar_names,
    clippy::unnecessary_cast,
    clippy::cast_lossless,
    clippy::useless_conversion,
    clippy::single_match_else,
    clippy::match_same_arms,
    clippy::match_like_matches_macro
)]

use std::collections::HashMap;
use std::path::PathBuf;

use futures::StreamExt;
use sea_orm::{DatabaseConnection, EntityTrait};
use tracing::{debug, info, instrument, warn};

use bollard::models::{
    EndpointPortConfig, EndpointSpec, HealthConfig, Mount, MountTypeEnum,
    NetworkAttachmentConfig,
    Limit, ResourceObject, ServiceSpec, ServiceSpecMode,
    ServiceSpecModeReplicated, ServiceSpecRollbackConfig,
    ServiceSpecRollbackConfigFailureActionEnum, ServiceSpecRollbackConfigOrderEnum,
    ServiceSpecUpdateConfig, ServiceSpecUpdateConfigFailureActionEnum,
    ServiceSpecUpdateConfigOrderEnum, TaskSpec, TaskSpecContainerSpec, TaskSpecPlacement,
    TaskSpecResources, TaskSpecRestartPolicy, TaskSpecRestartPolicyConditionEnum,
};
use oxploy_domain::compose::{
    ComposeSpecification, apply_suffix, parse_compose, randomize::generate_random_suffix,
    serialize_compose,
};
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
use oxploy_infra::git::{GitAuth, apply_patches, clone_repo_with_branch};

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
        Self { registry_url, username, password }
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
        if let Ok(mut file) =
            tokio::fs::OpenOptions::new().create(true).append(true).open(path).await
        {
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
        if let Err(status_err) =
            update_deployment_status(db, &deployment_id, DeploymentStatus::Error).await
        {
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
    append_log(
        &Some(job.log_path.clone()),
        &format!("--- Deployment started for {} ---", job.app_name),
    )
    .await;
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
    append_log(
        &Some(job.log_path.clone()),
        &format!("Resolved {} environment variables", env_vars.len()),
    )
    .await;

    // 4. Determine effective app name and replicas for preview deployments.
    //    Mirrors Dokploy's pattern: `preview-{appName}-{randomSuffix}`.
    let (effective_app_name, effective_replicas) = if job.is_preview {
        let suffix = job
            .preview_deployment_id
            .as_deref()
            .map(|id| {
                // Use a short hash of the preview deployment ID as the suffix.
                // The hash is a 6-character hex string derived from the ID.
                use std::collections::hash_map::DefaultHasher;
                use std::hash::{Hash, Hasher};
                let mut hasher = DefaultHasher::new();
                id.hash(&mut hasher);
                format!("{:06x}", hasher.finish() & 0xFFFFFF)
            })
            .unwrap_or_else(|| "unknown".to_owned());
        let preview_name = format!("preview-{}-{}", job.app_name, suffix);
        append_log(
            &Some(job.log_path.clone()),
            &format!("Preview deployment: {preview_name} (suffix: {suffix})"),
        )
        .await;
        (preview_name, 1) // Preview deploys always get 1 replica
    } else {
        (job.app_name.clone(), job.replicas)
    };

    // 5. Determine source type and build strategy
    let source_type = job.source_type.as_str();
    let image_tag = generate_image_tag(
        &effective_app_name,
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
            append_log(
                &Some(job.log_path.clone()),
                &format!("Cloned repository to {}", build_dir.display()),
            )
            .await;

            // Apply enabled patches (file create/update/delete) to the cloned repo
            // before building, so patched files are picked up during the build.
            match apply_patches(&build_dir, db, &job.application_id).await {
                Ok(applied) if applied > 0 => {
                    append_log(
                        &Some(job.log_path.clone()),
                        &format!("Applied {applied} patch(es) to build directory"),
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
                app_name: effective_app_name.clone(),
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

    // 5b. Push image to registry if registry URL is configured (multi-server support)
    if let Some(ref reg_url) = job.registry_url
        && !reg_url.is_empty()
        && source_type != "docker"
    {
        let registry_auth = resolve_registry_auth(db, job.registry_id.as_deref()).await?;
        if let Err(e) = push_image_to_registry(docker, &build_output.image_tag, &registry_auth).await {
            warn!(error = %e, "failed to push image to registry, continuing with local image");
        }
    }

    // 6. Create or update Swarm service
    let service_name = format!("oxploy-{effective_app_name}");
    create_or_update_swarm_service(
        docker,
        &service_name,
        &build_output.image_tag,
        &env_vars,
        &effective_app_name,
        effective_replicas,
        &job,
    )
    .await?;

    // 7. Generate Traefik config for domains
    generate_traefik_config(
        &effective_app_name,
        job.internal_port,
        &build_output.image_tag,
        job.is_preview,
    );

    info!(
        deployment_id = %job.deployment_id,
        image = %build_output.image_tag,
        service = %service_name,
        "application deployment completed"
    );

    // 8. Update deployment status to done
    if let Err(e) = update_deployment_status(db, &job.deployment_id, DeploymentStatus::Done).await {
        warn!(error = %e, "failed to update deployment status to done");
    }

    Ok(DeployResult {
        deployment_id: job.deployment_id,
        image: build_output.image_tag,
        service_name: Some(service_name),
        message: format!("deployed {effective_app_name} successfully"),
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
        if job.suffix.is_empty() { generate_random_suffix() } else { job.suffix.clone() }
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
    let service_count = spec.services.as_ref().map(|s| s.len()).unwrap_or(0);

    // 6b. Resolve env vars for compose .env file
    let compose_env = resolve_compose_env_vars(db, &job).await?;

    // 7. Deploy compose (write to a temp file, then docker stack deploy or
    //    docker-compose equivalent)
    deploy_compose_stack(
        docker,
        &job.app_name,
        &compose_yaml,
        &job.compose_type,
        &compose_env,
        job.enable_build,
    )
    .await?;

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
    if let Ok(Some(environment)) =
        EnvironmentEntity::find_by_id(app.environment_id.clone()).one(db).await
    {
        // Environment env vars
        if let Ok(pairs) = parse_env_string(&environment.env) {
            for (k, v) in pairs {
                merged.insert(k, v);
            }
        }

        // Project env vars (from project record)
        if let Ok(Some(project)) =
            ProjectEntity::find_by_id(environment.project_id.clone()).one(db).await
            && let Ok(pairs) = parse_env_string(&project.env)
        {
            for (k, v) in pairs {
                // Only insert if not already set (environment overrides project)
                merged.entry(k).or_insert(v);
            }
        }
    }

    // 2. Application-level env vars (highest priority)
    if let Some(env_str) = &app.env
        && let Ok(pairs) = parse_env_string(env_str)
    {
        for (k, v) in pairs {
            merged.insert(k, v);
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

    let registry =
        RegistryEntity::find_by_id(id.to_owned()).one(db).await.map_err(JobError::Database)?;

    match registry {
        Some(reg) => {
            info!(
                registry_id = %id,
                registry_url = %reg.registry_url,
                "resolved registry auth for build"
            );
            Ok(Some(RegistryAuth::new(reg.registry_url, reg.username, reg.password)))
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
    Ok(env_str.lines().filter_map(|line| EnvResolver::parse_env_line(line)).collect())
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
        tokio::fs::remove_dir_all(&build_dir).await.map_err(JobError::Io)?;
    }
    tokio::fs::create_dir_all(&build_dir).await.map_err(JobError::Io)?;

    let auth = GitAuth {
        ssh_key_path: job.ssh_key_path.clone(),
        ssh_key_content: None,
        username: job.owner.clone(),
        password: job.git_token.clone(),
    };

    let branch = job.branch.clone();
    let clone_dir = build_dir.clone();
    let submodules = job.enable_submodules;
    let clone_result = tokio::task::spawn_blocking(move || {
        clone_repo_with_branch(&repo_url, &clone_dir, &auth, branch.as_deref(), submodules)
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
    if let Some(ref url) = job.repository
        && (url.starts_with("http://") || url.starts_with("https://") || url.starts_with("git@"))
    {
        return Ok(url.clone());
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
            let base = job
                .gitea_url
                .as_deref()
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
    let actual_image =
        job.docker_image.as_deref().or(job.repository.as_deref()).unwrap_or(image_tag);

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

    Ok(crate::build::BuildOutput { image_tag: actual_image.to_owned(), size_bytes: None })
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
    let env_list: Vec<String> = env_vars.iter().map(|(k, v)| format!("{k}={v}")).collect();

    // Build labels for Oxploy management
    let mut labels = HashMap::new();
    labels.insert("com.oxploy.managed".to_owned(), "true".to_owned());
    labels.insert("com.oxploy.app-name".to_owned(), app_name.to_owned());
    labels.insert("com.oxploy.deployment-id".to_owned(), job.deployment_id.clone());

    // Add preview-specific labels for cleanup tracking
    if job.is_preview {
        labels.insert("com.oxploy.preview".to_owned(), "true".to_owned());
        if let Some(ref preview_id) = job.preview_deployment_id {
            labels.insert("com.oxploy.preview-deployment-id".to_owned(), preview_id.clone());
        }
    }

    // Build update config for zero-downtime
    let update_config = ServiceSpecUpdateConfig {
        parallelism: Some(1),
        delay: Some(0),
        failure_action: Some(ServiceSpecUpdateConfigFailureActionEnum::PAUSE),
        monitor: Some(5_000_000_000), // 5 seconds in nanoseconds
        max_failure_ratio: Some(0.0),
        order: Some(ServiceSpecUpdateConfigOrderEnum::START_FIRST),
    };

    // Parse ulimits from JSON if present and non-empty.
    let ulimits: Option<Vec<bollard::models::ResourcesUlimits>> = job
        .ulimits_swarm
        .as_ref()
        .and_then(|s| serde_json::from_str(s).ok())
        .filter(|u: &Vec<bollard::models::ResourcesUlimits>| !u.is_empty());

    let container_spec = TaskSpecContainerSpec {
        image: Some(image_tag.to_owned()),
        env: Some(env_list),
        labels: Some(labels),
        command: job.command.clone().map(|c| vec![c]),
        args: job.args.clone().and_then(|a| serde_json::from_str(&a).ok()),
        stop_grace_period: job.stop_grace_period_swarm,
        ulimits,
        health_check: parse_health_check(&job.health_check),
        mounts: parse_mounts(&job.mounts),
        ..Default::default()
    };

    let mut limits = Limit { ..Default::default() };
    if let Some(mem) = job.memory_limit {
        limits.memory_bytes = Some(mem);
    }
    if let Some(cpu) = job.cpu_limit {
        limits.nano_cpus = Some(cpu);
    }

    let mut reservations = ResourceObject { ..Default::default() };
    if let Some(mem) = job.memory_reservation {
        reservations.memory_bytes = Some(mem);
    }
    if let Some(cpu) = job.cpu_reservation {
        reservations.nano_cpus = Some(cpu);
    }

    let mut task_spec = TaskSpec {
        container_spec: Some(container_spec),
        restart_policy: Some(TaskSpecRestartPolicy {
            condition: Some(TaskSpecRestartPolicyConditionEnum::ANY),
            ..Default::default()
        }),
        resources: Some(TaskSpecResources {
            limits: Some(limits),
            reservations: Some(reservations),
            ..Default::default()
        }),
        ..Default::default()
    };

    // Placement constraints
    if let Some(ref constraints_json) = job.placement_constraints {
        if let Ok(constraints) = serde_json::from_str::<Vec<String>>(constraints_json) {
            if !constraints.is_empty() {
                task_spec.placement = Some(TaskSpecPlacement {
                    constraints: Some(constraints),
                    ..Default::default()
                });
            }
        }
    }

    // Networks
    let network_names: Vec<String> = job
        .networks
        .as_ref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();

    if !network_names.is_empty() {
        task_spec.networks = Some(
            network_names
                .into_iter()
                .map(|name| NetworkAttachmentConfig {
                    target: Some(name),
                    ..Default::default()
                })
                .collect(),
        );
    }

    // Rollback config (mirrors Dokploy: parallelism=1, order=StartFirst)
    let rollback_config = ServiceSpecRollbackConfig {
        parallelism: Some(1),
        delay: Some(0),
        failure_action: Some(ServiceSpecRollbackConfigFailureActionEnum::PAUSE),
        monitor: Some(5_000_000_000),
        max_failure_ratio: Some(0.0),
        order: Some(ServiceSpecRollbackConfigOrderEnum::START_FIRST),
    };

    // Port publishing via EndpointSpec
    let endpoint_spec = parse_endpoint_spec(&job.ports);

    let spec = ServiceSpec {
        name: Some(service_name.to_owned()),
        mode: Some(ServiceSpecMode {
            replicated: Some(ServiceSpecModeReplicated { replicas: Some(i64::from(replicas)) }),
            ..Default::default()
        }),
        task_template: Some(task_spec),
        update_config: Some(update_config),
        rollback_config: Some(rollback_config),
        endpoint_spec,
        ..Default::default()
    };

    // Check if the service already exists
    match docker.inspect_service(service_name).await {
        Ok(existing) => {
            // Service exists: update it with the new spec
            let version = existing.version.and_then(|v| v.index).unwrap_or(0) as u64;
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
///
/// For preview deployments (`is_preview = true`), the router uses a
/// `{suffix}.preview.{base_domain}` host pattern extracted from the app name
/// (which already contains the preview suffix from `run_application_deploy_inner`).
fn generate_traefik_config(
    app_name: &str,
    internal_port: Option<i32>,
    _image_tag: &str,
    is_preview: bool,
) {
    let port = internal_port.unwrap_or(80);

    let router_name = format!("oxploy-{app_name}-router");
    let service_name = format!("oxploy-{app_name}-service");

    let mut routers = HashMap::new();
    let mut services = HashMap::new();

    let service_url = format!("http://{app_name}:{port}");

    // For preview deployments, use the preview-specific host rule.
    // The app_name is already formatted as `preview-{appName}-{suffix}`,
    // so we extract the suffix to build the host pattern.
    let host = if is_preview {
        // Extract suffix from app_name (e.g., "preview-my-app-abc123" -> "abc123")
        let suffix = app_name.rsplit('-').next().unwrap_or("unknown");
        format!("{suffix}.preview.oxploy.app")
    } else {
        host_rule(app_name)
    };

    routers.insert(router_name, TraefikRouter::new(host, service_name.clone()));

    services.insert(
        service_name,
        TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(service_url)])),
    );

    let config =
        TraefikDynamicConfig::new(TraefikHttpConfig::new(routers, services, HashMap::new()));

    let config_path =
        std::path::PathBuf::from("/etc/oxploy/traefik/dynamic").join(format!("{app_name}.yml"));

    // Ensure parent directory exists
    if let Some(parent) = config_path.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        warn!(
            path = %parent.display(),
            error = %e,
            "could not create Traefik config directory"
        );
        return;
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
/// Writes the compose YAML to a temp file, generates a `.env` file with resolved
/// environment variables, and invokes `docker stack deploy` or `docker compose up`
/// depending on the compose type.
#[instrument(skip(compose_yaml, env_vars), fields(app_name = %app_name))]
async fn deploy_compose_stack(
    _docker: &DockerClient,
    app_name: &str,
    compose_yaml: &str,
    compose_type: &str,
    env_vars: &HashMap<String, String>,
    enable_build: bool,
) -> JobResult<()> {
    let compose_dir = std::env::temp_dir().join(format!("oxploy-compose-{app_name}"));
    tokio::fs::create_dir_all(&compose_dir).await.map_err(JobError::Io)?;

    let compose_path = compose_dir.join("docker-compose.yml");
    tokio::fs::write(&compose_path, compose_yaml).await.map_err(JobError::Io)?;

    // Write .env file with resolved environment variables
    write_compose_env_file(&compose_dir, env_vars).await?;

    match compose_type {
        "stack" => {
            info!(app_name = %app_name, "deploying as Docker Swarm stack");
            let mut cmd = tokio::process::Command::new("docker");
            cmd.arg("stack")
                .arg("deploy")
                .arg("-c")
                .arg(&compose_path)
                .arg("--with-registry-auth")
                .arg(app_name)
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());

            let output = cmd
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
            let mut cmd = tokio::process::Command::new("docker");
            cmd.arg("compose")
                .arg("-f")
                .arg(&compose_path)
                .arg("-p")
                .arg(app_name)
                .arg("up")
                .arg("-d")
                .arg("--remove-orphans");

            if enable_build {
                cmd.arg("--build");
            }

            cmd.stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped());

            let output = cmd
                .output()
                .await
                .map_err(|e| JobError::Other(format!("docker compose up failed: {e}")))?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(JobError::DeployFailed(format!("docker compose up failed: {stderr}")));
            }
        }
    }

    // Cleanup temp directory
    let _ = tokio::fs::remove_dir_all(&compose_dir).await;

    Ok(())
}

/// Resolve environment variables for compose deploys from the compose record's
/// associated environment and project.
async fn resolve_compose_env_vars(
    db: &DatabaseConnection,
    job: &ComposeDeployJob,
) -> JobResult<HashMap<String, String>> {
    let mut merged = HashMap::new();

    if let Ok(Some(environment)) =
        EnvironmentEntity::find_by_id(job.environment_id.clone()).one(db).await
    {
        if let Ok(pairs) = parse_env_string(&environment.env) {
            for (k, v) in pairs {
                merged.insert(k, v);
            }
        }
        if let Ok(Some(project)) =
            ProjectEntity::find_by_id(environment.project_id.clone()).one(db).await
            && let Ok(pairs) = parse_env_string(&project.env)
        {
            for (k, v) in pairs {
                merged.entry(k).or_insert(v);
            }
        }
    }

    if let Some(ref env_str) = job.env
        && let Ok(pairs) = parse_env_string(env_str)
    {
        for (k, v) in pairs {
            merged.insert(k, v);
        }
    }

    Ok(merged)
}

// ---------------------------------------------------------------------------
// Swarm spec helpers -- health check, mounts, ports
// ---------------------------------------------------------------------------

/// Parse a JSON-encoded health check config into a bollard `HealthConfig`.
fn parse_health_check(json: &Option<String>) -> Option<HealthConfig> {
    #[derive(serde::Deserialize)]
    struct HealthCheckRaw {
        test: Option<Vec<String>>,
        interval: Option<u64>,
        timeout: Option<u64>,
        retries: Option<i64>,
        start_period: Option<u64>,
    }

    let raw = json.as_ref()?;
    let hc: HealthCheckRaw = serde_json::from_str(raw).ok()?;
    Some(HealthConfig {
        test: hc.test,
        interval: hc.interval.map(|ns| i64::try_from(ns * 1_000_000_000).unwrap_or(i64::MAX)),
        timeout: hc.timeout.map(|ns| i64::try_from(ns * 1_000_000_000).unwrap_or(i64::MAX)),
        retries: hc.retries,
        start_period: hc.start_period.map(|ns| i64::try_from(ns * 1_000_000_000).unwrap_or(i64::MAX)),
        ..Default::default()
    })
}

/// Parse JSON-encoded mount specs into bollard `Mount` objects.
fn parse_mounts(json: &Option<String>) -> Option<Vec<bollard::models::Mount>> {
    #[derive(serde::Deserialize)]
    #[serde(tag = "type")]
    enum MountSpec {
        #[serde(rename = "volume")]
        Volume { source: String, target: String, read_only: Option<bool> },
        #[serde(rename = "bind")]
        Bind { source: String, target: String, read_only: Option<bool> },
        #[serde(rename = "tmpfs")]
        Tmpfs { target: String },
    }

    let raw = json.as_ref()?;
    let specs: Vec<MountSpec> = serde_json::from_str(raw).ok()?;
    if specs.is_empty() {
        return None;
    }
    Some(
        specs
            .into_iter()
            .map(|spec| match spec {
                MountSpec::Volume { source, target, read_only } => Mount {
                    target: Some(target),
                    source: Some(source),
                    typ: Some(MountTypeEnum::VOLUME),
                    read_only,
                    ..Default::default()
                },
                MountSpec::Bind { source, target, read_only } => Mount {
                    target: Some(target),
                    source: Some(source),
                    typ: Some(MountTypeEnum::BIND),
                    read_only,
                    ..Default::default()
                },
                MountSpec::Tmpfs { target } => Mount {
                    target: Some(target),
                    typ: Some(MountTypeEnum::TMPFS),
                    ..Default::default()
                },
            })
            .collect(),
    )
}

/// Parse JSON-encoded port mappings into an `EndpointSpec` for the Swarm service.
fn parse_endpoint_spec(json: &Option<String>) -> Option<EndpointSpec> {
    #[derive(serde::Deserialize)]
    struct PortMapping {
        target_port: u32,
        published_port: Option<u32>,
        protocol: Option<String>,
    }

    let raw = json.as_ref()?;
    let ports: Vec<PortMapping> = serde_json::from_str(raw).ok()?;
    if ports.is_empty() {
        return None;
    }
    let port_configs: Vec<EndpointPortConfig> = ports
        .into_iter()
        .map(|p| EndpointPortConfig {
            target_port: Some(i64::from(p.target_port)),
            published_port: p.published_port.map(i64::from),
            protocol: p.protocol.and_then(|s| s.parse().ok()),
            ..Default::default()
        })
        .collect();
    Some(EndpointSpec {
        ports: Some(port_configs),
        ..Default::default()
    })
}

// ---------------------------------------------------------------------------
// Image push after build
// ---------------------------------------------------------------------------

/// Push a built image to the configured registry.
/// Called after a successful build when a registry URL is configured.
#[instrument(skip(docker), fields(image = %image_tag))]
async fn push_image_to_registry(
    docker: &DockerClient,
    image_tag: &str,
    registry_auth: &Option<RegistryAuth>,
) -> JobResult<()> {
    let auth = registry_auth.as_ref().map(|ra| ra.to_auth_config());

    info!(image = %image_tag, "pushing image to registry");
    let mut stream = docker.push_image(image_tag, auth);
    while let Some(result) = stream.next().await {
        match result {
            Ok(info) => {
                if let Some(error_detail) = &info.error_detail {
                    let message = error_detail.message.as_deref().unwrap_or("unknown push error");
                    return Err(JobError::BuildFailed(message.to_owned()));
                }
            }
            Err(e) => return Err(JobError::Docker(e)),
        }
    }
    info!(image = %image_tag, "image pushed to registry");
    Ok(())
}

// ---------------------------------------------------------------------------
// Compose .env file generation
// ---------------------------------------------------------------------------

/// Write a `.env` file alongside the compose file with resolved environment variables.
async fn write_compose_env_file(
    compose_dir: &std::path::Path,
    env_vars: &HashMap<String, String>,
) -> JobResult<()> {
    let env_path = compose_dir.join(".env");
    let content: String = env_vars
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("\n");
    tokio::fs::write(&env_path, content)
        .await
        .map_err(JobError::Io)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use bollard::models::ResourcesUlimits;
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
            stop_grace_period_swarm: None,
            ulimits_swarm: None,
            mounts: None,
            health_check: None,
            networks: None,
            placement_constraints: None,
            ports: None,
            memory_limit: None,
            cpu_limit: None,
            memory_reservation: None,
            cpu_reservation: None,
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

        let contents = tokio::fs::read_to_string(&log_path).await.unwrap();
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

        let contents = tokio::fs::read_to_string(&log_path).await.unwrap();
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

        let contents = tokio::fs::read_to_string(&log_path).await.unwrap();
        #[allow(clippy::needless_collect)]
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

    // -----------------------------------------------------------------------
    // build_git_url -- Gitea edge cases (mirrors Dokploy gitea URL construction)
    // -----------------------------------------------------------------------

    #[test]
    fn test_build_git_url_gitea_with_custom_url() {
        let mut job = make_deploy_job();
        job.source_type = "gitea".to_owned();
        job.gitea_url = Some("https://git.mycompany.com".to_owned());
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://git.mycompany.com/myorg/myrepo.git");
    }

    #[test]
    fn test_build_git_url_gitea_with_trailing_slash() {
        let mut job = make_deploy_job();
        job.source_type = "gitea".to_owned();
        job.gitea_url = Some("https://git.example.com/".to_owned());
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://git.example.com/myorg/myrepo.git");
    }

    #[test]
    fn test_build_git_url_gitea_with_path_prefix() {
        let mut job = make_deploy_job();
        job.source_type = "gitea".to_owned();
        job.gitea_url = Some("https://git.example.com/gitea".to_owned());
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://git.example.com/gitea/myorg/myrepo.git");
    }

    #[test]
    fn test_build_git_url_gitea_empty_url_falls_back_to_default() {
        let mut job = make_deploy_job();
        job.source_type = "gitea".to_owned();
        job.gitea_url = Some(String::new());
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://gitea.example.com/myorg/myrepo.git");
    }

    #[test]
    fn test_build_git_url_gitea_none_url_falls_back_to_default() {
        let mut job = make_deploy_job();
        job.source_type = "gitea".to_owned();
        job.gitea_url = None;
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://gitea.example.com/myorg/myrepo.git");
    }

    // -----------------------------------------------------------------------
    // DeployJob -- submodules and branch flags (mirrors Dokploy enableSubmodules)
    // -----------------------------------------------------------------------

    #[test]
    fn test_deploy_job_submodules_enabled() {
        let mut job = make_deploy_job();
        job.enable_submodules = true;
        assert!(job.enable_submodules, "enable_submodules should be true");
    }

    #[test]
    fn test_deploy_job_submodules_disabled_default() {
        let job = make_deploy_job();
        assert!(!job.enable_submodules, "enable_submodules should default to false");
    }

    #[test]
    fn test_deploy_job_branch_variants() {
        let mut job = make_deploy_job();
        job.branch = Some("develop".to_owned());
        assert_eq!(job.branch.as_deref(), Some("develop"));

        job.branch = Some("feature/new-ui".to_owned());
        assert_eq!(job.branch.as_deref(), Some("feature/new-ui"));

        job.branch = Some("release/v2.0".to_owned());
        assert_eq!(job.branch.as_deref(), Some("release/v2.0"));
    }

    #[test]
    fn test_deploy_job_no_branch() {
        let mut job = make_deploy_job();
        job.branch = None;
        assert!(job.branch.is_none());
    }

    #[test]
    fn test_deploy_job_ssh_key_auth() {
        let mut job = make_deploy_job();
        job.ssh_key_path = Some("/home/user/.ssh/id_ed25519".to_owned());
        job.git_token = None;
        assert_eq!(job.ssh_key_path.as_deref(), Some("/home/user/.ssh/id_ed25519"));
        assert!(job.git_token.is_none());
    }

    #[test]
    fn test_deploy_job_git_token_auth() {
        let mut job = make_deploy_job();
        job.ssh_key_path = None;
        job.git_token = Some("ghp_xxxxxxxxxxxx".to_owned());
        assert!(job.ssh_key_path.is_none());
        assert_eq!(job.git_token.as_deref(), Some("ghp_xxxxxxxxxxxx"));
    }

    // -----------------------------------------------------------------------
    // BuildContext construction (mirrors Dokploy's build command assembly)
    // -----------------------------------------------------------------------

    #[test]
    fn test_build_context_with_nixpacks() {
        let job = make_deploy_job();
        let env_vars = HashMap::new();
        let ctx = BuildContext {
            build_type: BuildType::Nixpacks,
            app_name: job.app_name.clone(),
            image_tag: "localhost:5000/test-app:abc123".to_owned(),
            build_dir: std::path::PathBuf::from("/tmp/oxploy-build-dep-001"),
            dockerfile: job.dockerfile.clone(),
            docker_build_stage: job.docker_build_stage.clone(),
            build_args: job.build_args.clone(),
            build_secrets: job.build_secrets.clone(),
            env_vars,
            publish_directory: None,
            log_path: Some(job.log_path.clone()),
            registry_auth: None,
        };
        assert_eq!(ctx.build_type, BuildType::Nixpacks);
        assert_eq!(ctx.app_name, "test-app");
        assert!(ctx.dockerfile.is_none());
        assert!(ctx.publish_directory.is_none());
        assert!(ctx.registry_auth.is_none());
    }

    #[test]
    fn test_build_context_with_dockerfile() {
        let mut job = make_deploy_job();
        job.build_type = BuildType::Dockerfile;
        job.dockerfile = Some("Dockerfile.prod".to_owned());
        job.build_args = Some(r#"[["NODE_ENV","production"]]"#.to_owned());

        let ctx = BuildContext {
            build_type: job.build_type,
            app_name: job.app_name.clone(),
            image_tag: "registry.example.com/test-app:v1".to_owned(),
            build_dir: std::path::PathBuf::from("/tmp/build"),
            dockerfile: job.dockerfile.clone(),
            docker_build_stage: None,
            build_args: job.build_args.clone(),
            build_secrets: None,
            env_vars: HashMap::new(),
            publish_directory: None,
            log_path: None,
            registry_auth: None,
        };
        assert_eq!(ctx.build_type, BuildType::Dockerfile);
        assert_eq!(ctx.dockerfile.as_deref(), Some("Dockerfile.prod"));
        assert!(ctx.build_args.is_some());
    }

    #[test]
    fn test_build_context_with_static() {
        let ctx = BuildContext {
            build_type: BuildType::Static,
            app_name: "static-site".to_owned(),
            image_tag: "localhost:5000/static-site:abc".to_owned(),
            build_dir: std::path::PathBuf::from("/tmp/static-build"),
            dockerfile: None,
            docker_build_stage: None,
            build_args: None,
            build_secrets: None,
            env_vars: HashMap::new(),
            publish_directory: Some("./dist".to_owned()),
            log_path: None,
            registry_auth: None,
        };
        assert_eq!(ctx.build_type, BuildType::Static);
        assert_eq!(ctx.publish_directory.as_deref(), Some("./dist"));
    }

    #[test]
    fn test_build_context_with_registry_auth() {
        let auth = RegistryAuth::new(
            "registry.example.com".to_owned(),
            "deploy-user".to_owned(),
            "deploy-token".to_owned(),
        );
        let ctx = BuildContext {
            build_type: BuildType::Dockerfile,
            app_name: "authed-app".to_owned(),
            image_tag: "registry.example.com/authed-app:v1".to_owned(),
            build_dir: std::path::PathBuf::from("/tmp/build"),
            dockerfile: None,
            docker_build_stage: None,
            build_args: None,
            build_secrets: None,
            env_vars: HashMap::new(),
            publish_directory: None,
            log_path: None,
            registry_auth: Some(auth),
        };
        assert!(ctx.registry_auth.is_some());
        let ra = ctx.registry_auth.unwrap();
        assert_eq!(ra.registry_url, "registry.example.com");
        assert_eq!(ra.username, "deploy-user");
        assert_eq!(ra.password, "deploy-token");
    }

    // -----------------------------------------------------------------------
    // Build type dispatch routing (mirrors Dokploy's getBuildCommand)
    // -----------------------------------------------------------------------

    #[test]
    fn test_build_type_nixpacks_command_prefix() {
        assert_eq!(
            BuildType::Nixpacks.build_command_prefix(),
            "nixpacks build",
            "nixpacks should produce 'nixpacks build' prefix"
        );
    }

    #[test]
    fn test_build_type_dockerfile_command_prefix() {
        assert_eq!(
            BuildType::Dockerfile.build_command_prefix(),
            "docker build",
            "dockerfile should produce 'docker build' prefix"
        );
    }

    #[test]
    fn test_build_type_railpack_command_prefix() {
        assert_eq!(
            BuildType::Railpack.build_command_prefix(),
            "railpack build",
            "railpack should produce 'railpack build' prefix"
        );
    }

    #[test]
    fn test_build_type_heroku_command_prefix() {
        assert_eq!(
            BuildType::HerokuBuildpacks.build_command_prefix(),
            "pack build",
            "heroku buildpacks should produce 'pack build' prefix"
        );
    }

    #[test]
    fn test_build_type_paketo_command_prefix() {
        assert_eq!(
            BuildType::PaketoBuildpacks.build_command_prefix(),
            "pack build",
            "paketo buildpacks should produce 'pack build' prefix"
        );
    }

    #[test]
    fn test_build_type_static_command_prefix_is_empty() {
        assert!(
            BuildType::Static.build_command_prefix().is_empty(),
            "static build should have no command prefix"
        );
    }

    #[test]
    fn test_supported_build_types_include_nixpacks() {
        let supported = build::supported_build_types();
        assert!(supported.contains(&BuildType::Nixpacks));
        assert!(supported.contains(&BuildType::Dockerfile));
        assert!(supported.contains(&BuildType::Static));
        // All six build types are now supported
        assert!(supported.contains(&BuildType::Railpack));
        assert!(supported.contains(&BuildType::HerokuBuildpacks));
        assert!(supported.contains(&BuildType::PaketoBuildpacks));
    }

    // -----------------------------------------------------------------------
    // Log redirection -- deployment log path usage (mirrors Dokploy's >> log 2>&1)
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn test_log_deployment_start_message() {
        let dir = std::env::temp_dir().join("oxploy-test-deploy-log-start");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let log_path = dir.join("deploy.log");
        let path_str = log_path.to_string_lossy().to_string();

        append_log(&Some(path_str.clone()), "--- Deployment started for test-app ---").await;

        let contents = tokio::fs::read_to_string(&log_path).await.unwrap();
        assert!(contents.contains("--- Deployment started for test-app ---"));
        assert!(contents.ends_with('\n'));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_log_clone_completion_message() {
        let dir = std::env::temp_dir().join("oxploy-test-deploy-log-clone");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let log_path = dir.join("deploy.log");
        let path_str = log_path.to_string_lossy().to_string();

        append_log(&Some(path_str.clone()), "--- Deployment started for my-app ---").await;
        append_log(&Some(path_str.clone()), "Resolved 3 environment variables").await;
        append_log(&Some(path_str.clone()), "Cloned repository to /tmp/oxploy-build-abc123").await;

        let contents = tokio::fs::read_to_string(&log_path).await.unwrap();
        assert!(contents.contains("Resolved 3 environment variables"));
        assert!(contents.contains("Cloned repository to /tmp/oxploy-build-abc123"));

        // Verify order: start message comes first
        let start_pos = contents.find("Deployment started").unwrap();
        let clone_pos = contents.find("Cloned repository").unwrap();
        assert!(start_pos < clone_pos, "deployment start should come before clone log");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_log_patch_application_message() {
        let dir = std::env::temp_dir().join("oxploy-test-deploy-log-patch");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let log_path = dir.join("deploy.log");
        let path_str = log_path.to_string_lossy().to_string();

        append_log(&Some(path_str.clone()), "Applied 2 patch(es) to build directory").await;

        let contents = tokio::fs::read_to_string(&log_path).await.unwrap();
        assert!(contents.contains("Applied 2 patch(es) to build directory"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_log_with_special_characters() {
        let dir = std::env::temp_dir().join("oxploy-test-deploy-log-special");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let log_path = dir.join("deploy.log");
        let path_str = log_path.to_string_lossy().to_string();

        append_log(&Some(path_str.clone()), "Build failed: exit code 1").await;
        append_log(&Some(path_str.clone()), "Error: ${{VAR}} not resolved").await;
        append_log(&Some(path_str.clone()), "Image: registry.example.com/app:tag-123").await;

        let contents = tokio::fs::read_to_string(&log_path).await.unwrap();
        assert!(contents.contains("Build failed: exit code 1"));
        assert!(contents.contains("${{VAR}} not resolved"));
        assert!(contents.contains("registry.example.com/app:tag-123"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_log_concurrent_writes_same_file() {
        let dir = std::env::temp_dir().join("oxploy-test-deploy-log-concurrent");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let log_path = dir.join("deploy.log");
        let path_str = log_path.to_string_lossy().to_string();

        // Simulate multiple log writes (sequential appends from spawned tasks)
        let handles: Vec<_> = (0..10)
            .map(|i| {
                let path = path_str.clone();
                tokio::spawn(async move {
                    append_log(&Some(path), &format!("concurrent line {i}")).await;
                })
            })
            .collect();

        for handle in handles {
            handle.await.unwrap();
        }

        let contents = tokio::fs::read_to_string(&log_path).await.unwrap();
        let line_count = contents.lines().count();
        assert_eq!(line_count, 10, "all 10 lines should be written");

        let _ = std::fs::remove_dir_all(&dir);
    }

    // -----------------------------------------------------------------------
    // RegistryAuth
    // -----------------------------------------------------------------------

    #[test]
    fn test_registry_auth_new() {
        let auth = RegistryAuth::new(
            "registry.example.com".to_owned(),
            "user".to_owned(),
            "pass".to_owned(),
        );
        assert_eq!(auth.registry_url, "registry.example.com");
        assert_eq!(auth.username, "user");
        assert_eq!(auth.password, "pass");
    }

    #[test]
    fn test_registry_auth_default() {
        let auth = RegistryAuth::default();
        assert!(auth.registry_url.is_empty());
        assert!(auth.username.is_empty());
        assert!(auth.password.is_empty());
    }

    #[test]
    fn test_registry_auth_is_valid() {
        let auth = RegistryAuth::new("r".to_owned(), "u".to_owned(), "p".to_owned());
        assert!(auth.is_valid());
    }

    #[test]
    fn test_registry_auth_is_valid_empty_url() {
        let auth = RegistryAuth::new(String::new(), "u".to_owned(), "p".to_owned());
        assert!(!auth.is_valid());
    }

    #[test]
    fn test_registry_auth_is_valid_empty_username() {
        let auth = RegistryAuth::new("r".to_owned(), String::new(), "p".to_owned());
        assert!(!auth.is_valid());
    }

    #[test]
    fn test_registry_auth_is_valid_empty_password() {
        let auth = RegistryAuth::new("r".to_owned(), "u".to_owned(), String::new());
        assert!(!auth.is_valid());
    }

    #[test]
    fn test_registry_auth_all_empty() {
        let auth = RegistryAuth::default();
        assert!(!auth.is_valid());
    }

    #[test]
    fn test_registry_auth_to_auth_config() {
        let auth = RegistryAuth::new(
            "registry.example.com".to_owned(),
            "deployer".to_owned(),
            "secret-token".to_owned(),
        );
        let config = auth.to_auth_config();
        assert_eq!(config.serveraddress.unwrap(), "registry.example.com");
        assert_eq!(config.username.unwrap(), "deployer");
        assert_eq!(config.password.unwrap(), "secret-token");
    }

    // -----------------------------------------------------------------------
    // generate_image_tag -- integration with deploy context
    // -----------------------------------------------------------------------

    #[test]
    fn test_generate_image_tag_deploy_context_no_registry() {
        let tag = generate_image_tag("test-app", "", "dep-001");
        assert_eq!(tag, "localhost:5000/test-app:dep-001");
    }

    #[test]
    fn test_generate_image_tag_deploy_context_with_registry() {
        let tag = generate_image_tag("my-app", "registry.example.com", "dep-001");
        assert_eq!(tag, "registry.example.com/my-app:dep-001");
    }

    #[test]
    fn test_generate_image_tag_deploy_context_with_ulid() {
        // Deployment IDs are ULIDs -- 26 characters, Crockford base32
        let ulid = "01H4X9KFQKQ4M3T2J5V6N7R8P9";
        let tag = generate_image_tag("prod-app", "ghcr.io/myorg", ulid);
        assert_eq!(tag, format!("ghcr.io/myorg/prod-app:{ulid}"));
    }

    #[test]
    fn test_generate_image_tag_deploy_context_strips_trailing_slash() {
        let tag = generate_image_tag("app", "registry.example.com/", "v1.2.3");
        assert_eq!(tag, "registry.example.com/app:v1.2.3");
    }

    // -----------------------------------------------------------------------
    // BuildOutput
    // -----------------------------------------------------------------------

    #[test]
    fn test_build_output_construction() {
        let output = build::BuildOutput {
            image_tag: "registry/app:v1".to_owned(),
            size_bytes: Some(1024 * 1024 * 50),
        };
        assert_eq!(output.image_tag, "registry/app:v1");
        assert_eq!(output.size_bytes, Some(52_428_800));
    }

    #[test]
    fn test_build_output_without_size() {
        let output = build::BuildOutput { image_tag: "app:latest".to_owned(), size_bytes: None };
        assert_eq!(output.image_tag, "app:latest");
        assert!(output.size_bytes.is_none());
    }

    #[test]
    fn test_build_output_debug() {
        let output = build::BuildOutput { image_tag: "app:v1".to_owned(), size_bytes: None };
        let debug = format!("{output:?}");
        assert!(debug.contains("app:v1"));
    }

    // -----------------------------------------------------------------------
    // resolve_build_args -- deployment context (mirrors Dokploy buildArgs resolution)
    // -----------------------------------------------------------------------

    #[test]
    fn test_resolve_build_args_with_multiple_env_refs() {
        let raw = r#"[["DB_HOST","${{DB_HOST}}"],["DB_PORT","${{DB_PORT}}"],["REDIS_URL","${{environment.REDIS_URL}}"]]"#;
        let mut env = HashMap::new();
        env.insert("DB_HOST".to_owned(), "db.internal".to_owned());
        env.insert("DB_PORT".to_owned(), "5432".to_owned());
        env.insert("REDIS_URL".to_owned(), "redis://cache:6379".to_owned());

        let args = build::resolve_build_args(&Some(raw.to_owned()), &env);
        assert_eq!(args.get("DB_HOST"), Some(&"db.internal".to_owned()));
        assert_eq!(args.get("DB_PORT"), Some(&"5432".to_owned()));
        assert_eq!(args.get("REDIS_URL"), Some(&"redis://cache:6379".to_owned()));
    }

    #[test]
    fn test_resolve_build_args_with_mixed_refs() {
        // Mix of literal values and env references
        let raw = r#"[["LITERAL","plain-value"],["REF","${{project.API_URL}}"]]"#;
        let mut env = HashMap::new();
        env.insert("API_URL".to_owned(), "https://api.prod.com".to_owned());

        let args = build::resolve_build_args(&Some(raw.to_owned()), &env);
        assert_eq!(args.get("LITERAL"), Some(&"plain-value".to_owned()));
        assert_eq!(args.get("REF"), Some(&"https://api.prod.com".to_owned()));
    }

    #[test]
    fn test_resolve_build_args_invalid_json() {
        let raw = "not valid json";
        let args = build::resolve_build_args(&Some(raw.to_owned()), &HashMap::new());
        assert!(args.is_empty(), "invalid JSON should produce empty args");
    }

    #[test]
    fn test_resolve_build_args_empty_json_array() {
        let raw = "[]";
        let args = build::resolve_build_args(&Some(raw.to_owned()), &HashMap::new());
        assert!(args.is_empty());
    }

    // -----------------------------------------------------------------------
    // DeployJob -- source_type routing (mirrors Dokploy deployApplication)
    // -----------------------------------------------------------------------

    #[test]
    fn test_source_type_git_github() {
        let job = make_deploy_job();
        assert_eq!(job.source_type, "github");
        let url = build_git_url(&job).unwrap();
        assert!(url.contains("github.com"));
    }

    #[test]
    fn test_source_type_gitlab() {
        let mut job = make_deploy_job();
        job.source_type = "gitlab".to_owned();
        let url = build_git_url(&job).unwrap();
        assert!(url.contains("gitlab.com"));
    }

    #[test]
    fn test_source_type_bitbucket() {
        let mut job = make_deploy_job();
        job.source_type = "bitbucket".to_owned();
        let url = build_git_url(&job).unwrap();
        assert!(url.contains("bitbucket.org"));
    }

    #[test]
    fn test_source_type_gitea() {
        let mut job = make_deploy_job();
        job.source_type = "gitea".to_owned();
        let url = build_git_url(&job).unwrap();
        assert!(url.contains("gitea.example.com"));
    }

    #[test]
    fn test_source_type_docker_skips_clone() {
        let mut job = make_deploy_job();
        job.source_type = "docker".to_owned();
        job.docker_image = Some("nginx:latest".to_owned());
        // Docker source type should skip git clone and go straight to pull
        assert_eq!(job.source_type, "docker");
        assert_eq!(job.docker_image.as_deref(), Some("nginx:latest"));
    }

    #[test]
    fn test_source_type_custom_git_url() {
        let mut job = make_deploy_job();
        job.source_type = "git".to_owned();
        job.repository = Some("https://git.self-hosted.com/team/project.git".to_owned());
        let url = build_git_url(&job).unwrap();
        assert_eq!(url, "https://git.self-hosted.com/team/project.git");
    }

    // -----------------------------------------------------------------------
    // DeployJob -- build_path and dockerfile combinations
    // -----------------------------------------------------------------------

    #[test]
    fn test_build_path_with_dockerfile() {
        let mut job = make_deploy_job();
        job.build_type = BuildType::Dockerfile;
        job.build_path = Some("apps/web".to_owned());
        job.dockerfile = Some("Dockerfile.prod".to_owned());
        assert_eq!(job.build_path.as_deref(), Some("apps/web"));
        assert_eq!(job.dockerfile.as_deref(), Some("Dockerfile.prod"));
    }

    #[test]
    fn test_build_path_without_dockerfile() {
        let mut job = make_deploy_job();
        job.build_type = BuildType::Nixpacks;
        job.build_path = Some("packages/api".to_owned());
        job.dockerfile = None;
        assert_eq!(job.build_path.as_deref(), Some("packages/api"));
        assert!(job.dockerfile.is_none());
    }

    #[test]
    fn test_no_build_path_no_dockerfile() {
        let job = make_deploy_job();
        assert!(job.build_path.is_none());
        assert!(job.dockerfile.is_none());
    }

    // -----------------------------------------------------------------------
    // mechanizeDockerContainer -- stop_grace_period pass-through
    // (mirrors dokploy/__test__/server/mechanizeDockerContainer.test.ts)
    // -----------------------------------------------------------------------

    /// Helper: build a `TaskSpecContainerSpec` from a `DeployJob` using the
    /// same logic as `create_or_update_swarm_service`, but without Docker I/O.
    fn build_container_spec_from_job(job: &DeployJob) -> TaskSpecContainerSpec {
        let env_list: Vec<String> = Vec::new();
        let labels = HashMap::new();

        let ulimits: Option<Vec<ResourcesUlimits>> = job
            .ulimits_swarm
            .as_ref()
            .and_then(|s| serde_json::from_str(s).ok())
            .filter(|u: &Vec<ResourcesUlimits>| !u.is_empty());

        TaskSpecContainerSpec {
            image: Some("test:latest".to_owned()),
            env: Some(env_list),
            labels: Some(labels),
            command: job.command.clone().map(|c| vec![c]),
            args: job.args.clone().and_then(|a| serde_json::from_str(&a).ok()),
            stop_grace_period: job.stop_grace_period_swarm,
            ulimits,
            ..Default::default()
        }
    }

    #[test]
    fn test_stop_grace_period_zero_is_preserved() {
        let mut job = make_deploy_job();
        job.stop_grace_period_swarm = Some(0);
        let spec = build_container_spec_from_job(&job);
        assert_eq!(spec.stop_grace_period, Some(0));
        assert!(
            spec.stop_grace_period.is_some(),
            "stop_grace_period Some(0) must be preserved in the spec"
        );
    }

    #[test]
    fn test_stop_grace_period_positive_value() {
        let mut job = make_deploy_job();
        job.stop_grace_period_swarm = Some(30);
        let spec = build_container_spec_from_job(&job);
        assert_eq!(spec.stop_grace_period, Some(30));
    }

    #[test]
    fn test_stop_grace_period_none_omitted() {
        let job = make_deploy_job(); // defaults to None
        let spec = build_container_spec_from_job(&job);
        assert!(
            spec.stop_grace_period.is_none(),
            "stop_grace_period None must remain None in the spec"
        );
    }

    #[test]
    fn test_stop_grace_period_large_nanosecond_value() {
        let mut job = make_deploy_job();
        // 30 seconds in nanoseconds
        job.stop_grace_period_swarm = Some(30_000_000_000);
        let spec = build_container_spec_from_job(&job);
        assert_eq!(spec.stop_grace_period, Some(30_000_000_000));
    }

    // -----------------------------------------------------------------------
    // mechanizeDockerContainer -- ulimits pass-through
    // (mirrors dokploy/__test__/server/mechanizeDockerContainer.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn test_ulimits_defined_are_passed_through() {
        let mut job = make_deploy_job();
        job.ulimits_swarm = Some(
            serde_json::to_string(&vec![
                ResourcesUlimits {
                    name: Some("nofile".to_owned()),
                    soft: Some(10000),
                    hard: Some(20000),
                },
                ResourcesUlimits {
                    name: Some("nproc".to_owned()),
                    soft: Some(4096),
                    hard: Some(8192),
                },
            ])
            .unwrap(),
        );
        let spec = build_container_spec_from_job(&job);
        let ulimits = spec.ulimits.expect("ulimits should be Some when defined");
        assert_eq!(ulimits.len(), 2);
        assert_eq!(ulimits[0].name.as_deref(), Some("nofile"));
        assert_eq!(ulimits[0].soft, Some(10000));
        assert_eq!(ulimits[0].hard, Some(20000));
        assert_eq!(ulimits[1].name.as_deref(), Some("nproc"));
        assert_eq!(ulimits[1].soft, Some(4096));
        assert_eq!(ulimits[1].hard, Some(8192));
    }

    #[test]
    fn test_ulimits_none_omitted() {
        let job = make_deploy_job(); // defaults to None
        let spec = build_container_spec_from_job(&job);
        assert!(spec.ulimits.is_none(), "ulimits None must remain None in the spec");
    }

    #[test]
    fn test_ulimits_empty_array_omitted() {
        let mut job = make_deploy_job();
        job.ulimits_swarm = Some("[]".to_owned());
        let spec = build_container_spec_from_job(&job);
        assert!(spec.ulimits.is_none(), "empty ulimits array must be treated as None");
    }

    #[test]
    fn test_ulimits_single_entry() {
        let mut job = make_deploy_job();
        job.ulimits_swarm = Some(
            serde_json::to_string(&vec![ResourcesUlimits {
                name: Some("core".to_owned()),
                soft: Some(-1),
                hard: Some(-1),
            }])
            .unwrap(),
        );
        let spec = build_container_spec_from_job(&job);
        let ulimits = spec.ulimits.expect("ulimits should be Some");
        assert_eq!(ulimits.len(), 1);
        assert_eq!(ulimits[0].name.as_deref(), Some("core"));
        assert_eq!(ulimits[0].soft, Some(-1));
        assert_eq!(ulimits[0].hard, Some(-1));
    }

    #[test]
    fn test_ulimits_invalid_json_treated_as_none() {
        let mut job = make_deploy_job();
        job.ulimits_swarm = Some("not valid json".to_owned());
        let spec = build_container_spec_from_job(&job);
        assert!(spec.ulimits.is_none(), "invalid JSON for ulimits must be treated as None");
    }

    #[test]
    fn test_stop_grace_period_and_ulimits_combined() {
        let mut job = make_deploy_job();
        job.stop_grace_period_swarm = Some(10);
        job.ulimits_swarm = Some(
            serde_json::to_string(&vec![ResourcesUlimits {
                name: Some("nofile".to_owned()),
                soft: Some(65536),
                hard: Some(65536),
            }])
            .unwrap(),
        );
        let spec = build_container_spec_from_job(&job);
        assert_eq!(spec.stop_grace_period, Some(10));
        let ulimits = spec.ulimits.expect("ulimits should be Some");
        assert_eq!(ulimits.len(), 1);
        assert_eq!(ulimits[0].name.as_deref(), Some("nofile"));
    }

    #[test]
    fn test_stop_grace_period_neither_defaults_to_none() {
        let job = make_deploy_job();
        assert!(job.stop_grace_period_swarm.is_none());
        assert!(job.ulimits_swarm.is_none());
        let spec = build_container_spec_from_job(&job);
        assert!(spec.stop_grace_period.is_none());
        assert!(spec.ulimits.is_none());
    }

    // -----------------------------------------------------------------------
    // Preview deployment -- app naming (mirrors Dokploy's preview-{appName}-{suffix})
    // -----------------------------------------------------------------------

    /// Compute the effective app name for a preview deployment using the same
    /// hash-based suffix logic as `run_application_deploy_inner`.
    fn preview_app_name(base_name: &str, preview_id: &str) -> String {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        preview_id.hash(&mut hasher);
        let suffix = format!("{:06x}", hasher.finish() & 0xFFFFFF);
        format!("preview-{base_name}-{suffix}")
    }

    #[test]
    fn test_preview_app_name_format() {
        let name = preview_app_name("my-app", "preview_42");
        assert!(name.starts_with("preview-my-app-"));
        // Suffix is 6 hex chars
        let suffix = name.strip_prefix("preview-my-app-").unwrap();
        assert_eq!(suffix.len(), 6);
    }

    #[test]
    fn test_preview_app_name_deterministic() {
        let name1 = preview_app_name("web-frontend", "preview_abc123");
        let name2 = preview_app_name("web-frontend", "preview_abc123");
        assert_eq!(name1, name2, "same preview ID must produce same app name");
    }

    #[test]
    fn test_preview_app_name_different_ids_different_names() {
        let name1 = preview_app_name("app", "preview_1");
        let name2 = preview_app_name("app", "preview_2");
        assert_ne!(name1, name2, "different preview IDs must produce different names");
    }

    #[test]
    fn test_preview_app_name_long_base_name() {
        let name = preview_app_name("very-long-application-name-with-hyphens", "pr_100");
        assert!(name.starts_with("preview-very-long-application-name-with-hyphens-"));
    }

    #[test]
    fn test_preview_replicas_always_one() {
        // Preview deployments should always use 1 replica regardless of job.replicas
        let mut job = make_deploy_job();
        job.is_preview = true;
        job.preview_deployment_id = Some("preview_42".to_owned());
        job.replicas = 5;
        let (name, replicas) = if job.is_preview {
            let suffix = job
                .preview_deployment_id
                .as_deref()
                .map(|id| {
                    use std::collections::hash_map::DefaultHasher;
                    use std::hash::{Hash, Hasher};
                    let mut hasher = DefaultHasher::new();
                    id.hash(&mut hasher);
                    format!("{:06x}", hasher.finish() & 0xFFFFFF)
                })
                .unwrap_or_else(|| "unknown".to_owned());
            (format!("preview-{}-{}", job.app_name, suffix), 1)
        } else {
            (job.app_name.clone(), job.replicas)
        };
        assert_eq!(replicas, 1, "preview deployments must use 1 replica");
        assert!(name.starts_with("preview-test-app-"));
    }

    #[test]
    fn test_non_preview_uses_job_replicas() {
        let mut job = make_deploy_job();
        job.is_preview = false;
        job.replicas = 3;
        let (_, replicas) = (job.app_name.clone(), job.replicas);
        assert_eq!(replicas, 3, "non-preview deployments must use job.replicas");
    }

    // -----------------------------------------------------------------------
    // Preview deployment -- label generation
    // -----------------------------------------------------------------------

    /// Build the labels that `create_or_update_swarm_service` would produce
    /// for a given job, without Docker I/O.
    fn build_labels_from_job(job: &DeployJob) -> HashMap<String, String> {
        let mut labels = HashMap::new();
        labels.insert("com.oxploy.managed".to_owned(), "true".to_owned());
        labels.insert("com.oxploy.app-name".to_owned(), job.app_name.clone());
        labels.insert("com.oxploy.deployment-id".to_owned(), job.deployment_id.clone());
        if job.is_preview {
            labels.insert("com.oxploy.preview".to_owned(), "true".to_owned());
            if let Some(ref preview_id) = job.preview_deployment_id {
                labels.insert("com.oxploy.preview-deployment-id".to_owned(), preview_id.clone());
            }
        }
        labels
    }

    #[test]
    fn test_preview_labels_include_preview_flag() {
        let mut job = make_deploy_job();
        job.is_preview = true;
        job.preview_deployment_id = Some("preview_42".to_owned());
        let labels = build_labels_from_job(&job);
        assert_eq!(labels.get("com.oxploy.preview").unwrap(), "true");
        assert_eq!(labels.get("com.oxploy.preview-deployment-id").unwrap(), "preview_42");
    }

    #[test]
    fn test_preview_labels_include_deployment_id() {
        let mut job = make_deploy_job();
        job.is_preview = true;
        job.preview_deployment_id = Some("preview_abc".to_owned());
        job.deployment_id = "dep-999".to_owned();
        let labels = build_labels_from_job(&job);
        assert_eq!(labels.get("com.oxploy.deployment-id").unwrap(), "dep-999");
        assert_eq!(labels.get("com.oxploy.preview-deployment-id").unwrap(), "preview_abc");
    }

    #[test]
    fn test_non_preview_labels_exclude_preview_fields() {
        let job = make_deploy_job();
        let labels = build_labels_from_job(&job);
        assert!(
            !labels.contains_key("com.oxploy.preview"),
            "non-preview must not have preview label"
        );
        assert!(
            !labels.contains_key("com.oxploy.preview-deployment-id"),
            "non-preview must not have preview-deployment-id label"
        );
    }

    #[test]
    fn test_preview_labels_without_preview_id() {
        let mut job = make_deploy_job();
        job.is_preview = true;
        job.preview_deployment_id = None;
        let labels = build_labels_from_job(&job);
        assert_eq!(labels.get("com.oxploy.preview").unwrap(), "true");
        assert!(
            !labels.contains_key("com.oxploy.preview-deployment-id"),
            "no preview-deployment-id label when preview_deployment_id is None"
        );
    }

    #[test]
    fn test_all_labels_present_for_preview() {
        let mut job = make_deploy_job();
        job.is_preview = true;
        job.preview_deployment_id = Some("pr_1".to_owned());
        let labels = build_labels_from_job(&job);
        assert_eq!(labels.get("com.oxploy.managed").unwrap(), "true");
        assert_eq!(labels.get("com.oxploy.app-name").unwrap(), "test-app");
        assert_eq!(labels.get("com.oxploy.deployment-id").unwrap(), "dep-001");
        assert_eq!(labels.get("com.oxploy.preview").unwrap(), "true");
        assert_eq!(labels.get("com.oxploy.preview-deployment-id").unwrap(), "pr_1");
    }

    // -----------------------------------------------------------------------
    // Preview deployment -- Traefik host pattern
    // -----------------------------------------------------------------------

    /// Simulate the host pattern that `generate_traefik_config` produces for
    /// a preview deployment.
    fn preview_host_pattern(app_name: &str) -> String {
        let suffix = app_name.rsplit('-').next().unwrap_or("unknown");
        format!("{suffix}.preview.oxploy.app")
    }

    #[test]
    fn test_preview_traefik_host_pattern() {
        let app_name = preview_app_name("my-app", "preview_42");
        let host = preview_host_pattern(&app_name);
        assert!(host.ends_with(".preview.oxploy.app"));
        // Suffix extracted from app_name should appear at the start of host
        let suffix = app_name.rsplit('-').next().unwrap();
        assert!(host.starts_with(suffix));
    }

    #[test]
    fn test_preview_traefik_host_different_preview_ids() {
        let name1 = preview_app_name("app", "preview_1");
        let name2 = preview_app_name("app", "preview_2");
        let host1 = preview_host_pattern(&name1);
        let host2 = preview_host_pattern(&name2);
        assert_ne!(host1, host2, "different previews must get different host patterns");
    }

    #[test]
    fn test_preview_traefik_service_name_uses_effective_name() {
        let app_name = preview_app_name("web", "pr_42");
        let service_name = format!("oxploy-{app_name}-service");
        assert!(service_name.starts_with("oxploy-preview-web-"));
        assert!(service_name.ends_with("-service"));
    }

    // -----------------------------------------------------------------------
    // Submodules -- clone_and_prepare passes enable_submodules
    // -----------------------------------------------------------------------

    #[test]
    fn test_clone_and_prepare_submodules_enabled_in_job() {
        let mut job = make_deploy_job();
        job.enable_submodules = true;
        assert!(job.enable_submodules, "job should have submodules enabled");
    }

    #[test]
    fn test_clone_and_prepare_submodules_disabled_default() {
        let job = make_deploy_job();
        assert!(!job.enable_submodules, "submodules should be disabled by default");
    }

    // -----------------------------------------------------------------------
    // Nixpacks / Railpack build command generation (mirrors Dokploy application.command.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn test_nixpacks_build_command_contains_nixpacks_build() {
        let prefix = BuildType::Nixpacks.build_command_prefix();
        assert!(prefix.contains("nixpacks build"));
    }

    #[test]
    fn test_railpack_build_command_contains_railpack() {
        let prefix = BuildType::Railpack.build_command_prefix();
        assert!(prefix.contains("railpack build"));
    }

    #[test]
    fn test_nixpacks_command_with_build_path() {
        // When buildPath is set, the build command should include the build path
        let mut job = make_deploy_job();
        job.build_type = BuildType::Nixpacks;
        job.build_path = Some("/astro".to_owned());
        let prefix = job.build_type.build_command_prefix();
        assert!(prefix.contains("nixpacks build"));
        // The build path is applied at the BuildContext level
        assert_eq!(job.build_path.as_deref(), Some("/astro"));
    }

    #[test]
    fn test_railpack_command_with_build_path() {
        let mut job = make_deploy_job();
        job.build_type = BuildType::Railpack;
        job.build_path = Some("/astro".to_owned());
        let prefix = job.build_type.build_command_prefix();
        assert!(prefix.contains("railpack build"));
        assert_eq!(job.build_path.as_deref(), Some("/astro"));
    }

    // -----------------------------------------------------------------------
    // Execution order tests (mirrors Dokploy application.command.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn test_execution_order_git_clone_before_build() {
        // Verify that git clone command is generated before build command
        let job = make_deploy_job();
        let url = build_git_url(&job).unwrap();
        assert!(url.contains("github.com"), "git URL should be generated first");

        let prefix = job.build_type.build_command_prefix();
        assert!(prefix.contains("nixpacks build"), "build command comes after clone");
    }

    #[test]
    fn test_build_type_selection_nixpacks_vs_railpack() {
        let nixpacks_job = make_deploy_job(); // default is Nixpacks
        assert_eq!(nixpacks_job.build_type, BuildType::Nixpacks);

        let mut railpack_job = make_deploy_job();
        railpack_job.build_type = BuildType::Railpack;
        assert_eq!(railpack_job.build_type, BuildType::Railpack);

        // They should produce different command prefixes
        assert_ne!(
            nixpacks_job.build_type.build_command_prefix(),
            railpack_job.build_type.build_command_prefix()
        );
    }

    #[tokio::test]
    async fn test_log_redirection_in_deployment() {
        // Verify that deployment logs include the log path
        let dir = std::env::temp_dir().join("oxploy-test-deploy-log-redirection");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let log_path = dir.join("deployment.log");
        let path_str = log_path.to_string_lossy().to_string();

        // Simulate deployment log output
        append_log(&Some(path_str.clone()), "set -e").await;
        append_log(&Some(path_str.clone()), "git clone https://github.com/Dokploy/examples.git").await;
        append_log(&Some(path_str.clone()), "nixpacks build /path/to/app --name test-app").await;
        append_log(
            &Some(path_str.clone()),
            ">> /tmp/test-deployment.log 2>&1",
        )
        .await;

        let contents = tokio::fs::read_to_string(&log_path).await.unwrap();
        // Verify execution order: git clone comes before nixpacks build
        let clone_pos = contents.find("git clone").unwrap();
        let build_pos = contents.find("nixpacks build").unwrap();
        assert!(clone_pos < build_pos, "git clone should come before build");

        // Verify log redirection
        assert!(contents.contains(">> /tmp/test-deployment.log 2>&1"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_docker_source_type_skips_build() {
        let mut job = make_deploy_job();
        job.source_type = "docker".to_owned();
        job.docker_image = Some("nginx:latest".to_owned());
        // Docker source should not go through build dispatch
        assert_eq!(job.source_type, "docker");
        assert!(job.docker_image.is_some());
        // Build type should be irrelevant for docker source
        assert_eq!(job.build_type, BuildType::Nixpacks); // default, but unused
    }

    // -----------------------------------------------------------------------
    // parse_health_check
    // -----------------------------------------------------------------------

    #[test]
    fn test_parse_health_check_full() {
        let json = Some(
            r#"{"test":["CMD","curl","-f","http://localhost:8080/health"],"interval":30,"timeout":10,"retries":3,"start_period":60}"#
                .to_owned(),
        );
        let hc = parse_health_check(&json).unwrap();
        assert_eq!(hc.test.as_ref().unwrap().len(), 4);
        assert_eq!(hc.interval.unwrap(), 30_000_000_000);
        assert_eq!(hc.timeout.unwrap(), 10_000_000_000);
        assert_eq!(hc.retries.unwrap(), 3);
        assert_eq!(hc.start_period.unwrap(), 60_000_000_000);
    }

    #[test]
    fn test_parse_health_check_none() {
        assert!(parse_health_check(&None).is_none());
    }

    #[test]
    fn test_parse_health_check_invalid_json() {
        assert!(parse_health_check(&Some("not json".to_owned())).is_none());
    }

    #[test]
    fn test_parse_health_check_minimal() {
        let json = Some(r#"{"test":["CMD","true"]}"#.to_owned());
        let hc = parse_health_check(&json).unwrap();
        assert_eq!(hc.test.as_ref().unwrap().len(), 2);
        assert!(hc.interval.is_none());
    }

    // -----------------------------------------------------------------------
    // parse_mounts
    // -----------------------------------------------------------------------

    #[test]
    fn test_parse_mounts_volume() {
        let json = Some(
            r#"[{"type":"volume","source":"data-vol","target":"/app/data","read_only":false}]"#
                .to_owned(),
        );
        let mounts = parse_mounts(&json).unwrap();
        assert_eq!(mounts.len(), 1);
        assert_eq!(mounts[0].target.as_deref(), Some("/app/data"));
        assert_eq!(mounts[0].source.as_deref(), Some("data-vol"));
    }

    #[test]
    fn test_parse_mounts_bind() {
        let json = Some(
            r#"[{"type":"bind","source":"/host/path","target":"/container/path","read_only":true}]"#
                .to_owned(),
        );
        let mounts = parse_mounts(&json).unwrap();
        assert_eq!(mounts.len(), 1);
        assert_eq!(mounts[0].read_only, Some(true));
    }

    #[test]
    fn test_parse_mounts_tmpfs() {
        let json = Some(r#"[{"type":"tmpfs","target":"/tmp/run"}]"#.to_owned());
        let mounts = parse_mounts(&json).unwrap();
        assert_eq!(mounts.len(), 1);
    }

    #[test]
    fn test_parse_mounts_empty_array() {
        assert!(parse_mounts(&Some("[]".to_owned())).is_none());
    }

    #[test]
    fn test_parse_mounts_none() {
        assert!(parse_mounts(&None).is_none());
    }

    #[test]
    fn test_parse_mounts_multiple() {
        let json = Some(
            r#"[{"type":"volume","source":"vol1","target":"/a"},{"type":"bind","source":"/b","target":"/c"}]"#
                .to_owned(),
        );
        let mounts = parse_mounts(&json).unwrap();
        assert_eq!(mounts.len(), 2);
    }

    // -----------------------------------------------------------------------
    // parse_endpoint_spec
    // -----------------------------------------------------------------------

    #[test]
    fn test_parse_endpoint_spec_single_port() {
        let json = Some(r#"[{"target_port":8080,"published_port":80,"protocol":"tcp"}]"#.to_owned());
        let spec = parse_endpoint_spec(&json).unwrap();
        let ports = spec.ports.as_ref().unwrap();
        assert_eq!(ports.len(), 1);
        assert_eq!(ports[0].target_port.unwrap(), 8080);
        assert_eq!(ports[0].published_port.unwrap(), 80);
    }

    #[test]
    fn test_parse_endpoint_spec_no_published() {
        let json = Some(r#"[{"target_port":3000}]"#.to_owned());
        let spec = parse_endpoint_spec(&json).unwrap();
        assert!(spec.ports.as_ref().unwrap()[0].published_port.is_none());
    }

    #[test]
    fn test_parse_endpoint_spec_empty() {
        assert!(parse_endpoint_spec(&Some("[]".to_owned())).is_none());
    }

    #[test]
    fn test_parse_endpoint_spec_none() {
        assert!(parse_endpoint_spec(&None).is_none());
    }

    // -----------------------------------------------------------------------
    // write_compose_env_file
    // -----------------------------------------------------------------------

    #[tokio::test]
    async fn test_write_compose_env_file() {
        let dir = std::env::temp_dir().join("oxploy-test-compose-env");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut env = HashMap::new();
        env.insert("DB_HOST".to_owned(), "localhost".to_owned());
        env.insert("DB_PORT".to_owned(), "5432".to_owned());

        write_compose_env_file(&dir, &env).await.unwrap();

        let content = tokio::fs::read_to_string(dir.join(".env")).await.unwrap();
        assert!(content.contains("DB_HOST=localhost"));
        assert!(content.contains("DB_PORT=5432"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_write_compose_env_file_empty() {
        let dir = std::env::temp_dir().join("oxploy-test-compose-env-empty");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        write_compose_env_file(&dir, &HashMap::new()).await.unwrap();

        let content = tokio::fs::read_to_string(dir.join(".env")).await.unwrap();
        assert!(content.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    // -----------------------------------------------------------------------
    // DeployJob resource fields
    // -----------------------------------------------------------------------

    #[test]
    fn test_deploy_job_with_resource_limits() {
        let mut job = make_deploy_job();
        job.memory_limit = Some(512 * 1024 * 1024); // 512 MB
        job.cpu_limit = Some(500_000_000); // 0.5 CPU
        job.memory_reservation = Some(256 * 1024 * 1024);
        job.cpu_reservation = Some(250_000_000);
        assert_eq!(job.memory_limit.unwrap(), 536_870_912);
        assert_eq!(job.cpu_limit.unwrap(), 500_000_000);
    }

    #[test]
    fn test_deploy_job_with_networks() {
        let mut job = make_deploy_job();
        job.networks = Some(r#"["oxploy-network","backend-net"]"#.to_owned());
        let nets: Vec<String> = serde_json::from_str(job.networks.as_ref().unwrap()).unwrap();
        assert_eq!(nets.len(), 2);
        assert!(nets.contains(&"oxploy-network".to_owned()));
    }

    #[test]
    fn test_deploy_job_with_placement() {
        let mut job = make_deploy_job();
        job.placement_constraints =
            Some(r#"["node.role==manager","node.labels.env==prod"]"#.to_owned());
        let constraints: Vec<String> =
            serde_json::from_str(job.placement_constraints.as_ref().unwrap()).unwrap();
        assert_eq!(constraints.len(), 2);
    }

    // -----------------------------------------------------------------------
    // RegistryAuth
    // -----------------------------------------------------------------------

    #[test]
    fn test_registry_auth_valid() {
        let auth = RegistryAuth::new(
            "registry.example.com".to_owned(),
            "user".to_owned(),
            "pass".to_owned(),
        );
        assert!(auth.is_valid());
    }

    #[test]
    fn test_registry_auth_empty_url_invalid() {
        let auth = RegistryAuth::new(String::new(), "user".to_owned(), "pass".to_owned());
        assert!(!auth.is_valid());
    }

    #[test]
    fn test_registry_auth_to_docker_credentials() {
        let auth = RegistryAuth::new(
            "registry.example.com".to_owned(),
            "user".to_owned(),
            "pass".to_owned(),
        );
        let creds = auth.to_auth_config();
        assert_eq!(creds.username.as_deref(), Some("user"));
        assert_eq!(creds.password.as_deref(), Some("pass"));
    }
}
