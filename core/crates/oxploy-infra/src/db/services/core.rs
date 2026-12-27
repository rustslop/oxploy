//! Core CRUD services: organization, project, environment, application, compose, deployment, server.
//!
//! Each service function wraps a SeaORM active-model operation with tracing spans
//! and returns `DbErr` on failure. IDs are generated via ULID; text timestamps use
//! RFC 3339 via `chrono::Utc`.

#![allow(clippy::wildcard_imports)]

use sea_orm::*;
use tracing::instrument;

use oxploy_domain::DomainError;
use oxploy_domain::service_dependency::{DependencyEdge, ServiceKind, ServiceRef};

use crate::db::entities::enums::{
    ApplicationStatus, BuildType, CertificateType, ComposeType, DeploymentStatus, ScheduleType,
    ServerStatus, ServerTypeEnum, ShellType, SourceType, SourceTypeCompose,
};
use crate::db::entities::{
    application, application_server, backup, compose, compose_policy, compose_service_database,
    deployment, environment, member, organization, project, schedule, server, service_dependency,
    web_server_settings,
};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Generate a new ULID string suitable for primary keys.
pub fn generate_id() -> String {
    ulid::Ulid::new().to_string()
}

/// Current timestamp as an RFC 3339 string (for entities that store `created_at` as text).
fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

// ===========================================================================
// Organization
// ===========================================================================

/// Create a new organization and persist it along with an owner membership row.
#[instrument(skip(db), fields(org_name = %name))]
pub async fn create_organization(
    db: &DatabaseConnection,
    name: String,
    owner_id: String,
) -> Result<organization::Model, DbErr> {
    let txn = db.begin().await?;
    let org = create_organization_in_txn(&txn, name, owner_id).await?;
    txn.commit().await?;
    Ok(org)
}

/// Create an organization, its owner membership and its `everyone` group
/// inside a transaction the caller began and commits.
#[instrument(skip(db), fields(org_name = %name))]
pub async fn create_organization_in_txn(
    db: &impl ConnectionTrait,
    name: String,
    owner_id: String,
) -> Result<organization::Model, DbErr> {
    let now = chrono::Utc::now().naive_utc();
    let org_id = generate_id();

    let org = organization::ActiveModel {
        id: Set(org_id.clone()),
        name: Set(name),
        slug: Set(None),
        logo: Set(None),
        created_at: Set(now),
        metadata: Set(None),
        owner_id: Set(owner_id.clone()),
        default_role: Set(None),
    }
    .insert(db)
    .await?;

    member::ActiveModel {
        id: Set(generate_id()),
        organization_id: Set(org_id.clone()),
        user_id: Set(owner_id),
        role: Set("owner".to_owned()),
        created_at: Set(now),
        team_id: Set(None),
        is_default: Set(true),
        can_create_projects: Set(true),
        can_access_to_ssh_keys: Set(true),
        can_create_services: Set(true),
        can_delete_projects: Set(true),
        can_delete_services: Set(true),
        can_access_to_docker: Set(true),
        can_access_to_api: Set(true),
        can_access_to_git_providers: Set(true),
        can_access_to_traefik_files: Set(true),
        can_delete_environments: Set(true),
        can_create_environments: Set(true),
        accessed_projects: Set(None),
        accessed_environments: Set(None),
        accessed_services: Set(None),
        accessed_git_providers: Set(None),
        accessed_servers: Set(None),
        environment_access_tiers: Set(None),
    }
    .insert(db)
    .await?;

    super::groups::create_everyone_group(db, &org_id).await?;
    Ok(org)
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
    organization::Entity::find().filter(organization::Column::OwnerId.eq(owner_id)).all(db).await
}

/// List all organizations.
#[instrument(skip(db))]
pub async fn find_all_organizations(
    db: &DatabaseConnection,
) -> Result<Vec<organization::Model>, DbErr> {
    organization::Entity::find().all(db).await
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
        updated_at: Set(now_rfc3339()),
        organization_id: Set(organization_id),
        env: Set(String::new()),
    };

    let project = model.insert(db).await?;

    // Create a default "production" environment for the new project.
    let env_model = environment::ActiveModel {
        environment_id: Set(generate_id()),
        name: Set("production".into()),
        description: Set(None),
        created_at: Set(now_rfc3339()),
        env: Set(String::new()),
        project_id: Set(project.project_id.clone()),
        is_default: Set(true),
    };
    env_model.insert(db).await?;

    Ok(project)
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
    project::Entity::find().filter(project::Column::OrganizationId.eq(org_id)).all(db).await
}

/// Update optional fields on an existing project.
#[instrument(skip_all, fields(project_id = %project_id))]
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
    service_dependency::Entity::delete_many()
        .filter(service_dependency::Column::ProjectId.eq(project_id))
        .exec(db)
        .await?;
    compose_policy::Entity::delete_by_id(project_id.to_owned()).exec(db).await?;
    project::Entity::delete_by_id(project_id.to_owned()).exec(db).await
}

/// List all projects (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_projects(db: &DatabaseConnection) -> Result<Vec<project::Model>, DbErr> {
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
    environment::Entity::find().filter(environment::Column::ProjectId.eq(project_id)).all(db).await
}

/// Find a single environment by its primary key (`environmentId`).
#[instrument(skip(db), fields(environment_id = %environment_id))]
pub async fn find_environment_by_id(
    db: &DatabaseConnection,
    environment_id: &str,
) -> Result<Option<environment::Model>, DbErr> {
    environment::Entity::find_by_id(environment_id.to_owned()).one(db).await
}

/// Duplicate an environment within the same project.
///
/// Creates a new environment with the given name, copying the description
/// and environment variables from the source. The new environment is not
/// marked as default.
#[instrument(skip_all, fields(source_id = %source_environment_id, new_name = %name))]
pub async fn duplicate_environment(
    db: &DatabaseConnection,
    source_environment_id: &str,
    name: String,
    description: Option<String>,
) -> Result<environment::Model, DbErr> {
    let source = environment::Entity::find_by_id(source_environment_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| {
        DbErr::RecordNotFound(format!("environment {source_environment_id} not found"))
    })?;

    let model = environment::ActiveModel {
        environment_id: Set(generate_id()),
        name: Set(name),
        description: Set(description.or(source.description)),
        created_at: Set(now_rfc3339()),
        env: Set(source.env),
        project_id: Set(source.project_id),
        is_default: Set(false),
    };

    model.insert(db).await
}

/// Duplicate a project within the same organization.
///
/// Creates a new project with the given name, copying the description
/// from the source. A default "production" environment is created for the
/// new project (mirroring `create_project` behavior). Environment variables
/// from the source project are also copied.
#[instrument(skip_all, fields(source_id = %source_project_id, new_name = %name))]
pub async fn duplicate_project(
    db: &DatabaseConnection,
    source_project_id: &str,
    name: String,
    description: Option<String>,
) -> Result<project::Model, DbErr> {
    let source = project::Entity::find_by_id(source_project_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("project {source_project_id} not found")))?;

    let model = project::ActiveModel {
        project_id: Set(generate_id()),
        name: Set(name),
        description: Set(description.or(source.description)),
        created_at: Set(now_rfc3339()),
        updated_at: Set(now_rfc3339()),
        organization_id: Set(source.organization_id),
        env: Set(source.env),
    };

    let new_project = model.insert(db).await?;

    // Create a default "production" environment for the new project.
    let env_model = environment::ActiveModel {
        environment_id: Set(generate_id()),
        name: Set("production".into()),
        description: Set(None),
        created_at: Set(now_rfc3339()),
        env: Set(String::new()),
        project_id: Set(new_project.project_id.clone()),
        is_default: Set(true),
    };
    env_model.insert(db).await?;

    Ok(new_project)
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
        preview_url_template: Set(None),
        is_pr_deployments_public_enabled: Set(None),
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
        azure_project: Set(None),
        azure_repository: Set(None),
        azure_branch: Set(None),
        azure_build_path: Set(None),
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
        needs_redeploy: Set(false),
        build_type: Set(BuildType::Nixpacks),
        railpack_version: Set(None),
        heroku_version: Set(None),
        publish_directory: Set(None),
        is_static_spa: Set(None),
        create_env_file: Set(false),
        created_at: Set(now_rfc3339()),
        updated_at: Set(now_rfc3339()),
        registry_id: Set(None),
        rollback_registry_id: Set(None),
        environment_id: Set(environment_id),
        github_id: Set(None),
        gitlab_id: Set(None),
        gitea_id: Set(None),
        bitbucket_id: Set(None),
        azure_devops_id: Set(None),
        server_id: Set(None),
        network_id: Set(None),
        build_server_id: Set(None),
        build_registry_id: Set(None),
        network_ids: Set(None),
        detach_default_network: Set(false),
        // The column's default (`never`).
        cancel_superseded: NotSet,
        // Health check defaults come from the schema (`health_check_enabled = false`, etc.).
        health_check_enabled: NotSet,
        health_check_type: NotSet,
        health_check_command: Set(None),
        health_check_method: NotSet,
        health_check_scheme: NotSet,
        health_check_host: NotSet,
        health_check_port: Set(None),
        health_check_path: NotSet,
        health_check_return_code: NotSet,
        health_check_response_text: Set(None),
        health_check_interval: NotSet,
        health_check_timeout: NotSet,
        health_check_retries: NotSet,
        health_check_start_period: NotSet,
        limits_memory_swap: Set(None),
        limits_memory_swappiness: Set(None),
        limits_cpuset: Set(None),
        limits_cpu_shares: Set(None),
        custom_docker_run_options: Set(None),
        custom_labels: Set(None),
        custom_network_aliases: Set(None),
        gpu_enabled: NotSet,
        gpu_driver: Set(None),
        gpu_count: Set(None),
        gpu_device_ids: Set(None),
        gpu_options: Set(None),
        container_runtime: Set(None),
        is_consistent_container_name_enabled: NotSet,
        custom_container_name: Set(None),
        dockerfile_content: Set(None),
        install_command: Set(None),
        build_command: Set(None),
        start_command: Set(None),
        static_image: Set(None),
        custom_nginx_configuration: Set(None),
        include_source_commit_in_build: NotSet,
        inject_build_args_to_dockerfile: NotSet,
        is_debug_enabled: NotSet,
        // Git clone options (P05.S05): both booleans take the column's default.
        git_lfs_enabled: NotSet,
        git_shallow_clone_enabled: NotSet,
        git_commit_sha: Set(None),
        pre_deploy_command: Set(None),
        pre_deploy_container: Set(None),
        post_deploy_command: Set(None),
        post_deploy_container: Set(None),
        image_update_mode: Set("off".to_owned()),
        image_digest: Set(None),
        build_id: Set(None),
        // Routing options (P09.S03): the booleans and the redirect take the
        // column defaults, which route as before the option existed.
        force_https: NotSet,
        www_redirect: NotSet,
        gzip: NotSet,
        add_path_prefix: Set(None),
        manual_webhook_secret_github: NotSet,
        manual_webhook_secret_gitlab: NotSet,
        manual_webhook_secret_gitea: NotSet,
        manual_webhook_secret_bitbucket: NotSet,
        manual_webhook_secret_azure: NotSet,
        manual_webhook_secret_soft_serve: NotSet,
    };

    model.insert(db).await
}

/// Find an application by its primary key.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn find_application_by_id(
    db: &DatabaseConnection,
    application_id: &str,
) -> Result<Option<application::Model>, DbErr> {
    application::Entity::find_by_id(application_id.to_owned()).one(db).await
}

/// List all applications in an environment.
#[instrument(skip(db), fields(env_id = %env_id))]
pub async fn find_applications_by_environment(
    db: &DatabaseConnection,
    env_id: &str,
) -> Result<Vec<application::Model>, DbErr> {
    application::Entity::find().filter(application::Column::EnvironmentId.eq(env_id)).all(db).await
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
/// `updated_at` is always bumped here (J-55, run 6): every application row
/// mutation that flows through this service — the API PATCH, git-provider
/// saves, resource-limit saves — must advance the timestamp, which
/// previously stayed frozen at the creation value.
///
/// A caller that gives a transaction gets the update inside it.
#[instrument(skip(db, active))]
pub async fn update_application<C: ConnectionTrait>(
    db: &C,
    mut active: application::ActiveModel,
) -> Result<application::Model, DbErr> {
    active.updated_at = Set(now_rfc3339());
    active.update(db).await
}

/// Delete an application by primary key.
///
/// The rows of `application_server` go with it: their foreign key cascades.
/// So do its dependency edges, which name it and so have no key to cascade.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn delete_application(
    db: &DatabaseConnection,
    application_id: &str,
) -> Result<DeleteResult, DbErr> {
    delete_service_dependencies(db, "application", application_id).await?;
    application::Entity::delete_by_id(application_id.to_owned()).exec(db).await
}

// ===========================================================================
// Application servers (RUN-025)
// ===========================================================================

/// The servers an application deploys to besides the one its `serverId`
/// names, oldest first.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn find_application_servers(
    db: &DatabaseConnection,
    application_id: &str,
) -> Result<Vec<application_server::Model>, DbErr> {
    application_server::Entity::find()
        .filter(application_server::Column::ApplicationId.eq(application_id))
        .order_by_asc(application_server::Column::CreatedAt)
        .all(db)
        .await
}

/// The same for several applications at once, oldest first.
#[instrument(skip(db, application_ids))]
pub async fn find_application_servers_of(
    db: &DatabaseConnection,
    application_ids: &[String],
) -> Result<Vec<application_server::Model>, DbErr> {
    if application_ids.is_empty() {
        return Ok(Vec::new());
    }
    application_server::Entity::find()
        .filter(application_server::Column::ApplicationId.is_in(application_ids.iter().cloned()))
        .order_by_asc(application_server::Column::CreatedAt)
        .all(db)
        .await
}

/// Add a server an application deploys to.
#[instrument(skip(db), fields(application_id = %application_id, server_id = %server_id))]
pub async fn add_application_server<C: ConnectionTrait>(
    db: &C,
    application_id: &str,
    server_id: &str,
    network_id: Option<String>,
) -> Result<application_server::Model, DbErr> {
    application_server::ActiveModel {
        application_id: Set(application_id.to_owned()),
        server_id: Set(server_id.to_owned()),
        network_id: Set(network_id),
        created_at: Set(now_rfc3339()),
    }
    .insert(db)
    .await
}

/// Remove a server from the servers an application deploys to.
#[instrument(skip(db), fields(application_id = %application_id, server_id = %server_id))]
pub async fn remove_application_server(
    db: &DatabaseConnection,
    application_id: &str,
    server_id: &str,
) -> Result<DeleteResult, DbErr> {
    application_server::Entity::delete_by_id((application_id.to_owned(), server_id.to_owned()))
        .exec(db)
        .await
}

// ===========================================================================
// Compose
// ===========================================================================

/// Create a new compose service inside an environment.
///
/// The caller names the source type, which is stored as the row is made. A
/// compose that holds its file in Oxploy is `Raw`, and its deploy deploys the
/// stored file; every other source type deploys a file of the repository it
/// clones. Defaults to Docker Compose type. Most fields are set to sensible
/// empty/zero defaults.
#[instrument(skip(db), fields(compose_name = %name, app_name = %app_name, source_type = ?source_type))]
pub async fn create_compose(
    db: &DatabaseConnection,
    name: String,
    app_name: String,
    environment_id: String,
    compose_file: String,
    source_type: SourceTypeCompose,
) -> Result<compose::Model, DbErr> {
    let model = compose::ActiveModel {
        compose_id: Set(generate_id()),
        name: Set(name),
        app_name: Set(app_name),
        description: Set(None),
        env: Set(None),
        magic_values: Set(None),
        compose_file: Set(compose_file),
        refresh_token: Set(None),
        source_type: Set(source_type),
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
        azure_project: Set(None),
        azure_repository: Set(None),
        azure_branch: Set(None),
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
        updated_at: Set(now_rfc3339()),
        watch_paths: Set(None),
        github_id: Set(None),
        gitlab_id: Set(None),
        bitbucket_id: Set(None),
        azure_devops_id: Set(None),
        gitea_id: Set(None),
        server_id: Set(None),
        network_id: Set(None),
        service_networks: Set(None),
        icon: Set(None),
        create_env_file: Set(true),
        build_command: Set(String::new()),
        raw_mode: Set(false),
        compose_files: Set(None),
        only_if_changed: Set(false),
        service_hashes: Set(None),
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
pub async fn find_all_composes(db: &DatabaseConnection) -> Result<Vec<compose::Model>, DbErr> {
    compose::Entity::find().all(db).await
}

/// List compose services filtered by environment.
#[instrument(skip(db), fields(environment_id = %environment_id))]
pub async fn find_composes_by_environment(
    db: &DatabaseConnection,
    environment_id: &str,
) -> Result<Vec<compose::Model>, DbErr> {
    compose::Entity::find()
        .filter(compose::Column::EnvironmentId.eq(environment_id.to_owned()))
        .all(db)
        .await
}

/// Update a compose service by primary key.
///
/// A caller that gives a transaction gets the update inside it.
#[instrument(skip(db, active))]
pub async fn update_compose<C: ConnectionTrait>(
    db: &C,
    active: compose::ActiveModel,
) -> Result<compose::Model, DbErr> {
    active.update(db).await
}

/// Delete a compose service by primary key, the dependency edges that name
/// it, and the database services recorded for it. A backup that named one of
/// those stays, no longer linked to a database.
#[instrument(skip(db), fields(compose_id = %compose_id))]
pub async fn delete_compose(
    db: &DatabaseConnection,
    compose_id: &str,
) -> Result<DeleteResult, DbErr> {
    delete_service_dependencies(db, "compose", compose_id).await?;
    let recorded = compose_service_database::Entity::find()
        .filter(compose_service_database::Column::ComposeId.eq(compose_id))
        .all(db)
        .await?;
    if !recorded.is_empty() {
        backup::Entity::update_many()
            .col_expr(
                backup::Column::ServiceDatabaseId,
                sea_orm::sea_query::Expr::value(Option::<String>::None),
            )
            .filter(
                backup::Column::ServiceDatabaseId
                    .is_in(recorded.iter().map(|row| row.service_database_id.clone())),
            )
            .exec(db)
            .await?;
        compose_service_database::Entity::delete_many()
            .filter(compose_service_database::Column::ComposeId.eq(compose_id))
            .exec(db)
            .await?;
    }
    compose::Entity::delete_by_id(compose_id.to_owned()).exec(db).await
}

// ===========================================================================
// Database services a compose file declares (TPL-008)
// ===========================================================================

/// The database services recorded for a compose, by service name.
///
/// A caller that gives a transaction reads inside it.
#[instrument(skip(db), fields(compose_id = %compose_id))]
pub async fn find_service_databases_by_compose<C: ConnectionTrait>(
    db: &C,
    compose_id: &str,
) -> Result<Vec<compose_service_database::Model>, DbErr> {
    let mut rows = compose_service_database::Entity::find()
        .filter(compose_service_database::Column::ComposeId.eq(compose_id))
        .all(db)
        .await?;
    rows.sort_by(|left, right| left.service_name.cmp(&right.service_name));
    Ok(rows)
}

/// Find a database service recorded for a compose by its primary key
/// (`serviceDatabaseId`).
#[instrument(skip(db), fields(service_database_id = %service_database_id))]
pub async fn find_service_database_by_id(
    db: &DatabaseConnection,
    service_database_id: &str,
) -> Result<Option<compose_service_database::Model>, DbErr> {
    compose_service_database::Entity::find_by_id(service_database_id.to_owned()).one(db).await
}

/// Record a database service of a compose.
///
/// What `detected` says of the service is written, with `password` as it is
/// stored. The row the compose holds for that service is brought up to date,
/// or made when it holds none, so a scheduled backup that names the row keeps
/// naming it.
///
/// A caller that gives a transaction gets the write inside it.
#[instrument(skip_all, fields(compose_id = %compose_id, service = %detected.service))]
pub async fn upsert_service_database<C: ConnectionTrait>(
    db: &C,
    compose_id: &str,
    detected: &oxploy_domain::compose::service_database::ServiceDatabase,
    password: Option<String>,
) -> Result<compose_service_database::Model, DbErr> {
    let existing = compose_service_database::Entity::find()
        .filter(compose_service_database::Column::ComposeId.eq(compose_id))
        .filter(compose_service_database::Column::ServiceName.eq(detected.service.as_str()))
        .one(db)
        .await?;
    let updating = existing.is_some();
    let mut active: compose_service_database::ActiveModel = existing.map_or_else(
        || compose_service_database::ActiveModel {
            service_database_id: Set(generate_id()),
            compose_id: Set(compose_id.to_owned()),
            service_name: Set(detected.service.clone()),
            created_at: Set(chrono::Utc::now().into()),
            ..Default::default()
        },
        std::convert::Into::into,
    );
    active.engine = Set(detected.engine.slug().to_owned());
    active.image = Set(detected.image.clone());
    active.database_name = Set(detected.database.clone());
    active.database_user = Set(detected.user.clone());
    active.database_password = Set(password);
    if updating { active.update(db).await } else { active.insert(db).await }
}

// ===========================================================================
// Service dependencies (APP-022)
// ===========================================================================

/// The condition that matches the service `service_type`/`service_id`, as the
/// dependent or as the dependency.
fn names_service(service_type: &str, service_id: &str) -> sea_orm::Condition {
    sea_orm::Condition::any()
        .add(
            sea_orm::Condition::all()
                .add(service_dependency::Column::ServiceType.eq(service_type))
                .add(service_dependency::Column::ServiceId.eq(service_id)),
        )
        .add(
            sea_orm::Condition::all()
                .add(service_dependency::Column::DependsOnType.eq(service_type))
                .add(service_dependency::Column::DependsOnId.eq(service_id)),
        )
}

/// Every dependency edge of a project.
#[instrument(skip(db), fields(project_id = %project_id))]
pub async fn find_project_dependencies<C: ConnectionTrait>(
    db: &C,
    project_id: &str,
) -> Result<Vec<service_dependency::Model>, DbErr> {
    service_dependency::Entity::find()
        .filter(service_dependency::Column::ProjectId.eq(project_id))
        .order_by_asc(service_dependency::Column::ServiceType)
        .order_by_asc(service_dependency::Column::ServiceId)
        .all(db)
        .await
}

/// Every edge of the project `service` is in: the ones it is the dependent of
/// and the ones it is the dependency of, with every other edge of that
/// project.
#[instrument(skip(db), fields(service_type = %service_type, service_id = %service_id))]
pub async fn find_dependency_graph(
    db: &DatabaseConnection,
    service_type: &str,
    service_id: &str,
) -> Result<Vec<service_dependency::Model>, DbErr> {
    let touching: Vec<String> = service_dependency::Entity::find()
        .filter(names_service(service_type, service_id))
        .select_only()
        .column(service_dependency::Column::ProjectId)
        .distinct()
        .into_tuple()
        .all(db)
        .await?;
    if touching.is_empty() {
        return Ok(Vec::new());
    }
    service_dependency::Entity::find()
        .filter(service_dependency::Column::ProjectId.is_in(touching))
        .order_by_asc(service_dependency::Column::ServiceType)
        .order_by_asc(service_dependency::Column::ServiceId)
        .all(db)
        .await
}

/// A dependency edge by its primary key.
#[instrument(skip(db), fields(dependency_id = %dependency_id))]
pub async fn find_dependency_by_id(
    db: &DatabaseConnection,
    dependency_id: &str,
) -> Result<Option<service_dependency::Model>, DbErr> {
    service_dependency::Entity::find_by_id(dependency_id.to_owned()).one(db).await
}

/// A dependency edge by what it joins.
#[instrument(skip(db), fields(service_type = %service_type, service_id = %service_id))]
pub async fn find_dependency_edge<C: ConnectionTrait>(
    db: &C,
    service_type: &str,
    service_id: &str,
    depends_on_type: &str,
    depends_on_id: &str,
) -> Result<Option<service_dependency::Model>, DbErr> {
    service_dependency::Entity::find()
        .filter(
            sea_orm::Condition::all()
                .add(service_dependency::Column::ServiceType.eq(service_type))
                .add(service_dependency::Column::ServiceId.eq(service_id))
                .add(service_dependency::Column::DependsOnType.eq(depends_on_type))
                .add(service_dependency::Column::DependsOnId.eq(depends_on_id)),
        )
        .one(db)
        .await
}

/// Delete a dependency edge by its primary key.
#[instrument(skip(db), fields(dependency_id = %dependency_id))]
pub async fn delete_dependency(
    db: &DatabaseConnection,
    dependency_id: &str,
) -> Result<DeleteResult, DbErr> {
    service_dependency::Entity::delete_by_id(dependency_id.to_owned()).exec(db).await
}

/// Delete every dependency edge the service `service_type`/`service_id` is
/// an end of. Called with the delete of the service, in its transaction when
/// it has one.
#[instrument(skip(db), fields(service_type = %service_type, service_id = %service_id))]
pub async fn delete_service_dependencies<C: ConnectionTrait>(
    db: &C,
    service_type: &str,
    service_id: &str,
) -> Result<DeleteResult, DbErr> {
    service_dependency::Entity::delete_many()
        .filter(names_service(service_type, service_id))
        .exec(db)
        .await
}

/// The edge a row is, with its kinds read back into the enum.
impl TryFrom<&service_dependency::Model> for DependencyEdge {
    type Error = DomainError;

    fn try_from(row: &service_dependency::Model) -> Result<Self, DomainError> {
        Ok(Self {
            service: ServiceRef::new(
                ServiceKind::parse(&row.service_type)?,
                row.service_id.clone(),
            ),
            depends_on: ServiceRef::new(
                ServiceKind::parse(&row.depends_on_type)?,
                row.depends_on_id.clone(),
            ),
        })
    }
}

// ===========================================================================
// Deployment
// ===========================================================================

/// Create a new deployment record.
///
/// Status defaults to `Running`. All association IDs are left as `None` and can
/// be set later via `update_deployment_*` helpers.
///
/// A caller that gives a transaction gets the row inside it, so it can put the
/// row and the job that names it on record together or not at all.
#[instrument(skip(db), fields(deployment_title = %title))]
pub async fn create_deployment<C: ConnectionTrait>(
    db: &C,
    title: String,
    log_path: String,
    app_id: Option<String>,
    compose_id: Option<String>,
) -> Result<deployment::Model, DbErr> {
    new_deployment(title, log_path, app_id, compose_id).insert(db).await
}

/// Create the deployment of a run of a volume backup (P08.S02, BAK-009).
///
/// The row is like one of [`create_deployment`] and names the volume backup
/// it runs, so the runs of a volume backup are its deployments. It is written
/// in the caller's transaction with the job that writes its log.
#[instrument(skip(db), fields(deployment_title = %title, volume_backup_id))]
pub async fn create_volume_backup_deployment<C: ConnectionTrait>(
    db: &C,
    title: String,
    log_path: String,
    volume_backup_id: String,
) -> Result<deployment::Model, DbErr> {
    let mut model = new_deployment(title, log_path, None, None);
    model.volume_backup_id = Set(Some(volume_backup_id));
    model.insert(db).await
}

/// Create the deployment of a preview deploy (P05.S17, PRV-012).
///
/// The row is one of [`create_deployment`] for the application the preview
/// belongs to, and names the preview: `isPreviewDeployment` is set and
/// `previewDeploymentId` is its id, so the row is one of the preview's
/// deployments. It is written in the caller's transaction with the job that
/// runs it.
#[instrument(skip(db), fields(deployment_title = %title, preview_deployment_id = %preview_deployment_id))]
pub async fn create_deployment_of_preview<C: ConnectionTrait>(
    db: &C,
    title: String,
    log_path: String,
    application_id: String,
    preview_deployment_id: String,
) -> Result<deployment::Model, DbErr> {
    let mut model = new_deployment(title, log_path, Some(application_id), None);
    model.is_preview_deployment = Set(Some(true));
    model.preview_deployment_id = Set(Some(preview_deployment_id));
    model.insert(db).await
}

/// The row of a new deployment, not saved yet.
fn new_deployment(
    title: String,
    log_path: String,
    app_id: Option<String>,
    compose_id: Option<String>,
) -> deployment::ActiveModel {
    deployment::ActiveModel {
        deployment_id: Set(generate_id()),
        title: Set(title),
        description: Set(None),
        status: Set(Some(DeploymentStatus::Running)),
        log_path: Set(log_path),
        pid: Set(None),
        application_id: Set(app_id),
        compose_id: Set(compose_id),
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
        parent_deployment_id: Set(None),
    }
}

/// Create one server's part of a deployment to several servers (RUN-025).
///
/// The part has the deployment `parent_id` as its parent, names no
/// application and no compose of its own, and is reached through its parent.
/// It is what one job writes its status and its failure reason to, so that a
/// server that fails says so without speaking for the others. Its id is
/// `deployment_id`, which the caller makes so that it can name the part's log
/// file after it.
#[instrument(skip(db), fields(parent_id = %parent_id, deployment_id = %deployment_id, server_id = ?server_id))]
pub async fn create_deployment_part<C: ConnectionTrait>(
    db: &C,
    deployment_id: &str,
    parent_id: &str,
    title: String,
    log_path: String,
    server_id: Option<String>,
) -> Result<deployment::Model, DbErr> {
    let mut model = new_deployment(title, log_path, None, None);
    model.deployment_id = Set(deployment_id.to_owned());
    model.parent_deployment_id = Set(Some(parent_id.to_owned()));
    model.server_id = Set(server_id);
    model.insert(db).await
}

/// The deployments that are the parts, one per server, of the deployment
/// `parent_id` (RUN-025), in the order they were made.
#[instrument(skip(db), fields(parent_id = %parent_id))]
pub async fn find_deployment_parts<C: ConnectionTrait>(
    db: &C,
    parent_id: &str,
) -> Result<Vec<deployment::Model>, DbErr> {
    deployment::Entity::find()
        .filter(deployment::Column::ParentDeploymentId.eq(parent_id))
        .order_by_asc(deployment::Column::CreatedAt)
        .order_by_asc(deployment::Column::DeploymentId)
        .all(db)
        .await
}

/// One server's part of a deployment to several servers, as its parent's
/// status is read from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeploymentPart<'a> {
    /// The status of the part's row, or `None` while it has none.
    pub status: Option<DeploymentStatus>,
    /// How the server is named in the parent's failure reason.
    pub label: &'a str,
    /// Why the part failed, when it did.
    pub error_message: Option<&'a str>,
}

/// What became of a deployment to several servers, read from its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentOutcome {
    /// `running` while any part runs; otherwise `error` if any part failed,
    /// else `cancelled` if any was cancelled, else `done`.
    pub status: DeploymentStatus,
    /// Whether every part has ended.
    pub finished: bool,
    /// The reason the deployment did not simply succeed, naming each server.
    pub error_message: Option<String>,
}

/// Read the outcome of a deployment to several servers from its parts
/// (RUN-025). Pure.
///
/// A server that fails does not hide the others: the status says `error`, and
/// the reason names each server that failed with why, and then each server
/// the application was deployed to and each one where it was cancelled.
#[must_use]
pub fn summarize_deployment_parts(parts: &[DeploymentPart<'_>]) -> Option<DeploymentOutcome> {
    let in_progress = parts.iter().filter(|part| !part_has_ended(part.status)).count();
    if in_progress > 0 {
        return Some(DeploymentOutcome {
            status: DeploymentStatus::Running,
            finished: false,
            error_message: None,
        });
    }

    let names = |wanted: DeploymentStatus| {
        parts
            .iter()
            .filter(|part| part.status == Some(wanted))
            .map(|part| part.label)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let failed = names(DeploymentStatus::Error);
    let cancelled = names(DeploymentStatus::Cancelled);
    let done = names(DeploymentStatus::Done);

    let status = if !failed.is_empty() {
        DeploymentStatus::Error
    } else if !cancelled.is_empty() {
        DeploymentStatus::Cancelled
    } else {
        DeploymentStatus::Done
    };

    let mut said: Vec<String> = Vec::new();
    if !failed.is_empty() {
        let reasons = parts
            .iter()
            .filter(|part| part.status == Some(DeploymentStatus::Error))
            .map(|part| match part.error_message {
                Some(reason) if !reason.trim().is_empty() => {
                    format!("{}: {}", part.label, reason.trim())
                }
                _ => part.label.to_owned(),
            })
            .collect::<Vec<_>>()
            .join("; ");
        let count =
            parts.iter().filter(|part| part.status == Some(DeploymentStatus::Error)).count();
        said.push(format!("{count} of {} servers failed: {reasons}", parts.len()));
    }
    if !cancelled.is_empty() {
        said.push(format!("cancelled on {cancelled}"));
    }
    if !done.is_empty() {
        said.push(format!("deployed to {done}"));
    }

    Some(DeploymentOutcome {
        status,
        finished: true,
        // The reason is carried on every finished outcome, most of all on
        // error: a parent that only says `error` hides which server failed
        // and which one succeeded (RUN-025, P04.S07).
        error_message: (!said.is_empty()).then(|| said.join("; ")),
    })
}

/// Whether a part's status is one it cannot leave.
fn part_has_ended(status: Option<DeploymentStatus>) -> bool {
    matches!(
        status,
        Some(DeploymentStatus::Done | DeploymentStatus::Error | DeploymentStatus::Cancelled)
    )
}

/// Bring the row of a deployment to several servers (RUN-025) up to date with
/// its parts, once the part `part_id` changed.
///
/// Does nothing for a deployment that is nobody's part. The parent row is
/// locked before its parts are read, so two parts that end at the same moment
/// each read the other's final status, and the parent ends with the outcome
/// of both and not of the one that wrote last.
#[instrument(skip(db), fields(part_id = %part_id))]
pub async fn refresh_group_deployment<C: ConnectionTrait>(
    db: &C,
    part_id: &str,
) -> Result<(), DbErr> {
    let Some(part) = deployment::Entity::find_by_id(part_id.to_owned()).one(db).await? else {
        return Ok(());
    };
    let Some(parent_id) = part.parent_deployment_id else {
        return Ok(());
    };
    let Some(parent) = deployment::Entity::find_by_id(parent_id.clone())
        .lock(sea_orm::sea_query::LockType::Update)
        .one(db)
        .await?
    else {
        return Ok(());
    };
    let parts = find_deployment_parts(db, &parent_id).await?;

    let server_ids: Vec<String> = parts
        .iter()
        .filter_map(|part| part.server_id.clone())
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    let names: std::collections::HashMap<String, String> = if server_ids.is_empty() {
        std::collections::HashMap::new()
    } else {
        server::Entity::find()
            .filter(server::Column::ServerId.is_in(server_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|row| (row.server_id, row.name))
            .collect()
    };
    let label_of = |id: &Option<String>| {
        id.as_ref().map_or_else(
            || "the local server".to_owned(),
            |id| names.get(id).cloned().unwrap_or_else(|| id.clone()),
        )
    };
    let labels: Vec<String> = parts.iter().map(|part| label_of(&part.server_id)).collect();

    let read: Vec<DeploymentPart<'_>> = parts
        .iter()
        .zip(labels.iter())
        .map(|(part, label)| DeploymentPart {
            status: part.status,
            label: label.as_str(),
            error_message: part.error_message.as_deref(),
        })
        .collect();
    let Some(outcome) = summarize_deployment_parts(&read) else {
        return Ok(());
    };

    let mut active: deployment::ActiveModel = parent.into();
    active.status = Set(Some(outcome.status));
    active.error_message = Set(outcome.error_message);
    if let Some(first) = parts.iter().filter_map(|part| part.started_at.as_deref()).min() {
        active.started_at = Set(Some(first.to_owned()));
    }
    if outcome.finished {
        let last = parts
            .iter()
            .filter_map(|part| part.finished_at.as_deref())
            .max()
            .map_or_else(now_rfc3339, str::to_owned);
        active.finished_at = Set(Some(last));
    }
    active.update(db).await?;
    Ok(())
}

/// Update the status of an existing deployment.
#[instrument(skip(db), fields(deployment_id = %deployment_id))]
pub async fn update_deployment_status(
    db: &DatabaseConnection,
    deployment_id: &str,
    status: DeploymentStatus,
) -> Result<deployment::Model, DbErr> {
    update_deployment_status_with_error(db, deployment_id, status, None).await
}

/// Update the status of an existing deployment.
///
/// Optionally persists a failure reason (J-34, run 6): failed
/// backups/deployments used to keep
/// `error_message = NULL`, so the deployments UI could not show why a job
/// failed (the reason existed only in the server log). `Some(reason)` is
/// persisted into `deployment.error_message`.
#[instrument(skip(db, error_message), fields(deployment_id = %deployment_id))]
pub async fn update_deployment_status_with_error(
    db: &DatabaseConnection,
    deployment_id: &str,
    status: DeploymentStatus,
    error_message: Option<String>,
) -> Result<deployment::Model, DbErr> {
    let existing = deployment::Entity::find_by_id(deployment_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("deployment {deployment_id} not found")))?;

    let started_at_unset = existing.started_at.is_none();
    let mut active: deployment::ActiveModel = existing.into();
    active.status = Set(Some(status));
    if let Some(message) = error_message {
        active.error_message = Set(Some(message));
    }

    // Auto-set finished_at when the deployment reaches a terminal state.
    if matches!(
        status,
        DeploymentStatus::Done | DeploymentStatus::Error | DeploymentStatus::Cancelled
    ) {
        active.finished_at = Set(Some(now_rfc3339()));
    }

    // Stamp started_at on the first Running transition (defer R-n5): the
    // column existed but was never written, so duration was unmeasurable.
    if status == DeploymentStatus::Running && started_at_unset {
        active.started_at = Set(Some(now_rfc3339()));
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

/// List all deployments (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_deployments(
    db: &DatabaseConnection,
) -> Result<Vec<deployment::Model>, DbErr> {
    deployment::Entity::find().all(db).await
}

/// Find deployments for a specific application.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn find_deployments_by_application(
    db: &DatabaseConnection,
    application_id: &str,
) -> Result<Vec<deployment::Model>, DbErr> {
    deployment::Entity::find()
        .filter(deployment::Column::ApplicationId.eq(application_id.to_owned()))
        .order_by_desc(deployment::Column::CreatedAt)
        .all(db)
        .await
}

/// Update application status by ID.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn update_application_status(
    db: &DatabaseConnection,
    application_id: &str,
    status: ApplicationStatus,
) -> Result<application::Model, DbErr> {
    let existing = application::Entity::find_by_id(application_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("application {application_id} not found")))?;

    let mut active: application::ActiveModel = existing.into();
    active.application_status = Set(status);
    active.update(db).await
}

/// Search applications by query string across name, app_name, description, repository, owner, docker_image.
/// Returns filtered results and total count.
#[instrument(skip_all, fields(query = ?query))]
pub async fn search_applications(
    db: &DatabaseConnection,
    query: &str,
    project_id: Option<&str>,
    environment_id: Option<&str>,
    page: u64,
    per_page: u64,
) -> Result<(Vec<application::Model>, u64), DbErr> {
    use application::Column;
    let pattern = format!("%{query}%");

    let mut condition = Condition::all();
    condition = condition.add(
        Condition::any()
            .add(Column::Name.like(&pattern))
            .add(Column::AppName.like(&pattern))
            .add(Column::Description.like(&pattern))
            .add(Column::Repository.like(&pattern))
            .add(Column::Owner.like(&pattern))
            .add(Column::DockerImage.like(&pattern)),
    );

    if let Some(pid) = project_id {
        // Find environments for this project first
        let envs = environment::Entity::find()
            .filter(environment::Column::ProjectId.eq(pid.to_owned()))
            .all(db)
            .await?;
        let env_ids: Vec<String> = envs.iter().map(|e| e.environment_id.clone()).collect();
        condition = condition.add(Column::EnvironmentId.is_in(env_ids));
    }
    if let Some(eid) = environment_id {
        condition = condition.add(Column::EnvironmentId.eq(eid.to_owned()));
    }

    let total = application::Entity::find().filter(condition.clone()).count(db).await?;

    let items = application::Entity::find()
        .filter(condition)
        .order_by_desc(Column::CreatedAt)
        .offset(page.saturating_mul(per_page).min(i64::MAX.unsigned_abs()))
        .limit(per_page)
        .all(db)
        .await?;

    Ok((items, total))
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
        updated_at: Set(now_rfc3339()),
        organization_id: Set(organization_id),
        server_status: Set(ServerStatus::Active),
        server_type: Set(ServerTypeEnum::Deploy),
        command: Set(String::new()),
        ssh_key_id: Set(None),
        metrics_config: Set(serde_json::json!({})),
        builds_concurrency: Set(1),
        deployment_queue_limit: Set(25),
        jump_server_id: Set(None),
        runtime_target: Set(oxploy_domain::RuntimeTarget::Swarm.as_str().to_owned()),
        sysbox_installed: Set(false),
        proxy_type: Set(oxploy_domain::constants::DEFAULT_PROXY_TYPE.to_owned()),
        wildcard_domain: Set(None),
        cloudflare_tunnel_token: Set(None),
        cloudflare_tunnel_ssh_hostname: Set(None),
        cloudflare_tunnel_id: Set(None),
        cloudflare_tunnel_account_id: Set(None),
        cloudflare_tunnel_dns_provider_id: Set(None),
        patch_check_result: Set(None),
        patch_check_error: Set(None),
        patch_checked_at: Set(None),
        terminal_enabled: Set(true),
        terminal_allowed_ips: Set(None),
        cloud_provider: Set(None),
        cloud_provider_token_id: Set(None),
        cloud_provider_server_id: Set(None),
        cloud_region: Set(None),
        cloud_size: Set(None),
        cloud_image: Set(None),
        cloud_init_script_id: Set(None),
        cloud_provision_status: Set(None),
        cloud_provision_error: Set(None),
        cloud_status: Set(None),
        cloud_status_checked_at: Set(None),
        agent_token_hash: Set(None),
        agent_token_issued_at: Set(None),
        agent_panel_url: Set(None),
        agent_interval_secs: Set(
            i32::try_from(oxploy_domain::agent::DEFAULT_INTERVAL_SECS).unwrap_or(10)
        ),
        agent_last_push_at: Set(None),
        agent_version: Set(None),
        log_drain: Set(None),
        telemetry_provider_ids: Set(None),
        transport: Set(oxploy_domain::mesh::TransportKind::Ssh.as_str().to_owned()),
        transport_connected_at: Set(None),
        mesh_ip: Set(None),
        mesh_public_key: Set(None),
        mesh_enabled: Set(false),
        is_worker: Set(false),
        worker_enrolled_at: Set(None),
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
    server::Entity::find().filter(server::Column::OrganizationId.eq(org_id)).all(db).await
}

/// List all servers (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_servers(db: &DatabaseConnection) -> Result<Vec<server::Model>, DbErr> {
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
    server::Entity::delete_by_id(server_id.to_owned()).exec(db).await
}

// ===========================================================================
// Schedule
// ===========================================================================

/// Map a schedule's target id to the correct column based on its schedule type.
///
/// An empty id targets nothing (all columns `None`); a non-empty id is routed
/// to the column matching the discriminant (application/compose/server).
fn schedule_target_columns(
    schedule_type: ScheduleType,
    service_id: String,
) -> (Option<String>, Option<String>, Option<String>) {
    if service_id.is_empty() {
        return (None, None, None);
    }
    match schedule_type {
        ScheduleType::Application => (Some(service_id), None, None),
        ScheduleType::Compose => (None, Some(service_id), None),
        ScheduleType::Server | ScheduleType::LocalServer => (None, None, Some(service_id)),
    }
}

/// Create a new schedule.
#[instrument(skip_all, fields(schedule_name = %name))]
pub async fn create_schedule(
    db: &DatabaseConnection,
    name: String,
    cron_expression: String,
    command: String,
    shell_type: ShellType,
    schedule_type: ScheduleType,
    service_id: String,
) -> Result<schedule::Model, DbErr> {
    let (application_id, compose_id, server_id) =
        schedule_target_columns(schedule_type, service_id);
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
        application_id: Set(application_id),
        compose_id: Set(compose_id),
        server_id: Set(server_id),
        organization_id: Set(None),
        enabled: Set(true),
        timezone: Set(None),
        created_at: Set(now_rfc3339()),
        updated_at: Set(now_rfc3339()),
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
pub async fn find_all_schedules(db: &DatabaseConnection) -> Result<Vec<schedule::Model>, DbErr> {
    schedule::Entity::find().all(db).await
}

/// Find all enabled schedules.
#[instrument(skip(db))]
pub async fn find_enabled_schedules(
    db: &DatabaseConnection,
) -> Result<Vec<schedule::Model>, DbErr> {
    use schedule::Column;
    schedule::Entity::find().filter(Column::Enabled.eq(true)).all(db).await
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
    schedule::Entity::delete_by_id(schedule_id.to_owned()).exec(db).await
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
#[instrument(skip_all)]
pub async fn update_web_server_settings(
    db: &DatabaseConnection,
    active: web_server_settings::ActiveModel,
) -> Result<web_server_settings::Model, DbErr> {
    active.update(db).await
}

/// Load the configured API IP allow-list from `web_server_settings` (`"default"`).
///
/// Returns an empty `Vec` when no allow-list is configured. Returns an error
/// if a stored value cannot be parsed as a JSON array of strings so callers
/// fail closed instead of silently bypassing the allow-list (IAM-029).
///
/// # Errors
///
/// Returns [`DbErr`] on database failure or malformed stored JSON.
#[instrument(skip(db))]
pub async fn load_api_allowed_ips(db: &DatabaseConnection) -> Result<Vec<String>, DbErr> {
    let Some(settings) = find_web_server_settings(db, "default").await? else {
        return Ok(Vec::new());
    };
    let Some(saved) = settings.api_allowed_ips else {
        return Ok(Vec::new());
    };
    serde_json::from_value::<Vec<String>>(saved)
        .map_err(|e| DbErr::Custom(format!("malformed api_allowed_ips setting: {e}")))
}

/// Clear the API IP allow-list on `web_server_settings` (`"default"`).
///
/// Recovery path used by the CLI (`oxploy clear-api-ip-allowlist`) when a
/// misconfigured allow-list locks out API token clients (IAM-029, P14.S04).
/// Returns the number of entries that were cleared (0 when already empty).
///
/// # Errors
///
/// Returns [`DbErr`] if the database query or update fails.
#[instrument(skip(db))]
pub async fn clear_api_ip_allowlist(db: &DatabaseConnection) -> Result<usize, DbErr> {
    let Some(settings) = find_web_server_settings(db, "default").await? else {
        return Ok(0);
    };
    if settings.api_allowed_ips.is_none() {
        return Ok(0);
    }
    let cleared = settings.api_allowed_ips.as_ref().and_then(|v| v.as_array()).map_or(1, Vec::len);
    let mut active: web_server_settings::ActiveModel = settings.into();
    active.api_allowed_ips = Set(None);
    active.updated_at = Set(chrono::Utc::now().naive_utc());
    active.update(db).await?;
    Ok(cleared)
}

// ---------------------------------------------------------------------------
// ===========================================================================
// Custom Role
// ===========================================================================

/// Create a new custom role for an organization.
#[instrument(skip_all, fields(role_name = %name, org_id = %organization_id))]
pub async fn create_custom_role(
    db: &DatabaseConnection,
    name: String,
    description: Option<String>,
    permissions: Vec<String>,
    organization_id: String,
) -> Result<crate::db::entities::custom_role::Model, DbErr> {
    let permissions_json = serde_json::json!(permissions);
    let model = crate::db::entities::custom_role::ActiveModel {
        id: Set(generate_id()),
        organization_id: Set(organization_id),
        name: Set(name),
        description: Set(description),
        permissions: Set(permissions_json),
        created_at: Set(chrono::Utc::now().naive_utc()),
        updated_at: Set(None),
    };
    model.insert(db).await
}

/// Find a custom role by its primary key.
#[instrument(skip(db), fields(role_id = %id))]
pub async fn find_custom_role_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<crate::db::entities::custom_role::Model>, DbErr> {
    crate::db::entities::custom_role::Entity::find_by_id(id.to_owned()).one(db).await
}

/// List all custom roles for an organization.
#[instrument(skip(db), fields(org_id = %organization_id))]
pub async fn find_custom_roles_by_organization(
    db: &DatabaseConnection,
    organization_id: &str,
) -> Result<Vec<crate::db::entities::custom_role::Model>, DbErr> {
    use crate::db::entities::custom_role::Column;
    crate::db::entities::custom_role::Entity::find()
        .filter(Column::OrganizationId.eq(organization_id.to_owned()))
        .all(db)
        .await
}

/// List all custom roles (unfiltered).
#[instrument(skip(db))]
pub async fn find_all_custom_roles(
    db: &DatabaseConnection,
) -> Result<Vec<crate::db::entities::custom_role::Model>, DbErr> {
    crate::db::entities::custom_role::Entity::find().all(db).await
}

/// Update an existing custom role's name, description, and/or permissions.
#[instrument(skip_all, fields(role_id = %id))]
pub async fn update_custom_role(
    db: &DatabaseConnection,
    id: &str,
    name: Option<String>,
    description: Option<String>,
    permissions: Option<Vec<String>>,
) -> Result<crate::db::entities::custom_role::Model, DbErr> {
    let existing = find_custom_role_by_id(db, id)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound(format!("custom role {id} not found")))?;

    let mut active: crate::db::entities::custom_role::ActiveModel = existing.into();

    if let Some(val) = name {
        active.name = Set(val);
    }
    if let Some(val) = description {
        active.description = Set(Some(val));
    }
    if let Some(perms) = permissions {
        active.permissions = Set(serde_json::json!(perms));
    }
    active.updated_at = Set(Some(chrono::Utc::now().naive_utc()));

    active.update(db).await
}

/// Delete a custom role by its primary key.
#[instrument(skip(db), fields(role_id = %id))]
pub async fn delete_custom_role(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    crate::db::entities::custom_role::Entity::delete_by_id(id.to_owned()).exec(db).await
}

/// Count the number of members assigned a specific custom role.
///
/// Members are identified by their `role` field matching the role ID.
#[instrument(skip(db), fields(role_id = %role_id))]
pub async fn count_members_by_role(db: &DatabaseConnection, role_id: &str) -> Result<u64, DbErr> {
    use member::Column;
    member::Entity::find().filter(Column::Role.eq(role_id.to_owned())).count(db).await
}

/// Find members assigned a specific custom role.
#[instrument(skip(db), fields(role_id = %role_id))]
pub async fn find_members_by_role(
    db: &DatabaseConnection,
    role_id: &str,
) -> Result<Vec<member::Model>, DbErr> {
    use member::Column;
    member::Entity::find().filter(Column::Role.eq(role_id.to_owned())).all(db).await
}

// ---------------------------------------------------------------------------
// Tests via oxploy-test-support (shared fixtures)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod test_support {
    use super::*;
    use crate::db::services::auth::create_user;
    use oxploy_test_support::db::create_test_db_core;
    use oxploy_test_support::skip_without_database;

    /// Helper: create a user + organization pair for tests that need FK chains.
    async fn setup(db: &DatabaseConnection) -> (String, organization::Model) {
        let user = create_user(db, "test-owner@example.com".into(), true)
            .await
            .expect("failed to create test user");
        let org = create_organization(db, "Test Org".into(), user.id.clone())
            .await
            .expect("failed to create test org");
        (user.id, org)
    }

    /// Helper: create a user + organization + project triple.
    async fn setup_with_project(
        db: &DatabaseConnection,
    ) -> (String, organization::Model, project::Model) {
        let (user_id, org) = setup(db).await;
        let project = create_project(db, "Test Project".into(), org.id.clone())
            .await
            .expect("failed to create test project");
        (user_id, org, project)
    }

    // ── organization tests ────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_and_find_organization() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (user_id, org) = setup(&db).await;

        assert!(!org.id.is_empty(), "org ID should be auto-generated");
        assert_eq!(org.name, "Test Org");
        assert_eq!(org.owner_id, user_id);

        let found = find_organization_by_id(&db, &org.id)
            .await
            .expect("failed to query org")
            .expect("org should exist");
        assert_eq!(found.id, org.id);
        assert_eq!(found.name, "Test Org");
    }

    #[tokio::test]
    async fn test_find_organization_by_id_returns_none_for_nonexistent() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;

        let found =
            find_organization_by_id(&db, "nonexistent-org-id").await.expect("failed to query");
        assert!(found.is_none());
    }

    #[tokio::test]
    async fn test_find_organizations_by_owner_filters_correctly() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (user_id, _) = setup(&db).await;

        // Create a second user + org to verify owner filtering
        let other_user = create_user(&db, "other-owner@example.com".into(), true)
            .await
            .expect("failed to create second user");
        create_organization(&db, "Other Org".into(), other_user.id)
            .await
            .expect("failed to create other org");

        let orgs =
            find_organizations_by_owner(&db, &user_id).await.expect("failed to find orgs by owner");
        assert_eq!(orgs.len(), 1, "should only return orgs for the given owner");
        assert_eq!(orgs[0].name, "Test Org");
    }

    #[tokio::test]
    async fn test_update_organization_name_and_slug() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, org) = setup(&db).await;

        let updated = update_organization(
            &db,
            &org.id,
            Some("Renamed Org".into()),
            Some("renamed-slug".into()),
        )
        .await
        .expect("failed to update org");

        assert_eq!(updated.name, "Renamed Org");
        assert_eq!(updated.slug.as_deref(), Some("renamed-slug"));
    }

    #[tokio::test]
    async fn test_update_organization_partial_update_name_only() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, org) = setup(&db).await;

        let updated = update_organization(&db, &org.id, Some("Only Name".into()), None)
            .await
            .expect("failed to update org");

        assert_eq!(updated.name, "Only Name");
        // Slug should remain None since we did not set it
        assert!(updated.slug.is_none());
    }

    // ── project tests ─────────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_and_find_project() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, org, project) = setup_with_project(&db).await;

        assert!(!project.project_id.is_empty(), "project ID should be auto-generated");
        assert_eq!(project.name, "Test Project");
        assert_eq!(project.organization_id, org.id);

        let found = find_project_by_id(&db, &project.project_id)
            .await
            .expect("failed to query project")
            .expect("project should exist");
        assert_eq!(found.project_id, project.project_id);
        assert_eq!(found.name, "Test Project");
    }

    #[tokio::test]
    async fn test_find_project_by_id_returns_none_for_nonexistent() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;

        let found =
            find_project_by_id(&db, "nonexistent-project-id").await.expect("failed to query");
        assert!(found.is_none());
    }

    #[tokio::test]
    async fn test_find_all_projects_returns_empty_when_none_exist() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;

        let all = find_all_projects(&db).await.expect("failed to list projects");
        assert_eq!(all, [] as [crate::db::entities::project::Model; 0]);
    }

    #[tokio::test]
    async fn test_find_all_projects_lists_all() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, org) = setup(&db).await;

        create_project(&db, "P1".into(), org.id.clone()).await.expect("failed to create P1");
        create_project(&db, "P2".into(), org.id.clone()).await.expect("failed to create P2");

        let all = find_all_projects(&db).await.expect("failed to list projects");
        assert_eq!(all.len(), 2);
    }

    #[tokio::test]
    async fn test_find_projects_by_organization() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, org) = setup(&db).await;

        create_project(&db, "Org-Proj-1".into(), org.id.clone())
            .await
            .expect("failed to create project 1");
        create_project(&db, "Org-Proj-2".into(), org.id.clone())
            .await
            .expect("failed to create project 2");

        let projects = find_projects_by_organization(&db, &org.id)
            .await
            .expect("failed to find projects by org");
        assert_eq!(projects.len(), 2);
    }

    #[tokio::test]
    async fn test_update_project() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, _, project) = setup_with_project(&db).await;

        let updated = update_project(
            &db,
            &project.project_id,
            Some("Updated Project".into()),
            Some("A meaningful description".into()),
        )
        .await
        .expect("failed to update project");

        assert_eq!(updated.name, "Updated Project");
        assert_eq!(updated.description.as_deref(), Some("A meaningful description"));
    }

    #[tokio::test]
    async fn test_delete_project() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, _, project) = setup_with_project(&db).await;

        let result =
            delete_project(&db, &project.project_id).await.expect("failed to delete project");
        assert_eq!(result.rows_affected, 1);

        let found = find_project_by_id(&db, &project.project_id)
            .await
            .expect("failed to query after delete");
        assert!(found.is_none(), "deleted project should not be found");
    }

    // ── environment tests ─────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_environment() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, _, project) = setup_with_project(&db).await;

        let env = create_environment(&db, "production".into(), project.project_id.clone())
            .await
            .expect("failed to create environment");

        assert!(!env.environment_id.is_empty(), "env ID should be auto-generated");
        assert_eq!(env.name, "production");
        assert_eq!(env.project_id, project.project_id);
        assert!(!env.is_default, "default envs should be false by default");
    }

    #[tokio::test]
    async fn test_create_environment_default_is_false() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, _, project) = setup_with_project(&db).await;

        let env = create_environment(&db, "staging".into(), project.project_id)
            .await
            .expect("failed to create environment");

        assert!(!env.is_default);
    }

    #[tokio::test]
    async fn test_find_environments_by_project_returns_only_for_that_project() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, org, project1) = setup_with_project(&db).await;

        // Create a second project in the same org
        let project2 = create_project(&db, "Project Two".into(), org.id)
            .await
            .expect("failed to create second project");

        // Add environments to each project
        create_environment(&db, "prod".into(), project1.project_id.clone())
            .await
            .expect("failed to create env for project 1");
        create_environment(&db, "staging".into(), project2.project_id.clone())
            .await
            .expect("failed to create env for project 2");

        let envs1 = find_environments_by_project(&db, &project1.project_id)
            .await
            .expect("failed to find envs for project 1");
        // auto-created "production" + explicitly created "prod" = 2
        assert_eq!(envs1.len(), 2);
        assert!(envs1.iter().any(|e| e.name == "prod"));

        let envs2 = find_environments_by_project(&db, &project2.project_id)
            .await
            .expect("failed to find envs for project 2");
        // auto-created "production" + explicitly created "staging" = 2
        assert_eq!(envs2.len(), 2);
        assert!(envs2.iter().any(|e| e.name == "staging"));
    }

    #[tokio::test]
    async fn test_find_environments_by_project_empty_when_none() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, _, project) = setup_with_project(&db).await;

        let envs = find_environments_by_project(&db, &project.project_id)
            .await
            .expect("failed to query environments");
        // create_project auto-creates a "production" environment
        assert_eq!(envs.len(), 1);
        assert_eq!(envs[0].name, "production");
    }

    #[tokio::test]
    async fn test_create_multiple_environments_for_same_project() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, _, project) = setup_with_project(&db).await;

        create_environment(&db, "production".into(), project.project_id.clone())
            .await
            .expect("failed to create prod env");
        create_environment(&db, "staging".into(), project.project_id.clone())
            .await
            .expect("failed to create staging env");
        create_environment(&db, "development".into(), project.project_id.clone())
            .await
            .expect("failed to create dev env");

        let envs = find_environments_by_project(&db, &project.project_id)
            .await
            .expect("failed to list environments");
        // auto-created "production" + 3 explicitly created = 4
        assert_eq!(envs.len(), 4);
    }

    // ── full chain test ───────────────────────────────────────────────

    #[tokio::test]
    async fn test_full_org_project_environment_chain() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;

        // 1. Create user
        let user = create_user(&db, "chain-test@example.com".into(), true)
            .await
            .expect("failed to create user");
        let user_id = user.id.clone();

        // 2. Create org under user
        let org = create_organization(&db, "Chain Org".into(), user_id.clone())
            .await
            .expect("failed to create org");
        let org_id = org.id.clone();

        // 3. Create project under org
        let project = create_project(&db, "Chain Project".into(), org_id.clone())
            .await
            .expect("failed to create project");
        let project_id = project.project_id.clone();

        // 4. Create environments under project
        let prod = create_environment(&db, "production".into(), project_id.clone())
            .await
            .expect("failed to create prod env");
        let staging = create_environment(&db, "staging".into(), project_id.clone())
            .await
            .expect("failed to create staging env");

        // Verify the full chain
        let found_org = find_organization_by_id(&db, &org_id)
            .await
            .expect("failed to find org")
            .expect("org not found");
        assert_eq!(found_org.owner_id, user_id);

        let found_project = find_project_by_id(&db, &project_id)
            .await
            .expect("failed to find project")
            .expect("project not found");
        assert_eq!(found_project.organization_id, org_id);

        let envs =
            find_environments_by_project(&db, &project_id).await.expect("failed to list envs");
        // auto-created "production" + 2 explicitly created = 3
        assert_eq!(envs.len(), 3);
        assert!(envs.iter().any(|e| e.environment_id == prod.environment_id));
        assert!(envs.iter().any(|e| e.environment_id == staging.environment_id));
    }

    // ── server tests ──────────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_and_find_server() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, org) = setup(&db).await;

        let server = create_server(
            &db,
            "prod-server".into(),
            "10.0.0.1".into(),
            22,
            "root".into(),
            "prod".into(),
            org.id.clone(),
        )
        .await
        .expect("failed to create server");

        assert_ne!(server.server_id, "");
        assert_eq!(server.name, "prod-server");
        assert_eq!(server.ip_address, "10.0.0.1");

        let found = find_server_by_id(&db, &server.server_id)
            .await
            .expect("failed to find server")
            .expect("server not found");

        assert_eq!(found.server_id, server.server_id);
    }

    #[tokio::test]
    async fn test_find_servers_by_organization() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, org) = setup(&db).await;

        create_server(
            &db,
            "s1".into(),
            "1.2.3.4".into(),
            22,
            "root".into(),
            "s1".into(),
            org.id.clone(),
        )
        .await
        .expect("failed to create server 1");
        create_server(
            &db,
            "s2".into(),
            "5.6.7.8".into(),
            22,
            "root".into(),
            "s2".into(),
            org.id.clone(),
        )
        .await
        .expect("failed to create server 2");

        let servers =
            find_servers_by_organization(&db, &org.id).await.expect("failed to find servers");
        assert_eq!(servers.len(), 2);
    }

    // ── application tests ─────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_and_find_application() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, _, project) = setup_with_project(&db).await;
        let environment = create_environment(&db, "production".into(), project.project_id)
            .await
            .expect("failed to create environment");

        let app = create_application(
            &db,
            "My App".into(),
            "my-app".into(),
            environment.environment_id.clone(),
        )
        .await
        .expect("failed to create application");

        assert_ne!(app.application_id, "");
        assert_eq!(app.name, "My App");
        assert_eq!(app.app_name, "my-app");

        let found = find_application_by_id(&db, &app.application_id)
            .await
            .expect("failed to find application")
            .expect("application not found");

        assert_eq!(found.name, "My App");
    }

    /// J-55 (run 6): update_application must bump `updated_at`; it previously
    /// stayed frozen at the creation value.
    #[tokio::test]
    async fn test_update_application_bumps_updated_at() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, _, project) = setup_with_project(&db).await;
        let environment = create_environment(&db, "production".into(), project.project_id)
            .await
            .expect("failed to create environment");
        let app = create_application(
            &db,
            "Patch Me".into(),
            "patch-me".into(),
            environment.environment_id,
        )
        .await
        .expect("failed to create application");
        let created_at = app.created_at.clone();

        // Ensure the clock demonstrably advances (timestamps are nanosecond
        // RFC 3339 strings, but don't rely on sub-millisecond resolution).
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;

        let mut active: application::ActiveModel = app.clone().into();
        active.name = Set("Patched".into());
        let updated = update_application(&db, active).await.expect("failed to update application");

        assert_eq!(updated.name, "Patched");
        assert_ne!(
            updated.updated_at, created_at,
            "updated_at must advance past created_at on update"
        );
    }

    #[tokio::test]
    async fn test_find_applications_by_environment() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, _, project) = setup_with_project(&db).await;
        let environment = create_environment(&db, "production".into(), project.project_id)
            .await
            .expect("failed to create environment");

        create_application(&db, "App1".into(), "app1".into(), environment.environment_id.clone())
            .await
            .expect("failed to create app 1");
        create_application(&db, "App2".into(), "app2".into(), environment.environment_id.clone())
            .await
            .expect("failed to create app 2");

        let apps = find_applications_by_environment(&db, &environment.environment_id)
            .await
            .expect("failed to find applications");
        assert_eq!(apps.len(), 2);
    }

    // ── compose tests ─────────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_and_find_compose() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (_, _, project) = setup_with_project(&db).await;
        let environment = create_environment(&db, "production".into(), project.project_id)
            .await
            .expect("failed to create environment");

        let compose = create_compose(
            &db,
            "My Stack".into(),
            "my-stack".into(),
            environment.environment_id.clone(),
            "version: '3'\nservices: {}".into(),
            SourceTypeCompose::Github,
        )
        .await
        .expect("failed to create compose");

        assert_ne!(compose.compose_id, "");
        assert_eq!(compose.name, "My Stack");

        let found = find_compose_by_id(&db, &compose.compose_id)
            .await
            .expect("failed to find compose")
            .expect("compose not found");

        assert_eq!(found.compose_id, compose.compose_id);
    }

    // ── deployment tests ──────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_and_find_deployment() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;

        let deployment =
            create_deployment(&db, "Deploy v1".into(), "/var/log/deploy.log".into(), None, None)
                .await
                .expect("failed to create deployment");

        assert_ne!(deployment.deployment_id, "");
        assert_eq!(deployment.title, "Deploy v1");

        let found = find_deployment_by_id(&db, &deployment.deployment_id)
            .await
            .expect("failed to find deployment")
            .expect("deployment not found");

        assert_eq!(found.deployment_id, deployment.deployment_id);
    }

    // ── schedule tests ────────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_and_find_schedule() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;

        let schedule = create_schedule(
            &db,
            "Nightly Backup".into(),
            "0 2 * * *".into(),
            "echo hello".into(),
            ShellType::Bash,
            ScheduleType::Server,
            "service-123".into(),
        )
        .await
        .expect("failed to create schedule");

        assert_ne!(schedule.schedule_id, "");
        assert_eq!(schedule.name, "Nightly Backup");
        assert_eq!(schedule.cron_expression, "0 2 * * *");

        let found = find_schedule_by_id(&db, &schedule.schedule_id)
            .await
            .expect("failed to find schedule")
            .expect("schedule not found");

        assert_eq!(found.schedule_id, schedule.schedule_id);
    }

    #[tokio::test]
    async fn test_find_all_schedules() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;

        create_schedule(
            &db,
            "S1".into(),
            "* * * * *".into(),
            "echo 1".into(),
            ShellType::Sh,
            ScheduleType::Application,
            "svc1".into(),
        )
        .await
        .expect("failed to create schedule 1");
        create_schedule(
            &db,
            "S2".into(),
            "0 * * * *".into(),
            "echo 2".into(),
            ShellType::Bash,
            ScheduleType::Compose,
            "svc2".into(),
        )
        .await
        .expect("failed to create schedule 2");

        let all = find_all_schedules(&db).await.expect("failed to list schedules");
        assert_eq!(all.len(), 2);
    }
}

// ---------------------------------------------------------------------------
// Pure unit tests (no database required)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod unit_tests {
    use super::{DeploymentPart, schedule_target_columns, summarize_deployment_parts};
    use crate::db::entities::enums::{DeploymentStatus, ScheduleType};

    #[test]
    fn schedule_target_columns_routes_by_schedule_type() {
        let (app, compose, server) =
            schedule_target_columns(ScheduleType::Application, "app_1".into());
        assert_eq!((app.as_deref(), compose, server), (Some("app_1"), None, None));

        let (app, compose, server) = schedule_target_columns(ScheduleType::Compose, "cmp_2".into());
        assert_eq!((app, compose.as_deref(), server), (None, Some("cmp_2"), None));

        let (app, compose, server) = schedule_target_columns(ScheduleType::Server, "srv_3".into());
        assert_eq!((app, compose, server.as_deref()), (None, None, Some("srv_3")));

        let (app, compose, server) =
            schedule_target_columns(ScheduleType::LocalServer, "srv_4".into());
        assert_eq!((app, compose, server.as_deref()), (None, None, Some("srv_4")));
    }

    #[test]
    fn a_failed_part_names_both_servers_in_the_parent_reason() {
        // P04.S07: one node failing must not hide the other's success.
        let parts = [
            DeploymentPart {
                status: Some(DeploymentStatus::Done),
                label: "the local server",
                error_message: None,
            },
            DeploymentPart {
                status: Some(DeploymentStatus::Error),
                label: "remote",
                error_message: Some("failed to pull image"),
            },
        ];
        let outcome = summarize_deployment_parts(&parts).unwrap();
        assert_eq!(outcome.status, DeploymentStatus::Error);
        assert!(outcome.finished);
        let reason = outcome.error_message.unwrap();
        assert!(reason.contains("remote"), "{reason}");
        assert!(reason.contains("failed to pull image"), "{reason}");
        assert!(reason.contains("the local server"), "{reason}");
    }

    #[test]
    fn schedule_target_columns_empty_id_targets_nothing() {
        for ty in [ScheduleType::Application, ScheduleType::Compose, ScheduleType::Server] {
            assert_eq!(schedule_target_columns(ty, String::new()), (None, None, None));
        }
    }
}
