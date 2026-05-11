//! Core CRUD services: organization, project, environment, application, compose, deployment, server.
//!
//! Each service function wraps a SeaORM active-model operation with tracing spans
//! and returns `DbErr` on failure. IDs are generated via ULID; text timestamps use
//! RFC 3339 via `chrono::Utc`.

use sea_orm::*;
use tracing::instrument;

use crate::db::entities::enums::{
    ApplicationStatus, BuildType, CertificateType, ComposeType, DeploymentStatus, ScheduleType,
    ServerStatus, ServerTypeEnum, ShellType, SourceType, SourceTypeCompose,
};
use crate::db::entities::{
    application, compose, deployment, environment, organization, project, schedule, server,
    web_server_settings,
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Generate a new ULID string suitable for primary keys.
fn generate_id() -> String {
    ulid::Ulid::new().to_string()
}

/// Current timestamp as an RFC 3339 string (for entities that store `created_at` as text).
fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

// ===========================================================================
// Organization
// ===========================================================================

/// Create a new organization and persist it.
#[instrument(skip(db), fields(org_name = %name))]
pub async fn create_organization(
    db: &DatabaseConnection,
    name: String,
    owner_id: String,
) -> Result<organization::Model, DbErr> {
    let model = organization::ActiveModel {
        id: Set(generate_id()),
        name: Set(name),
        slug: Set(None),
        logo: Set(None),
        created_at: Set(chrono::Utc::now().naive_utc()),
        metadata: Set(None),
        owner_id: Set(owner_id),
    };

    model.insert(db).await
}

/// Find an organization by its primary key.
#[instrument(skip(db), fields(org_id = %id))]
pub async fn find_organization_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<organization::Model>, DbErr> {
    organization::Entity::find_by_id(id.to_owned()).one(db).await
}

/// List all organizations owned by a given user.
#[instrument(skip(db), fields(owner_id = %owner_id))]
pub async fn find_organizations_by_owner(
    db: &DatabaseConnection,
    owner_id: &str,
) -> Result<Vec<organization::Model>, DbErr> {
    organization::Entity::find()
        .filter(organization::Column::OwnerId.eq(owner_id))
        .all(db)
        .await
}

/// Update optional fields on an existing organization.
///
/// Only fields wrapped in `Some(..)` are changed; `None` means "leave as-is".
#[instrument(skip(db), fields(org_id = %id))]
pub async fn update_organization(
    db: &DatabaseConnection,
    id: &str,
    name: Option<String>,
    slug: Option<String>,
) -> Result<organization::Model, DbErr> {
    let existing = organization::Entity::find_by_id(id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("organization {id} not found")))?;

    let mut active: organization::ActiveModel = existing.into();

    if let Some(val) = name {
        active.name = Set(val);
    }
    if let Some(val) = slug {
        active.slug = Set(Some(val));
    }

    active.update(db).await
}

// ===========================================================================
// Project
// ===========================================================================

/// Create a new project inside an organization.
#[instrument(skip(db), fields(project_name = %name, org_id = %organization_id))]
pub async fn create_project(
    db: &DatabaseConnection,
    name: String,
    organization_id: String,
) -> Result<project::Model, DbErr> {
    let model = project::ActiveModel {
        project_id: Set(generate_id()),
        name: Set(name),
        description: Set(None),
        created_at: Set(now_rfc3339()),
        organization_id: Set(organization_id),
        env: Set(String::new()),
    };

    model.insert(db).await
}

/// Find a project by its primary key (`projectId`).
#[instrument(skip(db), fields(project_id = %project_id))]
pub async fn find_project_by_id(
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<Option<project::Model>, DbErr> {
    project::Entity::find_by_id(project_id.to_owned()).one(db).await
}

/// List all projects belonging to an organization.
#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_projects_by_organization(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<project::Model>, DbErr> {
    project::Entity::find()
        .filter(project::Column::OrganizationId.eq(org_id))
        .all(db)
        .await
}

/// Update optional fields on an existing project.
#[instrument(skip(db), fields(project_id = %project_id))]
pub async fn update_project(
    db: &DatabaseConnection,
    project_id: &str,
    name: Option<String>,
    description: Option<String>,
) -> Result<project::Model, DbErr> {
    let existing = project::Entity::find_by_id(project_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("project {project_id} not found")))?;

    let mut active: project::ActiveModel = existing.into();

    if let Some(val) = name {
        active.name = Set(val);
    }
    if let Some(val) = description {
        active.description = Set(Some(val));
    }

    active.update(db).await
}

/// Delete a project by its primary key.
#[instrument(skip(db), fields(project_id = %project_id))]
pub async fn delete_project(
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<DeleteResult, DbErr> {
    project::Entity::delete_by_id(project_id.to_owned())
        .exec(db)
        .await
}

/// List all projects (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_projects(
    db: &DatabaseConnection,
) -> Result<Vec<project::Model>, DbErr> {
    project::Entity::find().all(db).await
}

// ===========================================================================
// Environment
// ===========================================================================

/// Create a new environment inside a project.
#[instrument(skip(db), fields(env_name = %name, project_id = %project_id))]
pub async fn create_environment(
    db: &DatabaseConnection,
    name: String,
    project_id: String,
) -> Result<environment::Model, DbErr> {
    let model = environment::ActiveModel {
        environment_id: Set(generate_id()),
        name: Set(name),
        description: Set(None),
        created_at: Set(now_rfc3339()),
        env: Set(String::new()),
        project_id: Set(project_id),
        is_default: Set(false),
    };

    model.insert(db).await
}

/// List all environments in a project.
#[instrument(skip(db), fields(project_id = %project_id))]
pub async fn find_environments_by_project(
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<Vec<environment::Model>, DbErr> {
    environment::Entity::find()
        .filter(environment::Column::ProjectId.eq(project_id))
        .all(db)
        .await
}

// ===========================================================================
// Application
// ===========================================================================

/// Create a new application inside an environment.
///
/// Sensible defaults are applied for required enum/flag fields (status idle,
/// Nixpacks build, no submodules, single replica, etc.). All optional fields
/// are left as `NotSet` so SeaORM will use the database defaults.
#[instrument(skip(db), fields(app_name = %app_name, env_id = %environment_id))]
pub async fn create_application(
    db: &DatabaseConnection,
    name: String,
    app_name: String,
    environment_id: String,
) -> Result<application::Model, DbErr> {
    let model = application::ActiveModel {
        application_id: Set(generate_id()),
        name: Set(name),
        app_name: Set(app_name),
        description: Set(None),
        env: Set(None),
        preview_env: Set(None),
        watch_paths: Set(None),
        preview_build_args: Set(None),
        preview_build_secrets: Set(None),
        preview_labels: Set(None),
        preview_wildcard: Set(None),
        preview_port: Set(None),
        preview_https: Set(None),
        preview_path: Set(None),
        preview_certificate_type: Set(CertificateType::None),
        preview_custom_cert_resolver: Set(None),
        preview_limit: Set(None),
        is_preview_deployments_active: Set(None),
        preview_require_collaborator_permissions: Set(None),
        rollback_active: Set(None),
        build_args: Set(None),
        build_secrets: Set(None),
        memory_reservation: Set(None),
        memory_limit: Set(None),
        cpu_reservation: Set(None),
        cpu_limit: Set(None),
        title: Set(None),
        enabled: Set(None),
        subtitle: Set(None),
        command: Set(None),
        args: Set(None),
        icon: Set(None),
        refresh_token: Set(None),
        source_type: Set(SourceType::Github),
        clean_cache: Set(None),
        repository: Set(None),
        owner: Set(None),
        branch: Set(None),
        build_path: Set(None),
        trigger_type: Set(None),
        auto_deploy: Set(None),
        gitlab_project_id: Set(None),
        gitlab_repository: Set(None),
        gitlab_owner: Set(None),
        gitlab_branch: Set(None),
        gitlab_build_path: Set(None),
        gitlab_path_namespace: Set(None),
        gitea_repository: Set(None),
        gitea_owner: Set(None),
        gitea_branch: Set(None),
        gitea_build_path: Set(None),
        bitbucket_repository: Set(None),
        bitbucket_repository_slug: Set(None),
        bitbucket_owner: Set(None),
        bitbucket_branch: Set(None),
        bitbucket_build_path: Set(None),
        username: Set(None),
        password: Set(None),
        docker_image: Set(None),
        registry_url: Set(None),
        custom_git_url: Set(None),
        custom_git_branch: Set(None),
        custom_git_build_path: Set(None),
        custom_git_ssh_key_id: Set(None),
        enable_submodules: Set(false),
        dockerfile: Set(None),
        docker_context_path: Set(None),
        docker_build_stage: Set(None),
        drop_build_path: Set(None),
        health_check_swarm: Set(None),
        restart_policy_swarm: Set(None),
        placement_swarm: Set(None),
        update_config_swarm: Set(None),
        rollback_config_swarm: Set(None),
        mode_swarm: Set(None),
        labels_swarm: Set(None),
        network_swarm: Set(None),
        stop_grace_period_swarm: Set(None),
        endpoint_spec_swarm: Set(None),
        ulimits_swarm: Set(None),
        replicas: Set(1),
        application_status: Set(ApplicationStatus::Idle),
        build_type: Set(BuildType::Nixpacks),
        railpack_version: Set(None),
        heroku_version: Set(None),
        publish_directory: Set(None),
        is_static_spa: Set(None),
        create_env_file: Set(false),
        created_at: Set(now_rfc3339()),
        registry_id: Set(None),
        rollback_registry_id: Set(None),
        environment_id: Set(environment_id),
        github_id: Set(None),
        gitlab_id: Set(None),
        gitea_id: Set(None),
        bitbucket_id: Set(None),
        server_id: Set(None),
        build_server_id: Set(None),
        build_registry_id: Set(None),
    };

    model.insert(db).await
}

/// Find an application by its primary key.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn find_application_by_id(
    db: &DatabaseConnection,
    application_id: &str,
) -> Result<Option<application::Model>, DbErr> {
    application::Entity::find_by_id(application_id.to_owned())
        .one(db)
        .await
}

/// List all applications in an environment.
#[instrument(skip(db), fields(env_id = %env_id))]
pub async fn find_applications_by_environment(
    db: &DatabaseConnection,
    env_id: &str,
) -> Result<Vec<application::Model>, DbErr> {
    application::Entity::find()
        .filter(application::Column::EnvironmentId.eq(env_id))
        .all(db)
        .await
}

/// List all applications (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_applications(
    db: &DatabaseConnection,
) -> Result<Vec<application::Model>, DbErr> {
    application::Entity::find().all(db).await
}

/// Update an application by primary key.
///
/// Takes an active model with the `application_id` set and applies it.
#[instrument(skip(db, active))]
pub async fn update_application(
    db: &DatabaseConnection,
    active: application::ActiveModel,
) -> Result<application::Model, DbErr> {
    active.update(db).await
}

/// Delete an application by primary key.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn delete_application(
    db: &DatabaseConnection,
    application_id: &str,
) -> Result<DeleteResult, DbErr> {
    application::Entity::delete_by_id(application_id.to_owned())
        .exec(db)
        .await
}

// ===========================================================================
// Compose
// ===========================================================================

/// Create a new compose service inside an environment.
///
/// Defaults to GitHub source and Docker Compose type. Most fields are set to
/// sensible empty/zero defaults.
#[instrument(skip(db), fields(compose_name = %name, app_name = %app_name))]
pub async fn create_compose(
    db: &DatabaseConnection,
    name: String,
    app_name: String,
    environment_id: String,
    compose_file: String,
) -> Result<compose::Model, DbErr> {
    let model = compose::ActiveModel {
        compose_id: Set(generate_id()),
        name: Set(name),
        app_name: Set(app_name),
        description: Set(None),
        env: Set(None),
        compose_file: Set(compose_file),
        refresh_token: Set(None),
        source_type: Set(SourceTypeCompose::Github),
        compose_type: Set(ComposeType::DockerCompose),
        repository: Set(None),
        owner: Set(None),
        branch: Set(None),
        auto_deploy: Set(None),
        gitlab_project_id: Set(None),
        gitlab_repository: Set(None),
        gitlab_owner: Set(None),
        gitlab_branch: Set(None),
        gitlab_path_namespace: Set(None),
        bitbucket_repository: Set(None),
        bitbucket_repository_slug: Set(None),
        bitbucket_owner: Set(None),
        bitbucket_branch: Set(None),
        gitea_repository: Set(None),
        gitea_owner: Set(None),
        gitea_branch: Set(None),
        custom_git_url: Set(None),
        custom_git_branch: Set(None),
        custom_git_ssh_key_id: Set(None),
        command: Set(String::new()),
        enable_submodules: Set(false),
        compose_path: Set(String::new()),
        suffix: Set(String::new()),
        randomize: Set(false),
        isolated_deployment: Set(false),
        isolated_deployments_volume: Set(false),
        trigger_type: Set(None),
        compose_status: Set(ApplicationStatus::Idle),
        environment_id: Set(environment_id),
        created_at: Set(now_rfc3339()),
        watch_paths: Set(None),
        github_id: Set(None),
        gitlab_id: Set(None),
        bitbucket_id: Set(None),
        gitea_id: Set(None),
        server_id: Set(None),
    };

    model.insert(db).await
}

/// Find a compose service by its primary key.
#[instrument(skip(db), fields(compose_id = %compose_id))]
pub async fn find_compose_by_id(
    db: &DatabaseConnection,
    compose_id: &str,
) -> Result<Option<compose::Model>, DbErr> {
    compose::Entity::find_by_id(compose_id.to_owned()).one(db).await
}

/// List all compose services (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_composes(
    db: &DatabaseConnection,
) -> Result<Vec<compose::Model>, DbErr> {
    compose::Entity::find().all(db).await
}

/// Update a compose service by primary key.
#[instrument(skip(db, active))]
pub async fn update_compose(
    db: &DatabaseConnection,
    active: compose::ActiveModel,
) -> Result<compose::Model, DbErr> {
    active.update(db).await
}

/// Delete a compose service by primary key.
#[instrument(skip(db), fields(compose_id = %compose_id))]
pub async fn delete_compose(
    db: &DatabaseConnection,
    compose_id: &str,
) -> Result<DeleteResult, DbErr> {
    compose::Entity::delete_by_id(compose_id.to_owned())
        .exec(db)
        .await
}

// ===========================================================================
// Deployment
// ===========================================================================

/// Create a new deployment record.
///
/// Status defaults to `Running`. All association IDs are left as `None` and can
/// be set later via `update_deployment_*` helpers.
#[instrument(skip(db), fields(deployment_title = %title))]
pub async fn create_deployment(
    db: &DatabaseConnection,
    title: String,
    log_path: String,
) -> Result<deployment::Model, DbErr> {
    let model = deployment::ActiveModel {
        deployment_id: Set(generate_id()),
        title: Set(title),
        description: Set(None),
        status: Set(Some(DeploymentStatus::Running)),
        log_path: Set(log_path),
        pid: Set(None),
        application_id: Set(None),
        compose_id: Set(None),
        server_id: Set(None),
        is_preview_deployment: Set(None),
        preview_deployment_id: Set(None),
        created_at: Set(now_rfc3339()),
        started_at: Set(None),
        finished_at: Set(None),
        error_message: Set(None),
        schedule_id: Set(None),
        backup_id: Set(None),
        rollback_id: Set(None),
        volume_backup_id: Set(None),
        build_server_id: Set(None),
    };

    model.insert(db).await
}

/// Update the status of an existing deployment.
#[instrument(skip(db), fields(deployment_id = %deployment_id))]
pub async fn update_deployment_status(
    db: &DatabaseConnection,
    deployment_id: &str,
    status: DeploymentStatus,
) -> Result<deployment::Model, DbErr> {
    let existing = deployment::Entity::find_by_id(deployment_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| {
            DbErr::RecordNotFound(format!("deployment {deployment_id} not found"))
        })?;

    let mut active: deployment::ActiveModel = existing.into();
    active.status = Set(Some(status));

    // Auto-set finished_at when the deployment reaches a terminal state.
    if matches!(
        status,
        DeploymentStatus::Done | DeploymentStatus::Error | DeploymentStatus::Cancelled
    ) {
        active.finished_at = Set(Some(now_rfc3339()));
    }

    active.update(db).await
}

/// Find a deployment by its primary key.
#[instrument(skip(db), fields(deployment_id = %deployment_id))]
pub async fn find_deployment_by_id(
    db: &DatabaseConnection,
    deployment_id: &str,
) -> Result<Option<deployment::Model>, DbErr> {
    deployment::Entity::find_by_id(deployment_id.to_owned()).one(db).await
}

// ===========================================================================
// Server
// ===========================================================================

/// Create a new remote server attached to an organization.
///
/// Defaults to active status, deploy type, and an empty metrics config.
#[instrument(skip(db), fields(server_name = %name, org_id = %organization_id))]
pub async fn create_server(
    db: &DatabaseConnection,
    name: String,
    ip_address: String,
    port: i32,
    username: String,
    app_name: String,
    organization_id: String,
) -> Result<server::Model, DbErr> {
    let model = server::ActiveModel {
        server_id: Set(generate_id()),
        name: Set(name),
        description: Set(None),
        ip_address: Set(ip_address),
        port: Set(port),
        username: Set(username),
        app_name: Set(app_name),
        enable_docker_cleanup: Set(false),
        created_at: Set(now_rfc3339()),
        organization_id: Set(organization_id),
        server_status: Set(ServerStatus::Active),
        server_type: Set(ServerTypeEnum::Deploy),
        command: Set(String::new()),
        ssh_key_id: Set(None),
        metrics_config: Set(serde_json::json!({})),
    };

    model.insert(db).await
}

/// Find a server by its primary key.
#[instrument(skip(db), fields(server_id = %server_id))]
pub async fn find_server_by_id(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<Option<server::Model>, DbErr> {
    server::Entity::find_by_id(server_id.to_owned()).one(db).await
}

/// List all servers belonging to an organization.
#[instrument(skip(db), fields(org_id = %org_id))]
pub async fn find_servers_by_organization(
    db: &DatabaseConnection,
    org_id: &str,
) -> Result<Vec<server::Model>, DbErr> {
    server::Entity::find()
        .filter(server::Column::OrganizationId.eq(org_id))
        .all(db)
        .await
}

/// List all servers (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_servers(
    db: &DatabaseConnection,
) -> Result<Vec<server::Model>, DbErr> {
    server::Entity::find().all(db).await
}

/// Update a server by primary key.
#[instrument(skip(db, active))]
pub async fn update_server(
    db: &DatabaseConnection,
    active: server::ActiveModel,
) -> Result<server::Model, DbErr> {
    active.update(db).await
}

/// Delete a server by primary key.
#[instrument(skip(db), fields(server_id = %server_id))]
pub async fn delete_server(
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<DeleteResult, DbErr> {
    server::Entity::delete_by_id(server_id.to_owned())
        .exec(db)
        .await
}

// ===========================================================================
// Schedule
// ===========================================================================

/// Create a new schedule.
#[instrument(skip(db), fields(schedule_name = %name))]
pub async fn create_schedule(
    db: &DatabaseConnection,
    name: String,
    cron_expression: String,
    command: String,
    shell_type: ShellType,
    schedule_type: ScheduleType,
    service_id: String,
) -> Result<schedule::Model, DbErr> {
    let model = schedule::ActiveModel {
        schedule_id: Set(generate_id()),
        name: Set(name),
        description: Set(None),
        cron_expression: Set(cron_expression),
        app_name: Set(String::new()),
        service_name: Set(None),
        shell_type: Set(shell_type),
        schedule_type: Set(schedule_type),
        command: Set(command),
        script: Set(None),
        application_id: Set(None),
        compose_id: Set(None),
        server_id: Set(None),
        user_id: Set(None),
        enabled: Set(true),
        timezone: Set(None),
        created_at: Set(now_rfc3339()),
    };
    model.insert(db).await
}

/// Find a schedule by its primary key.
#[instrument(skip(db), fields(schedule_id = %schedule_id))]
pub async fn find_schedule_by_id(
    db: &DatabaseConnection,
    schedule_id: &str,
) -> Result<Option<schedule::Model>, DbErr> {
    schedule::Entity::find_by_id(schedule_id.to_owned()).one(db).await
}

/// List all schedules (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_schedules(
    db: &DatabaseConnection,
) -> Result<Vec<schedule::Model>, DbErr> {
    schedule::Entity::find().all(db).await
}

/// Update a schedule by primary key.
#[instrument(skip(db, active))]
pub async fn update_schedule(
    db: &DatabaseConnection,
    active: schedule::ActiveModel,
) -> Result<schedule::Model, DbErr> {
    active.update(db).await
}

/// Delete a schedule by primary key.
#[instrument(skip(db), fields(schedule_id = %schedule_id))]
pub async fn delete_schedule(
    db: &DatabaseConnection,
    schedule_id: &str,
) -> Result<DeleteResult, DbErr> {
    schedule::Entity::delete_by_id(schedule_id.to_owned())
        .exec(db)
        .await
}

// ===========================================================================
// Web Server Settings (singleton)
// ===========================================================================

/// Get the web server settings row by ID (conventionally "default").
#[instrument(skip(db))]
pub async fn find_web_server_settings(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<web_server_settings::Model>, DbErr> {
    web_server_settings::Entity::find_by_id(id.to_owned()).one(db).await
}

/// Update web server settings.
#[instrument(skip(db))]
pub async fn update_web_server_settings(
    db: &DatabaseConnection,
    active: web_server_settings::ActiveModel,
) -> Result<web_server_settings::Model, DbErr> {
    active.update(db).await
}
