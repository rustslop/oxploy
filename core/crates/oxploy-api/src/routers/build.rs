//! Builds as a resource (BLD-019, BLD-020, BLD-021, BLD-023, P05.S13).
//!
//! A build is a row of its own: a source, a builder, tag rules, platforms
//! and a registry. Running it puts a job of kind `build` on the queue, which
//! builds one version and pushes every tag of it
//! (`oxploy_jobs::build_resource`). One run of a build is on the queue at a
//! time; a second is a `409`.
//!
//! An application follows a build through its `buildId`: each of its deploys
//! takes the build's newest version and builds nothing.
//!
//! The routes need the permissions of an application: a build is what an
//! application's image is made of.

#![allow(missing_docs)]

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use oxploy_domain::build_resource::{
    BuildDefinition, BuildSpec, TagRules, parse_platforms, validate_build,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::build;
use oxploy_infra::db::entities::enums::{BuilderTypeEnum, JobKind};
use oxploy_infra::db::services::core::{find_environment_by_id, generate_id};
use oxploy_infra::db::services::infra::{
    count_build_followers, find_build_by_id, find_builder_by_id, find_builds, find_registry_by_id,
};
use oxploy_jobs::build_resource::{self, BuildMonthlyStats, BuildVersion};
use oxploy_jobs::job::BuildJob;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, ModelTrait, PaginatorTrait, QueryFilter, Set,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::{actor_of, field_validation_error};
use crate::state::AppState;

/// A build as the API shows it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuildResponse {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub environment_id: String,
    /// The server a run builds on; `None` is the one Oxploy runs on.
    pub build_server_id: Option<String>,
    /// The builder a run builds on (BLD-022): a server, or a cloud instance
    /// that exists for one run. Not set together with `build_server_id`.
    pub builder_id: Option<String>,
    /// The registry the image is pushed to; `None` leaves it on the server
    /// that built it.
    pub registry_id: Option<String>,
    /// The image name, when the build's name is not used as one.
    pub image_name: Option<String>,
    /// The source and the builder.
    pub config: BuildSpec,
    /// The platforms of a multi-platform build; empty for the daemon's own.
    pub platforms: Vec<String>,
    /// How the image of a version is tagged.
    pub tag_rules: TagRules,
    /// The version of the last run that ended well, as `1.2.3`.
    pub latest_version: Option<String>,
    /// The image of that version: the repository and its full version tag.
    pub latest_image: Option<String>,
    /// The commit that version built.
    pub latest_commit: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<build::Model> for BuildResponse {
    fn from(m: build::Model) -> Self {
        Self {
            tag_rules: build_resource::rules_of(&m),
            id: m.build_id,
            name: m.name,
            description: m.description,
            environment_id: m.environment_id,
            build_server_id: m.build_server_id,
            builder_id: m.builder_id,
            registry_id: m.registry_id,
            image_name: m.image_name.clone(),
            config: serde_json::from_value(m.config.clone()).unwrap_or_default(),
            platforms: serde_json::from_value(m.platforms.clone().unwrap_or_default())
                .unwrap_or_default(),
            latest_version: m.latest_version,
            latest_image: m.latest_image,
            latest_commit: m.latest_commit,
            created_at: rfc3339(m.created_at),
            updated_at: rfc3339(m.updated_at),
        }
    }
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}

/// The body of `POST /builds`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateBuildRequest {
    /// The build's name, and its image name when `imageName` is not set.
    pub name: String,
    pub description: Option<String>,
    /// The environment the build belongs to.
    pub environment_id: String,
    pub build_server_id: Option<String>,
    /// The builder a run builds on, instead of `build_server_id`.
    pub builder_id: Option<String>,
    pub registry_id: Option<String>,
    pub image_name: Option<String>,
    /// The source and the builder.
    #[serde(default)]
    pub config: BuildSpec,
    /// The platforms of a multi-platform build.
    #[serde(default)]
    pub platforms: Vec<String>,
    /// How the image of a version is tagged.
    #[serde(default)]
    pub tag_rules: TagRules,
}

/// The body of `PATCH /builds/{id}`. A field left out is unchanged, and
/// `null` clears one that can be empty.
#[derive(Debug, Default, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateBuildRequest {
    pub description: Option<String>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub build_server_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub builder_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub registry_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "super::network::deserialize_nullable_string")]
    pub image_name: Option<Option<String>>,
    /// The source and the builder, as a whole.
    pub config: Option<BuildSpec>,
    /// The platforms; an empty list is the daemon's own.
    pub platforms: Option<Vec<String>>,
    /// How the image of a version is tagged, as a whole.
    pub tag_rules: Option<TagRules>,
}

/// The query of `GET /builds`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListBuildsQuery {
    /// Only the builds of this environment.
    pub environment_id: Option<String>,
}

/// The query of `GET /builds/{id}/stats`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct StatsQuery {
    /// The month, as `2026-12`; the current one when left out.
    pub month: Option<String>,
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim().to_owned();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn job_error(error: oxploy_jobs::JobError) -> ApiError {
    match error {
        oxploy_jobs::JobError::NotFound { resource_type, id } => {
            ApiError::NotFound(format!("{resource_type} {id} not found"))
        }
        other => ApiError::Internal(other.to_string()),
    }
}

fn not_found(id: &str) -> ApiError {
    ApiError::NotFound(format!("build {id} not found"))
}

async fn find(state: &AppState, id: &str) -> Result<build::Model, ApiError> {
    find_build_by_id(&state.db, id).await?.ok_or_else(|| not_found(id))
}

async fn find_for(
    auth: &AuthUser,
    state: &AppState,
    id: &str,
    action: Action,
) -> Result<build::Model, ApiError> {
    let row = find(state, id).await?;
    crate::routers::ownership::environment(auth, &state.db, &row.environment_id, action)
        .await
        .map_err(|error| match error {
            ApiError::NotFound(_) => not_found(id),
            other => other,
        })?;
    Ok(row)
}

async fn require_targets(
    auth: &AuthUser,
    state: &AppState,
    build_server_id: Option<&str>,
    builder_id: Option<&str>,
    registry_id: Option<&str>,
) -> Result<(), ApiError> {
    crate::tenancy::require_named_server(auth, &state.db, build_server_id).await?;
    crate::tenancy::require_registry(auth, &state.db, registry_id).await?;
    if let Some(id) = builder_id.map(str::trim).filter(|id| !id.is_empty())
        && let Some(builder) = find_builder_by_id(&state.db, id).await?
    {
        crate::routers::builder::require_builder(auth, &state.db, &builder).await?;
    }
    Ok(())
}

pub(crate) async fn require_usable(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    build_id: Option<&str>,
) -> Result<(), ApiError> {
    if let Some(id) = build_id
        && let Some(row) = find_build_by_id(db, id).await?
    {
        crate::routers::ownership::environment(auth, db, &row.environment_id, Action::Read)
            .await
            .map_err(|_| not_found(id))?;
    }
    Ok(())
}

fn platforms_or_422(raw: &[String]) -> Result<Vec<String>, ApiError> {
    parse_platforms(raw).map_err(|e| field_validation_error("platforms", e.0))
}

/// Refuse a build that cannot run: `422`, on the field the fault is on.
fn check(definition: &BuildDefinition<'_>) -> Result<(), ApiError> {
    validate_build(definition).map_err(|e| {
        let message = e.0;
        let field = ["name", "image_name", "image_tag", "build_type", "source_type", "platforms"]
            .into_iter()
            .find(|field| {
                message.starts_with(field) && message[field.len()..].starts_with([':', ' '])
            })
            .unwrap_or("build");
        field_validation_error(field, message)
    })
}

/// A build names at most one place to build on, and its builder must be
/// one that can run it: an AWS builder's instance is terminated after each
/// run, so the build has to push its image to a registry.
async fn builder_check(
    state: &AppState,
    build_server_id: Option<&str>,
    builder_id: Option<&str>,
    has_registry: bool,
) -> Result<Option<BuilderTypeEnum>, ApiError> {
    if let Some(builder_id) = builder_id {
        if build_server_id.is_some() {
            return Err(field_validation_error(
                "builder_id",
                "a build names either build_server_id or builder_id, not both".to_owned(),
            ));
        }
        let builder = find_builder_by_id(&state.db, builder_id).await?.ok_or_else(|| {
            field_validation_error("builder_id", format!("builder {builder_id} not found"))
        })?;
        if builder.builder_type == BuilderTypeEnum::Aws && !has_registry {
            return Err(field_validation_error(
                "registry_id",
                "a build on an aws builder needs a registry: the instance is terminated after \
                 each run, and nowhere else keeps the image"
                    .to_owned(),
            ));
        }
        return Ok(Some(builder.builder_type));
    }
    Ok(None)
}

/// The server a run of the build waits its turn on: the build's own, or a
/// server builder's. An AWS builder's run has an instance of its own.
async fn queue_server(state: &AppState, row: &build::Model) -> Result<Option<String>, ApiError> {
    let Some(builder_id) = row.builder_id.as_deref() else {
        return Ok(row.build_server_id.clone());
    };
    let builder =
        find_builder_by_id(&state.db, builder_id).await?.ok_or_else(|| not_found(builder_id))?;
    if builder.builder_type == BuilderTypeEnum::Server {
        return Ok(Some(oxploy_jobs::cloud_builder::server_of(&builder).map_err(job_error)?));
    }
    Ok(None)
}

async fn registry_exists(state: &AppState, registry_id: Option<&str>) -> Result<(), ApiError> {
    if let Some(registry_id) = registry_id
        && find_registry_by_id(&state.db, registry_id).await?.is_none()
    {
        return Err(field_validation_error(
            "registry_id",
            format!("registry {registry_id} not found"),
        ));
    }
    Ok(())
}

fn encoded<T: Serialize>(value: &T) -> Result<serde_json::Value, ApiError> {
    serde_json::to_value(value)
        .map_err(|e| ApiError::Internal(format!("build could not be encoded: {e}")))
}

fn stored_platforms(platforms: &[String]) -> Result<Option<serde_json::Value>, ApiError> {
    if platforms.is_empty() {
        return Ok(None);
    }
    Ok(Some(encoded(&platforms)?))
}

/// `GET /builds`: the builds, by name.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/builds",
    operation_id = "build_list_builds",
    tag = "build",
    params(ListBuildsQuery),
    responses((status = OK, body = Vec<BuildResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_builds(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListBuildsQuery>,
) -> Result<Json<Vec<BuildResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let rows = find_builds(
        &state.db,
        query.environment_id.as_deref().map(str::trim).filter(|id| !id.is_empty()),
    )
    .await?;
    let mut visible = Vec::new();
    for row in rows {
        let environment = crate::routers::ownership::environment(
            &auth,
            &state.db,
            &row.environment_id,
            Action::Read,
        )
        .await;
        if environment.is_ok() {
            visible.push(BuildResponse::from(row));
        }
    }
    Ok(Json(visible))
}

/// `POST /builds`: make a build.
#[instrument(skip_all, fields(name = %body.name))]
#[utoipa::path(
    post,
    path = "/builds",
    operation_id = "build_create_build",
    tag = "build",
    request_body = CreateBuildRequest,
    responses((status = CREATED, body = BuildResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_build(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateBuildRequest>,
) -> Result<(StatusCode, Json<BuildResponse>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::Application)?;
    let name = body.name.trim().to_owned();
    if name.is_empty() {
        return Err(field_validation_error("name", "the build needs a name".to_owned()));
    }
    if find_environment_by_id(&state.db, body.environment_id.trim()).await?.is_none() {
        return Err(field_validation_error(
            "environment_id",
            format!("environment {} not found", body.environment_id.trim()),
        ));
    }
    crate::routers::ownership::environment(
        &auth,
        &state.db,
        body.environment_id.trim(),
        Action::Create,
    )
    .await?;
    let registry_id = body.registry_id.and_then(non_empty);
    require_targets(
        &auth,
        &state,
        body.build_server_id.as_deref(),
        body.builder_id.as_deref(),
        registry_id.as_deref(),
    )
    .await?;
    registry_exists(&state, registry_id.as_deref()).await?;
    let platforms = platforms_or_422(&body.platforms)?;
    let builder_id = body.builder_id.and_then(non_empty);
    builder_check(
        &state,
        body.build_server_id.as_deref(),
        builder_id.as_deref(),
        registry_id.is_some(),
    )
    .await?;
    check(&BuildDefinition {
        name: &name,
        spec: &body.config,
        rules: &body.tag_rules,
        platforms: &platforms,
        image_name: body.image_name.as_deref(),
        has_registry: registry_id.is_some(),
    })?;
    let taken = build::Entity::find()
        .filter(build::Column::Name.eq(name.as_str()))
        .count(&state.db)
        .await?;
    if taken > 0 {
        return Err(ApiError::Conflict(format!("a build named {name} exists already")));
    }

    let now = OffsetDateTime::now_utc();
    let saved = build::ActiveModel {
        build_id: Set(generate_id()),
        name: Set(name),
        description: Set(body.description.and_then(non_empty)),
        environment_id: Set(body.environment_id.trim().to_owned()),
        build_server_id: Set(body.build_server_id.and_then(non_empty)),
        builder_id: Set(builder_id),
        registry_id: Set(registry_id),
        image_name: Set(body.image_name.and_then(non_empty)),
        config: Set(encoded(&body.config)?),
        image_tag: Set(body.tag_rules.image_tag.clone()),
        include_version_tags: Set(body.tag_rules.include_version_tags),
        include_latest_tag: Set(body.tag_rules.include_latest_tag),
        include_commit_tag: Set(body.tag_rules.include_commit_tag),
        version_major: Set(body.tag_rules.version_major),
        version_minor: Set(body.tag_rules.version_minor),
        version_patch: Set(body.tag_rules.version_patch),
        auto_increment: Set(body.tag_rules.auto_increment),
        platforms: Set(stored_platforms(&platforms)?),
        latest_version: Set(None),
        latest_image: Set(None),
        latest_commit: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&state.db)
    .await?;
    Ok((StatusCode::CREATED, Json(saved.into())))
}

/// `GET /builds/{id}`: one build.
#[instrument(skip_all, fields(build_id = %id))]
#[utoipa::path(
    get,
    path = "/builds/{id}",
    operation_id = "build_get_build",
    tag = "build",
    params(("id" = String, Path)),
    responses((status = OK, body = BuildResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_build(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<BuildResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    Ok(BuildResponse::from(find_for(&auth, &state, &id, Action::Read).await?).into())
}

/// `PATCH /builds/{id}`: change a build.
///
/// The source and the builder, and the tag rules, each go as a whole; the
/// rest field by field. What cannot run is refused as on creation. The name
/// and the environment stay: applications follow the build by them.
#[instrument(skip_all, fields(build_id = %id))]
#[utoipa::path(
    patch,
    path = "/builds/{id}",
    operation_id = "build_update_build",
    tag = "build",
    params(("id" = String, Path)),
    request_body = UpdateBuildRequest,
    responses((status = OK, body = BuildResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_build(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateBuildRequest>,
) -> Result<Json<BuildResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let row = find_for(&auth, &state, &id, Action::Update).await?;

    let registry_id = body
        .registry_id
        .map_or_else(|| row.registry_id.clone(), |registry_id| registry_id.and_then(non_empty));
    registry_exists(&state, registry_id.as_deref()).await?;
    let image_name = body.image_name.as_ref().map_or_else(
        || row.image_name.clone(),
        |image_name| image_name.clone().and_then(non_empty),
    );
    let spec = match body.config.as_ref() {
        Some(spec) => spec.clone(),
        None => build_resource::spec_of(&row).map_err(job_error)?,
    };
    let rules = body.tag_rules.clone().unwrap_or_else(|| build_resource::rules_of(&row));
    let platforms = match body.platforms {
        Some(platforms) => platforms_or_422(&platforms)?,
        None => build_resource::platforms_of(&row).map_err(job_error)?,
    };
    let build_server_id = body
        .build_server_id
        .map_or_else(|| row.build_server_id.clone(), |server_id| server_id.and_then(non_empty));
    let builder_id = body
        .builder_id
        .map_or_else(|| row.builder_id.clone(), |builder_id| builder_id.and_then(non_empty));
    require_targets(
        &auth,
        &state,
        build_server_id.as_deref().filter(|id| Some(*id) != row.build_server_id.as_deref()),
        builder_id.as_deref().filter(|id| Some(*id) != row.builder_id.as_deref()),
        registry_id.as_deref().filter(|id| Some(*id) != row.registry_id.as_deref()),
    )
    .await?;
    builder_check(&state, build_server_id.as_deref(), builder_id.as_deref(), registry_id.is_some())
        .await?;
    check(&BuildDefinition {
        name: &row.name,
        spec: &spec,
        rules: &rules,
        platforms: &platforms,
        image_name: image_name.as_deref(),
        has_registry: registry_id.is_some(),
    })?;

    let mut active: build::ActiveModel = row.into();
    if let Some(description) = body.description {
        active.description = Set(Some(description));
    }
    active.build_server_id = Set(build_server_id);
    active.builder_id = Set(builder_id);
    active.registry_id = Set(registry_id);
    if body.image_name.is_some() {
        active.image_name = Set(image_name);
    }
    if body.config.is_some() {
        active.config = Set(encoded(&spec)?);
    }
    active.platforms = Set(stored_platforms(&platforms)?);
    if body.tag_rules.is_some() {
        active.image_tag = Set(rules.image_tag.clone());
        active.include_version_tags = Set(rules.include_version_tags);
        active.include_latest_tag = Set(rules.include_latest_tag);
        active.include_commit_tag = Set(rules.include_commit_tag);
        active.version_major = Set(rules.version_major);
        active.version_minor = Set(rules.version_minor);
        active.version_patch = Set(rules.version_patch);
        active.auto_increment = Set(rules.auto_increment);
    }
    active.updated_at = Set(OffsetDateTime::now_utc());
    let saved = active.update(&state.db).await?;
    Ok(Json(saved.into()))
}

/// What forgetting a build answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct BuildDeleteResponse {
    pub ok: bool,
}

/// What running a build answers: the queued job and its status.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct BuildDeployResponse {
    pub job_id: String,
    pub status: String,
}

/// The log of one run of a build, and where it is kept.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuildRunLogsResponse {
    pub logs: String,
    pub log_path: String,
}

/// `DELETE /builds/{id}`: forget a build.
///
/// A build with a run waiting or running is a `409`, and so is one an
/// application follows: unset `buildId` on those first. The images it pushed
/// stay in their registry.
#[instrument(skip_all, fields(build_id = %id))]
#[utoipa::path(
    delete,
    path = "/builds/{id}",
    operation_id = "build_delete_build",
    tag = "build",
    params(("id" = String, Path)),
    responses((status = OK, body = BuildDeleteResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_build(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<BuildDeleteResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    let row = find_for(&auth, &state, &id, Action::Delete).await?;
    if let Some(active) =
        build_resource::active_run(&state.db, &row.build_id).await.map_err(job_error)?
    {
        return Err(ApiError::Conflict(format!(
            "a run of build \"{}\" is {}; cancel it or wait for it to end",
            row.name, active.status
        )));
    }
    let followers = count_build_followers(&state.db, &row.build_id).await?;
    if followers > 0 {
        return Err(ApiError::Conflict(format!(
            "{followers} application(s) follow build \"{}\": unset buildId on them first",
            row.name
        )));
    }
    row.delete(&state.db).await?;
    Ok(Json(BuildDeleteResponse { ok: true }))
}

/// `POST /builds/{id}/deploy`: run the build.
///
/// Puts a job of kind `build` on the queue for the build's server, so it
/// waits its turn under `builds_concurrency` like any other build there.
#[instrument(skip_all, fields(build_id = %id))]
#[utoipa::path(
    post,
    path = "/builds/{id}/deploy",
    operation_id = "build_deploy_build",
    tag = "build",
    params(("id" = String, Path)),
    responses((status = ACCEPTED, body = BuildDeployResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deploy_build(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<BuildDeployResponse>), ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let row = find_for(&auth, &state, &id, Action::Execute).await?;
    if let Some(active) =
        build_resource::active_run(&state.db, &row.build_id).await.map_err(job_error)?
    {
        return Err(ApiError::Conflict(format!(
            "a run of build \"{}\" is {} already; one runs at a time",
            row.name, active.status
        )));
    }
    let server_id = queue_server(&state, &row).await?;
    let payload = BuildJob {
        build_id: row.build_id,
        build_name: row.name,
        data_dir: state.config.data_dir.clone(),
    };
    let new_job = oxploy_jobs::queue::NewJob::new(
        JobKind::Build,
        &payload,
        server_id.as_deref(),
        actor_of(&auth),
    )?;
    let queued = oxploy_jobs::queue::enqueue(&state.db, new_job).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(BuildDeployResponse { job_id: queued.id, status: "queued".to_owned() }),
    ))
}

/// `GET /builds/{id}/versions`: the versions of the build, newest first.
#[instrument(skip_all, fields(build_id = %id))]
#[utoipa::path(
    get,
    path = "/builds/{id}/versions",
    operation_id = "build_list_versions",
    tag = "build",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<BuildVersion>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_versions(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<BuildVersion>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    find_for(&auth, &state, &id, Action::Read).await?;
    Ok(Json(build_resource::versions(&state.db, &id).await.map_err(job_error)?))
}

/// `GET /builds/{id}/stats?month=YYYY-MM`: the runs of one month, how many
/// failed, and how long they took (BLD-023).
#[instrument(skip_all, fields(build_id = %id, month = ?query.month))]
#[utoipa::path(
    get,
    path = "/builds/{id}/stats",
    operation_id = "build_monthly_stats",
    tag = "build",
    params(("id" = String, Path), StatsQuery),
    responses((status = OK, body = BuildMonthlyStats)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn monthly_stats(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<StatsQuery>,
) -> Result<Json<BuildMonthlyStats>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    find_for(&auth, &state, &id, Action::Read).await?;
    let (year, month) = if let Some(month) = query.month.map(|month| month.trim().to_owned()) {
        month_bounds(&month)?
    } else {
        let now = OffsetDateTime::now_utc();
        (now.year(), u8::from(now.month()))
    };
    Ok(Json(build_resource::monthly_stats(&state.db, &id, year, month).await.map_err(job_error)?))
}

/// The year and month of `YYYY-MM`, or a `400`.
fn month_bounds(month: &str) -> Result<(i32, u8), ApiError> {
    let refused = || ApiError::BadRequest(format!("month is written YYYY-MM, not {month:?}"));
    let (year, number) = month.split_once('-').ok_or_else(refused)?;
    let year = year.parse::<i32>().map_err(|_| refused())?;
    let number = number.parse::<u8>().map_err(|_| refused())?;
    if !(1..=12).contains(&number) {
        return Err(refused());
    }
    Ok((year, number))
}

/// `GET /builds/{id}/runs/{job_id}/logs`: the log of one run of the build.
#[instrument(skip_all, fields(build_id = %id, job_id = %job_id))]
#[utoipa::path(
    get,
    path = "/builds/{id}/runs/{job_id}/logs",
    operation_id = "build_read_run_logs",
    tag = "build",
    params(("id" = String, Path), ("job_id" = String, Path)),
    responses((status = OK, body = BuildRunLogsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_run_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, job_id)): Path<(String, String)>,
) -> Result<Json<BuildRunLogsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    find_for(&auth, &state, &id, Action::Read).await?;
    let path = build_resource::run_log_path_of(&state.db, &id, &job_id).await.map_err(job_error)?;
    let logs = tokio::fs::read_to_string(&path).await.unwrap_or_default();
    Ok(Json(BuildRunLogsResponse { logs, log_path: path }))
}
