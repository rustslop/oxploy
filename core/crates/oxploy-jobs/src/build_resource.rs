//! A run of a `build` resource (BLD-019, BLD-020, BLD-021, BLD-023, P05.S13).
//!
//! A `build` row says what to build, with which builder, under which tags
//! and to which registry. [`run_build`] is its job: it takes the version of
//! the run, prepares the source, builds, pushes every tag, and records the
//! version as the one a deployment that follows the build deploys
//! ([`newest_version`]). The runs of a build are its jobs of kind `build`,
//! which is where [`versions`] and [`monthly_stats`] read from.
//!
//! The builders are those of an application's deploy, through the same
//! [`BuildContext`]. A build for several platforms is a manifest list, which
//! the daemon's image store does not take: the builders that run `docker
//! build` then go through Buildx and push as they build.
//!
//! A build builds on its server, or on the builder it names (BLD-022): a
//! server, or a cloud instance that exists for one run, which
//! [`crate::cloud_builder`] starts and terminates around [`build_run`].

use std::collections::HashMap;
use std::path::PathBuf;

use oxploy_domain::build_resource::{
    BuildSourceType, BuildSpec, TagRules, Version, image_tags, parse_platforms,
};
use oxploy_domain::types::BuildType;
use oxploy_infra::db::entities::build;
use oxploy_infra::db::entities::enums::{BuilderTypeEnum, JobKind, JobStatus};
use oxploy_infra::db::entities::job;
use oxploy_infra::db::services::infra::{find_build_by_id, find_builder_by_id};
use oxploy_infra::docker::DockerClient;
use oxploy_infra::docker::registry_auth::normalize_registry_address;
use oxploy_infra::server::ServerContext;
use sea_orm::sea_query::Expr;
use sea_orm::sea_query::extension::postgres::PgExpr;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Select};
use serde::Serialize;
use time::OffsetDateTime;
use tracing::{info, instrument, warn};
use utoipa::ToSchema;

use crate::JobError;
use crate::JobResult;
use crate::build as image_build;
use crate::cancel::CancelScope;
use crate::cloud_builder::{self, CloudRun};
use crate::deploy::{
    BuildContext, RegistryAuth, append_log, clone_and_prepare, prepare_inline_dockerfile,
    push_image_on_server, resolve_git_ssh_key, resolve_registry_auth,
};
use crate::job::{BuildJob, BuildRunResult, DeployJob, HostColumns};
use crate::queue::IN_QUEUE;

/// The builder options of a build row, or an error naming the build when its
/// `config` cannot be read.
pub fn spec_of(row: &build::Model) -> JobResult<BuildSpec> {
    serde_json::from_value(row.config.clone()).map_err(|e| {
        JobError::Other(format!("the config of build \"{}\" cannot be read: {e}", row.name))
    })
}

/// The tag rules of a build row.
#[must_use]
pub fn rules_of(row: &build::Model) -> TagRules {
    TagRules {
        version_major: row.version_major,
        version_minor: row.version_minor,
        version_patch: row.version_patch,
        auto_increment: row.auto_increment,
        include_version_tags: row.include_version_tags,
        include_latest_tag: row.include_latest_tag,
        include_commit_tag: row.include_commit_tag,
        image_tag: row.image_tag.clone(),
    }
}

/// The platforms a build is for; empty when it builds for the daemon's own.
pub fn platforms_of(row: &build::Model) -> JobResult<Vec<String>> {
    let Some(raw) = &row.platforms else { return Ok(Vec::new()) };
    let raw: Vec<String> = serde_json::from_value(raw.clone()).map_err(|e| {
        JobError::Other(format!("the platforms of build \"{}\" cannot be read: {e}", row.name))
    })?;
    parse_platforms(&raw).map_err(|e| {
        JobError::Other(format!("the platforms of build \"{}\" are not valid: {}", row.name, e.0))
    })
}

/// The file the run `job_id` of the build `build_name` writes its log to.
#[must_use]
pub fn run_log_path(data_dir: &str, build_name: &str, job_id: &str) -> String {
    format!("{}/builds/{}/{}.log", data_dir.trim_end_matches('/'), build_name, job_id)
}

/// The image repository a build pushes to.
///
/// With a registry it is the registry's address, the registry's image
/// prefix when it has one, and the image name; without one it is the image
/// name alone, and the image stays on the server that built it. The build's
/// name stands in when no image name is set.
#[must_use]
pub fn image_repository(row: &build::Model, registry_auth: Option<&RegistryAuth>) -> String {
    let name =
        row.image_name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&row.name);
    let Some(registry) = registry_auth else { return name.to_owned() };
    let base = normalize_registry_address(&registry.registry_url);
    if base.is_empty() {
        return name.to_owned();
    }
    let prefix = registry.image_prefix.as_deref().map(str::trim).filter(|p| !p.is_empty());
    prefix.map_or_else(|| format!("{base}/{name}"), |prefix| format!("{base}/{prefix}/{name}"))
}

/// The version a deployment that follows a build deploys.
#[derive(Debug, Clone)]
pub struct FollowedVersion {
    /// The build's name.
    pub build_name: String,
    /// The image of the build's newest version.
    pub image: String,
    /// The registry the image is pushed to, when the build has one.
    pub registry_id: Option<String>,
}

/// The newest version of the build, for a deployment that follows it.
///
/// # Errors
///
/// [`JobError::NotFound`] when no build has that id, and
/// [`JobError::DeployFailed`] when the build has no version yet: no run of
/// it has ended well.
pub async fn newest_version(db: &DatabaseConnection, build_id: &str) -> JobResult<FollowedVersion> {
    let row =
        find_build_by_id(db, build_id).await.map_err(JobError::Database)?.ok_or_else(|| {
            JobError::NotFound { resource_type: "build".to_owned(), id: build_id.to_owned() }
        })?;
    let image = row.latest_image.clone().filter(|image| !image.is_empty()).ok_or_else(|| {
        JobError::DeployFailed(format!(
            "build \"{}\" has no version yet: run it before deploying an application that follows \
             it",
            row.name
        ))
    })?;
    Ok(FollowedVersion { build_name: row.name, image, registry_id: row.registry_id })
}

/// The jobs of the runs of the build.
fn build_jobs(build_id: &str) -> Select<job::Entity> {
    job::Entity::find()
        .filter(job::Column::Kind.eq(JobKind::Build))
        .filter(Expr::col(job::Column::Payload).cast_json_field("build_id").eq(build_id))
}

/// The run of the build that is waiting for a worker or running, if there is
/// one.
pub async fn active_run(db: &DatabaseConnection, build_id: &str) -> JobResult<Option<job::Model>> {
    Ok(build_jobs(build_id).filter(job::Column::Status.is_in(IN_QUEUE)).one(db).await?)
}

/// The log of the run `job_id` of the build `build_id`.
///
/// # Errors
///
/// [`JobError::NotFound`] when no job of that build has that id.
pub async fn run_log_path_of(
    db: &DatabaseConnection,
    build_id: &str,
    job_id: &str,
) -> JobResult<String> {
    let job = build_jobs(build_id).filter(job::Column::Id.eq(job_id)).one(db).await?.ok_or_else(
        || JobError::NotFound { resource_type: "build run".to_owned(), id: job_id.to_owned() },
    )?;
    let payload: BuildJob = serde_json::from_value(job.payload.clone()).map_err(|e| {
        JobError::Other(format!("the payload of build run {job_id} cannot be read: {e}"))
    })?;
    Ok(run_log_path(&payload.data_dir, &payload.build_name, &job.id))
}

/// One version of a build: what a run that ended well produced.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BuildVersion {
    /// The job that built it.
    pub job_id: String,
    /// The version, as `1.2.3`.
    pub version: String,
    /// The image of the version: the repository and its full version tag.
    pub image: String,
    /// Every reference the version was tagged and pushed under.
    pub tags: Vec<String>,
    /// The commit built, when the source is a Git repository.
    pub commit: Option<String>,
    /// When the run ended.
    #[schema(value_type = Option<String>)]
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    /// How long the run took.
    pub duration_ms: i64,
}

/// The versions of the build, newest first.
pub async fn versions(db: &DatabaseConnection, build_id: &str) -> JobResult<Vec<BuildVersion>> {
    let jobs = build_jobs(build_id)
        .filter(job::Column::Status.eq(JobStatus::Done))
        .order_by_desc(job::Column::StartedAt)
        .order_by_desc(job::Column::Id)
        .all(db)
        .await?;
    Ok(jobs
        .into_iter()
        .filter_map(|job| {
            let result = serde_json::from_value::<BuildRunResult>(job.result.clone()?).ok()?;
            Some(BuildVersion {
                job_id: job.id,
                version: result.version,
                image: result.image,
                tags: result.tags,
                commit: result.commit,
                finished_at: job.finished_at,
                duration_ms: job.duration_ms,
            })
        })
        .collect())
}

/// What one month of runs of a build came to (BLD-023).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct BuildMonthlyStats {
    /// The month, as `2026-12`.
    pub month: String,
    /// The runs that started in the month.
    pub builds: u64,
    /// Those of them that failed.
    pub build_errors: u64,
    /// How long the runs took together.
    pub build_ms: i64,
    /// When the last of them started.
    #[schema(value_type = Option<String>)]
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_run_at: Option<OffsetDateTime>,
    /// How long that one took.
    pub last_run_ms: Option<i64>,
}

/// The first instant of the month and of the one after it.
fn month_bounds(year: i32, month: u8) -> Result<(OffsetDateTime, OffsetDateTime), JobError> {
    let month = time::Month::try_from(month)
        .map_err(|_| JobError::Other(format!("the month must be 1 to 12, not {month}")))?;
    let first = time::Date::from_calendar_date(year, month, 1)
        .map_err(|_| JobError::Other(format!("{year} is not a year and {month} a month")))?
        .midnight()
        .assume_utc();
    // The first and 31 days is always in the next month.
    let next = (first + time::Duration::days(31))
        .replace_day(1)
        .map_err(|e| JobError::Other(e.to_string()))?;
    Ok((first, next))
}

/// The runs of the build that started in `month` of `year`: how many, how
/// many failed, and how long they took (BLD-023).
pub async fn monthly_stats(
    db: &DatabaseConnection,
    build_id: &str,
    year: i32,
    month: u8,
) -> JobResult<BuildMonthlyStats> {
    let (start, next) = month_bounds(year, month)?;
    let jobs = build_jobs(build_id)
        .filter(job::Column::StartedAt.gte(start))
        .filter(job::Column::StartedAt.lt(next))
        .order_by_asc(job::Column::StartedAt)
        .all(db)
        .await?;
    let mut stats = BuildMonthlyStats {
        month: format!("{year:04}-{month:02}"),
        builds: 0,
        build_errors: 0,
        build_ms: 0,
        last_run_at: None,
        last_run_ms: None,
    };
    for job in jobs {
        let Some(started_at) = job.started_at else { continue };
        stats.builds += 1;
        if job.status == JobStatus::Failed {
            stats.build_errors += 1;
        }
        stats.build_ms = stats.build_ms.saturating_add(job.duration_ms);
        stats.last_run_at = Some(started_at);
        stats.last_run_ms = Some(job.duration_ms);
    }
    Ok(stats)
}

/// Take the version of the run that starts now.
///
/// With the version incrementing, the patch version goes up by one in the
/// same statement that reads it back, so two runs can never take the same
/// version. The major and minor versions are the user's. A run that fails
/// after this has had its version: the next one takes the next.
async fn take_version(db: &DatabaseConnection, row: &build::Model) -> JobResult<Version> {
    let mut update = build::Entity::update_many()
        .col_expr(build::Column::UpdatedAt, Expr::current_timestamp().into())
        .filter(build::Column::BuildId.eq(row.build_id.as_str()));
    if row.auto_increment {
        update = update
            .col_expr(build::Column::VersionPatch, Expr::col(build::Column::VersionPatch).add(1));
    }
    let current =
        update.exec_with_returning(db).await.map_err(JobError::Database)?.into_iter().next();
    let current = current.ok_or_else(|| JobError::NotFound {
        resource_type: "build".to_owned(),
        id: row.build_id.clone(),
    })?;
    Ok(Version {
        major: current.version_major,
        minor: current.version_minor,
        patch: current.version_patch,
    })
}

/// Make the version the one a deployment that follows the build deploys.
async fn record_version(
    db: &DatabaseConnection,
    build_id: &str,
    version: &Version,
    image: &str,
    commit: Option<&str>,
) -> JobResult<()> {
    build::Entity::update_many()
        .col_expr(build::Column::LatestVersion, Expr::value(version.as_str()))
        .col_expr(build::Column::LatestImage, Expr::value(image.to_owned()))
        .col_expr(build::Column::LatestCommit, Expr::value(commit.map(str::to_owned)))
        .col_expr(build::Column::UpdatedAt, Expr::current_timestamp().into())
        .filter(build::Column::BuildId.eq(build_id))
        .exec(db)
        .await
        .map_err(JobError::Database)?;
    Ok(())
}

/// Everything one run of a build works with.
struct Run<'a> {
    /// The job's id, which the clone, the git key and the registry login are
    /// named after.
    id: &'a str,
    /// The run's log.
    log: Option<String>,
    /// The build row as it was when the run started.
    row: &'a build::Model,
    /// Its builder options.
    spec: &'a BuildSpec,
    /// Its tag rules.
    rules: TagRules,
    /// Its platforms.
    platforms: Vec<String>,
    /// The image repository its tags are made on.
    repository: String,
    /// Whether a registry is set, and how to log into it.
    registry_auth: Option<RegistryAuth>,
}

/// The job of a run of a build.
///
/// The version is taken first, because its tags name the image while it is
/// built. Then the source is prepared, the builder runs, every tag is
/// pushed, and the version is recorded as the newest. Everything a deploy
/// can give up, this can too: each step runs through `cancel`, so a run
/// asked to stop ends with [`JobError::Cancelled`].
///
/// The build runs on its server, or on the builder it names, which is a
/// server or a cloud instance that exists for this run ([`run_on_builder`]).
/// `attempt` is which run of the job this is, from one: a cloud instance is
/// recorded under it, so that the sweep can end the ones of a run whose
/// worker stopped.
///
/// # Errors
///
/// [`JobError::NotFound`] when the build no longer exists, and what the
/// source, the builder and the push return.
#[instrument(skip_all, fields(build_id = %payload.build_id, build_name = %payload.build_name))]
#[allow(clippy::large_futures)]
pub async fn run_build(
    db: &DatabaseConnection,
    run_id: &str,
    payload: BuildJob,
    attempt: i32,
    cancel: &CancelScope,
) -> JobResult<BuildRunResult> {
    // The log of the run is written through a redactor of its own (P15.S03).
    crate::redact::scope(run_build_logged(db, run_id, payload, attempt, cancel)).await
}

async fn run_build_logged(
    db: &DatabaseConnection,
    run_id: &str,
    payload: BuildJob,
    attempt: i32,
    cancel: &CancelScope,
) -> JobResult<BuildRunResult> {
    let row = find_build_by_id(db, &payload.build_id)
        .await
        .map_err(JobError::Database)?
        .ok_or_else(|| JobError::NotFound {
            resource_type: "build".to_owned(),
            id: payload.build_id.clone(),
        })?;
    let spec = spec_of(&row)?;
    let platforms = platforms_of(&row)?;
    if platforms.len() > 1
        && !matches!(
            spec.build_type,
            BuildType::Dockerfile | BuildType::Static | BuildType::Railpack
        )
    {
        return Err(JobError::BuildFailed(format!(
            "the {} builder cannot build for several platforms",
            spec.build_type_name()
        )));
    }
    let log = Some(run_log_path(&payload.data_dir, &payload.build_name, run_id));
    let registry_auth =
        resolve_registry_auth(db, row.registry_id.as_deref(), row.registry_id.is_some()).await?;

    let run = Run {
        id: run_id,
        log,
        row: &row,
        spec: &spec,
        rules: rules_of(&row),
        platforms,
        repository: image_repository(&row, registry_auth.as_ref()),
        registry_auth,
    };
    if let Some(builder_id) = row.builder_id.as_deref() {
        return Box::pin(run_on_builder(db, run_id, attempt, &run, builder_id, cancel)).await;
    }
    let server_ctx = ServerContext::resolve(db, row.build_server_id.as_deref())
        .await
        .map_err(JobError::Infra)?;
    let result = Box::pin(build_run(db, &server_ctx, &run, cancel)).await;
    server_ctx.close().await;
    result
}

/// Run on the builder the build names (BLD-022).
///
/// A server builder is the build's server, as `build_server_id` names one.
/// A cloud builder starts an instance for this run, connects to it, and
/// terminates it however the run ends ([`cloud_builder::CloudSession`]).
///
/// # Errors
///
/// [`JobError::NotFound`] when the builder no longer exists, and what the
/// server, the cloud and [`build_run`] return.
async fn run_on_builder(
    db: &DatabaseConnection,
    run_id: &str,
    attempt: i32,
    run: &Run<'_>,
    builder_id: &str,
    cancel: &CancelScope,
) -> JobResult<BuildRunResult> {
    let builder = find_builder_by_id(db, builder_id).await?.ok_or_else(|| JobError::NotFound {
        resource_type: "builder".to_owned(),
        id: builder_id.to_owned(),
    })?;
    if builder.builder_type == BuilderTypeEnum::Server {
        let server_id = cloud_builder::server_of(&builder)?;
        let server_ctx =
            ServerContext::resolve(db, Some(&server_id)).await.map_err(JobError::Infra)?;
        let result = Box::pin(build_run(db, &server_ctx, run, cancel)).await;
        server_ctx.close().await;
        return result;
    }
    let provider = cloud_builder::provider_of(&builder)?;
    let cloud = CloudRun { job_id: run_id, attempt, builder: &builder, log: run.log.as_deref() };
    let session =
        Box::pin(cloud_builder::CloudSession::start(db, &cloud, provider, cancel)).await?;
    let built = Box::pin(build_run(db, session.server(), run, cancel)).await;
    let instance = session.instance_id().to_owned();
    let ended = session.end().await;
    match (built, ended) {
        (Ok(value), Ok(())) => Ok(value),
        (Ok(_), Err(e)) => Err(JobError::Other(format!(
            "the build ended well, but its cloud instance {instance} was not terminated: {e}. \
             The next sweep asks again"
        ))),
        (Err(e), _) => Err(e),
    }
}

async fn build_run(
    db: &DatabaseConnection,
    server_ctx: &ServerContext,
    run: &Run<'_>,
    cancel: &CancelScope,
) -> JobResult<BuildRunResult> {
    cancel.check()?;
    let log_path = run.log.clone().unwrap_or_default();
    append_log(&run.log, &format!("--- Build {} started ---", run.row.name)).await;

    let version = take_version(db, run.row).await?;
    append_log(&run.log, &format!("Building version {}", version.as_str())).await;

    let (build_dir, commit) = prepare_source(db, run, cancel).await?;
    cancel.check()?;
    append_log(&run.log, &format!("Source ready at {}", build_dir.display())).await;

    let tags: Vec<String> = image_tags(&run.rules, version, commit.as_deref())
        .into_iter()
        .map(|tag| format!("{}:{tag}", run.repository))
        .collect();
    let source_commit = run.spec.include_source_commit_in_build.then(|| commit.clone()).flatten();
    let env_vars: HashMap<String, String> = run
        .spec
        .env
        .as_deref()
        .map_or_default(oxploy_domain::env::parse_stored_env)
        .into_iter()
        .collect();
    let ctx = BuildContext {
        build_type: run.spec.build_type,
        app_name: run.row.name.clone(),
        deployment_id: run.id.to_owned(),
        image_tag: tags[0].clone(),
        image_tags: tags.clone(),
        platforms: run.platforms.clone(),
        build_dir,
        dockerfile: Some("Dockerfile".to_owned()),
        docker_build_stage: run.spec.docker_build_stage.clone(),
        build_args: run.spec.build_args.clone(),
        build_secrets: run.spec.build_secrets.clone(),
        env_vars,
        publish_directory: run.spec.publish_directory.clone(),
        log_path: run.log.clone(),
        registry_auth: run.registry_auth.clone(),
        base_image_registries: Vec::new(),
        docker_context_path: run.spec.docker_context_path.clone(),
        is_static_spa: run.spec.is_static_spa,
        clean_cache: run.spec.clean_cache,
        create_env_file: run.spec.create_env_file,
        railpack_version: run.spec.railpack_version.clone(),
        heroku_version: run.spec.heroku_version.clone(),
        install_command: run.spec.install_command.clone(),
        build_command: run.spec.build_command.clone(),
        start_command: run.spec.start_command.clone(),
        static_image: run.spec.static_image.clone(),
        custom_nginx_configuration: run.spec.custom_nginx_configuration.clone(),
        source_commit,
        inject_build_args_to_dockerfile: run.spec.inject_build_args_to_dockerfile,
        is_debug_enabled: run.spec.is_debug_enabled,
    };
    let platforms = run.platforms.join(", ");
    append_log(
        &run.log,
        &format!(
            "Building {} ({}) as {}",
            run.row.name,
            if platforms.is_empty() { "the build server's platform" } else { &platforms },
            tags.join(", ")
        ),
    )
    .await;

    let output = image_build::dispatch_build(server_ctx.docker(), &ctx, cancel).await?;
    cancel.check()?;

    if ctx.is_multi_platform() {
        append_log(&run.log, "Every tag was pushed as the image was built").await;
    } else if run.registry_auth.is_some() {
        for tag in &tags {
            if tag != &output.image_tag {
                retag(server_ctx.docker(), &output.image_tag, tag, cancel).await?;
            }
            push_image_on_server(server_ctx, tag, run.registry_auth.as_ref(), &log_path, cancel)
                .await?;
        }
    } else {
        for tag in &tags {
            if tag != &output.image_tag {
                retag(server_ctx.docker(), &output.image_tag, tag, cancel).await?;
            }
        }
        append_log(&run.log, "No registry is set: the image stays on the server that built it")
            .await;
    }
    cancel.check()?;

    record_version(db, &run.row.build_id, &version, &tags[0], commit.as_deref()).await?;
    info!(build = %run.row.name, version = %version.as_str(), image = %tags[0], "build run completed");
    append_log(&run.log, &format!("--- Build {} done: {} ---", run.row.name, tags[0])).await;

    Ok(BuildRunResult {
        build_id: run.row.build_id.clone(),
        version: version.as_str(),
        image: tags[0].clone(),
        tags,
        commit,
    })
}

/// What the clone of a Git source needs, in the shape the deploy's clone
/// reads.
fn clone_job(run: &Run<'_>) -> DeployJob {
    DeployJob {
        deployment_id: run.id.to_owned(),
        application_id: run.row.build_id.clone(),
        environment_id: run.row.environment_id.clone(),
        build_type: run.spec.build_type,
        source_type: "git".to_owned(),
        docker_image: None,
        registry_url: None,
        registry_id: None,
        repository: run.spec.repository.clone(),
        owner: None,
        branch: run.spec.branch.clone(),
        build_path: run.spec.build_path.clone(),
        dockerfile: None,
        docker_build_stage: None,
        build_args: None,
        build_secrets: None,
        command: None,
        args: None,
        replicas: 1,
        enable_submodules: run.spec.submodules,
        clean_cache: None,
        git_lfs_enabled: run.spec.lfs,
        git_shallow_clone_enabled: run.spec.shallow_clone,
        git_commit_sha: None,
        app_name: run.row.name.clone(),
        server_id: None,
        network_id: None,
        group_log_path: None,
        internal_port: None,
        is_preview: false,
        preview_deployment_id: None,
        log_path: run.log.clone().unwrap_or_default(),
        ssh_key_path: None,
        git_token: None,
        gitea_url: None,
        data_dir: String::new(),
        rollback_id: None,
        pull_request_head: None,
        is_public_pull_request: false,
        github_id: None,
        github_host: None,
        host_columns: HostColumns::default(),
    }
}

/// Bring the source of the run to a directory, and say which commit it is.
async fn prepare_source(
    db: &DatabaseConnection,
    run: &Run<'_>,
    cancel: &CancelScope,
) -> JobResult<(PathBuf, Option<String>)> {
    match run.spec.source_type {
        BuildSourceType::Dockerfile => {
            let dir =
                prepare_inline_dockerfile(run.id, run.spec.dockerfile_content.as_deref(), cancel)
                    .await?;
            Ok((dir, None))
        }
        BuildSourceType::Git => {
            let ssh_key_path =
                resolve_git_ssh_key(db, run.spec.ssh_key_id.as_deref(), run.id, cancel).await?;
            let prepared = clone_and_prepare(
                db,
                &clone_job(run),
                ssh_key_path.as_deref(),
                &crate::deploy::CloneAccounts::default(),
                cancel,
            )
            .await?;
            Ok((prepared.build_dir, prepared.commit_sha))
        }
    }
}

/// Give the image `from` the tag `to` on the build server.
async fn retag(docker: &DockerClient, from: &str, to: &str, cancel: &CancelScope) -> JobResult<()> {
    let mut command = docker.cli_command();
    command
        .arg("tag")
        .arg(from)
        .arg(to)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let output = cancel.run(&mut command).await?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        warn!(from, to, error = %stderr, "tagging the built image failed");
        return Err(JobError::BuildFailed(format!("tagging {from} as {to} failed: {stderr}")));
    }
    Ok(())
}
