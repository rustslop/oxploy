//! Service dependencies on the deploy path (APP-022, P05.S12).
//!
//! A deploy job carries, under [`crate::queue::CASCADE_KEY`], the services that
//! depend on the one it deploys, in the order they are to be deployed in
//! ([`dependents_of`]). A worker that ends a deploy job well, which for an
//! application is once its new version is healthy, queues the first of them
//! with the rest of the list ([`continue_cascade`]), and so on down the chain.
//! A deploy that fails or is cancelled queues nothing, so the chain stops
//! where the failure is. A preview deploy carries no list.

use oxploy_domain::service_dependency::{DependencyEdge, ServiceRef, dependents_in_order};
use oxploy_domain::transfer::TransferResourceKind;
use oxploy_infra::databases::{Engine, find_database};
use oxploy_infra::db::entities::deployment;
use oxploy_infra::db::entities::enums::{ApplicationStatus, DeploymentStatus, JobActor, JobKind};
use oxploy_infra::db::entities::job;
use oxploy_infra::db::services::core::{
    create_deployment, find_application_by_id, find_compose_by_id, find_dependency_graph,
    find_deployment_by_id, find_deployment_parts, refresh_group_deployment, update_application,
    update_compose,
};
use oxploy_infra::db::services::infra::{
    find_libsql_by_id, find_mariadb_by_id, find_mongo_by_id, find_mysql_by_id, find_postgres_by_id,
    find_redis_by_id,
};
use sea_orm::{DatabaseConnection, EntityTrait, QuerySelect, Set, TransactionTrait};
use tracing::{instrument, warn};

use crate::deploy::append_log;
use crate::job::{ComposeDeployJob, DatabaseDeployJob};
use crate::queue::{Actor, CASCADE_KEY, NewJob};
use crate::{JobError, JobResult};

/// The services to deploy after `trigger`, in order: every service that
/// depends on it, directly or through another dependent, as the edges of its
/// project stand now.
///
/// # Errors
///
/// Returns [`JobError::Database`] if the dependency table cannot be queried, or
/// [`JobError::Domain`] if a stored row names an unknown service kind.
#[instrument(skip_all, fields(service = %trigger))]
pub async fn dependents_of(
    db: &DatabaseConnection,
    trigger: &ServiceRef,
) -> JobResult<Vec<ServiceRef>> {
    let rows =
        find_dependency_graph(db, trigger.service_type.as_str(), &trigger.service_id).await?;
    let mut edges = Vec::with_capacity(rows.len());
    for row in &rows {
        edges.push(DependencyEdge::try_from(row)?);
    }
    Ok(dependents_in_order(&edges, trigger))
}

/// The cascade a job's payload carries, or `None` when it carries none.
fn cascade_of(payload: &serde_json::Value) -> JobResult<Option<Vec<ServiceRef>>> {
    match payload.get(CASCADE_KEY) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(raw) => serde_json::from_value::<Vec<ServiceRef>>(raw.clone())
            .map(Some)
            .map_err(|e| JobError::Other(format!("the job's cascade could not be read: {e}"))),
    }
}

/// For a multi-server application deployment (`parent_deployment_id` is set),
/// claim the right to trigger the cascade only once every sibling server part
/// is `Done`. Returns `false` while other parts are still running, failed, or
/// already handled by a sibling. Single-server deployments always return `true`.
async fn claim_cascade_gate(
    db: &DatabaseConnection,
    deployment_id: Option<&str>,
) -> JobResult<bool> {
    let Some(deployment_id) = deployment_id else {
        return Ok(true);
    };
    let Some(row) = find_deployment_by_id(db, deployment_id).await? else {
        return Ok(true);
    };
    let Some(parent_id) = row.parent_deployment_id else {
        return Ok(true);
    };

    let tx = db.begin().await?;
    let Some(parent) = deployment::Entity::find_by_id(parent_id.clone())
        .lock(sea_orm::sea_query::LockType::Update)
        .one(&tx)
        .await?
    else {
        tx.commit().await?;
        return Ok(false);
    };
    if parent.status != Some(DeploymentStatus::Running) {
        tx.commit().await?;
        return Ok(false);
    }
    let parts = find_deployment_parts(&tx, &parent_id).await?;
    let all_done =
        !parts.is_empty() && parts.iter().all(|p| p.status == Some(DeploymentStatus::Done));
    if !all_done {
        tx.commit().await?;
        return Ok(false);
    }
    refresh_group_deployment(&tx, deployment_id).await?;
    tx.commit().await?;
    Ok(true)
}

/// Queue the next service of the cascade `job` carries, if it carries one.
/// Called once the job ended well; the deploy it queued is logged in the log
/// of the one that led to it.
///
/// # Errors
///
/// Returns [`JobError`] if the cascade payload is malformed or the dependent
/// deploy cannot be enqueued.
#[instrument(skip_all, fields(job_id = %job.id))]
pub async fn continue_cascade(db: &DatabaseConnection, job: &job::Model) -> JobResult<()> {
    let Some(cascade) = cascade_of(&job.payload)? else {
        return Ok(());
    };
    let Some((next, rest)) = cascade.split_first() else {
        return Ok(());
    };
    let deployment_id = payload_text(&job.payload, "deployment_id");
    if !claim_cascade_gate(db, deployment_id).await? {
        return Ok(());
    }
    let data_dir = payload_text(&job.payload, "data_dir")
        .ok_or_else(|| JobError::Other("the job carries no data_dir".to_owned()))?;
    let trigger_log = payload_text(&job.payload, "log_path").map(str::to_owned);

    let queued = queue_dependent(db, data_dir, next, rest, actor_of(job)).await;
    let line = match &queued {
        Ok((dep_id, job_id)) => {
            format!(
                "Queued {next}, which depends on this service: deployment {dep_id}, job {job_id}"
            )
        }
        Err(e) => {
            format!("The deploy of {next}, which depends on this service, was not queued: {e}")
        }
    };
    append_log(&trigger_log, &line).await;
    queued.map(|_| ())
}

fn payload_text<'a>(payload: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    payload.get(key).and_then(serde_json::Value::as_str).filter(|s| !s.is_empty())
}

/// Who started the job, as the row records it, so that the deploy it queues
/// is known by the same actor in the task history.
fn actor_of(job: &job::Model) -> Actor {
    let id = || job.actor_id.clone();
    match job.actor_type {
        Some(JobActor::User) => id().map_or(Actor::System, Actor::User),
        Some(JobActor::ApiKey) => id().map_or(Actor::System, Actor::ApiKey),
        Some(JobActor::DeployToken) => id().map_or(Actor::System, Actor::DeployToken),
        Some(JobActor::Webhook) => id().map_or(Actor::System, Actor::Webhook),
        Some(JobActor::Schedule) => id().map_or(Actor::System, Actor::Schedule),
        Some(JobActor::System) | None => Actor::System,
    }
}

/// Put a deploy of `service` on the queue with the rest of the cascade after
/// it.
///
/// Its deployment row, its status and its job are one transaction, as for a
/// deploy started from the API: a job the queue refuses leaves no deployment
/// row behind (JOB-022). Returns the deployment and the job.
///
/// A compose gets its magic variables first (CMP-039): the file a deploy would
/// deploy is read before the transaction opens, and the scan runs inside it,
/// as `start_compose_deploy` does, so a compose first deployed by a cascade
/// gets its `SERVICE_*` values.
///
/// # Errors
///
/// Returns [`JobError::NotFound`] if the dependent service no longer exists,
/// or [`JobError::Database`] / [`JobError::Other`] if its file cannot be read
/// or enqueueing fails.
#[instrument(skip_all, fields(service = %service))]
pub async fn queue_dependent(
    db: &DatabaseConnection,
    data_dir: &str,
    service: &ServiceRef,
    rest: &[ServiceRef],
    actor: Actor,
) -> JobResult<(String, String)> {
    use TransferResourceKind as Kind;
    match service.service_type {
        Kind::Application => queue_application(db, data_dir, service, rest, actor).await,
        Kind::Compose => queue_compose(db, data_dir, service, rest, actor).await,
        Kind::Postgres
        | Kind::Mysql
        | Kind::Mariadb
        | Kind::Mongo
        | Kind::Redis
        | Kind::Libsql
        | Kind::Keydb
        | Kind::Dragonfly
        | Kind::Clickhouse
        | Kind::Sqlite
        | Kind::Valkey
        | Kind::Postgis
        | Kind::Timescaledb
        | Kind::Rustfs => queue_database(db, data_dir, service, rest, actor).await,
    }
}

fn missing(kind: &str, id: &str) -> JobError {
    JobError::NotFound { resource_type: kind.to_owned(), id: id.to_owned() }
}

fn queued_message(service: &ServiceRef, error: impl std::fmt::Display) -> JobError {
    JobError::Other(format!("the deploy of {service} could not be put on the queue: {error}"))
}

async fn queue_application(
    db: &DatabaseConnection,
    data_dir: &str,
    service: &ServiceRef,
    rest: &[ServiceRef],
    actor: Actor,
) -> JobResult<(String, String)> {
    let app = find_application_by_id(db, &service.service_id)
        .await?
        .ok_or_else(|| missing("application", &service.service_id))?;
    let log_path =
        format!("{}/deployments/{}/log", data_dir.trim_end_matches('/'), app.application_id);
    let mut deploy_job = crate::transfer::build_application_deploy_job(
        db,
        &app,
        String::new(),
        log_path.clone(),
        app.server_id.clone(),
        data_dir.to_owned(),
    )
    .await
    .map_err(|e| queued_message(service, e))?;
    deploy_job.registry_id = app
        .build_registry_id
        .clone()
        .filter(|id| !id.is_empty())
        .or_else(|| app.registry_id.clone());

    let tx = db.begin().await?;
    let deployment = create_deployment(
        &tx,
        format!("deploy-{}", app.app_name),
        log_path,
        Some(app.application_id.clone()),
        None,
    )
    .await?;
    deploy_job.deployment_id.clone_from(&deployment.deployment_id);

    let mut active: oxploy_infra::db::entities::application::ActiveModel = app.clone().into();
    active.application_status = Set(ApplicationStatus::Running);
    update_application(&tx, active).await?;
    // What this deploy supersedes is cancelled before its job is queued, so
    // that the job is not among the ones it cancels (JOB-008).
    crate::cancel::supersede(&tx, &app.application_id, None, app.cancel_superseded)
        .await
        .map_err(|e| queued_message(service, e))?;

    let new_job = NewJob::new(JobKind::Deploy, &deploy_job, deploy_job.server_id.as_deref(), actor)
        .map_err(|e| queued_message(service, e))?
        .with_cascade(rest);
    let queued = match crate::queue::enqueue_in(&tx, new_job).await {
        Ok(queued) => queued,
        Err(e) => {
            tx.rollback().await?;
            return Err(queued_message(service, e));
        }
    };
    tx.commit().await?;
    Ok((deployment.deployment_id, queued.id))
}

async fn queue_compose(
    db: &DatabaseConnection,
    data_dir: &str,
    service: &ServiceRef,
    rest: &[ServiceRef],
    actor: Actor,
) -> JobResult<(String, String)> {
    let compose = find_compose_by_id(db, &service.service_id)
        .await?
        .ok_or_else(|| missing("compose", &service.service_id))?;
    let log_path = format!(
        "{}/deployments/compose-{}/log",
        data_dir.trim_end_matches('/'),
        compose.compose_id
    );
    // Read before the transaction opens: cloning a repository is no work to
    // do under a row lock.
    let source = crate::compose_magic::deployable_compose(db, data_dir, &compose).await?;

    let tx = db.begin().await?;
    let compose =
        &crate::compose_magic::materialize_magic_variables(&tx, db, &service.service_id, &source)
            .await?;
    let deployment = create_deployment(
        &tx,
        format!("compose-deploy-{}", compose.app_name),
        log_path.clone(),
        None,
        Some(compose.compose_id.clone()),
    )
    .await?;
    let mut active: oxploy_infra::db::entities::compose::ActiveModel = compose.clone().into();
    active.compose_status = Set(ApplicationStatus::Running);
    update_compose(&tx, active).await?;

    let job = ComposeDeployJob {
        deployment_id: deployment.deployment_id.clone(),
        compose_id: compose.compose_id.clone(),
        environment_id: compose.environment_id.clone(),
        app_name: compose.app_name.clone(),
        randomize: compose.randomize,
        suffix: compose.suffix.clone(),
        compose_type: format!("{:?}", compose.compose_type).to_lowercase(),
        isolated_deployment: compose.isolated_deployment,
        isolated_deployments_volume: compose.isolated_deployments_volume,
        server_id: compose.server_id.clone(),
        log_path,
        fresh_volumes: false,
        fresh_volumes_confirmed: false,
        data_dir: data_dir.to_owned(),
    };
    let new_job = NewJob::new(JobKind::ComposeDeploy, &job, job.server_id.as_deref(), actor)
        .map_err(|e| queued_message(service, e))?
        .with_cascade(rest);
    let queued = match crate::queue::enqueue_in(&tx, new_job).await {
        Ok(queued) => queued,
        Err(e) => {
            tx.rollback().await?;
            return Err(queued_message(service, e));
        }
    };
    tx.commit().await?;
    Ok((deployment.deployment_id, queued.id))
}

/// A database's `app_name` and `server_id`, by engine.
async fn database_row(
    db: &DatabaseConnection,
    kind: TransferResourceKind,
    id: &str,
) -> JobResult<Option<(String, Option<String>)>> {
    Ok(match kind {
        TransferResourceKind::Postgres => {
            find_postgres_by_id(db, id).await?.map(|row| (row.app_name, row.server_id))
        }
        TransferResourceKind::Mysql => {
            find_mysql_by_id(db, id).await?.map(|row| (row.app_name, row.server_id))
        }
        TransferResourceKind::Mariadb => {
            find_mariadb_by_id(db, id).await?.map(|row| (row.app_name, row.server_id))
        }
        TransferResourceKind::Mongo => {
            find_mongo_by_id(db, id).await?.map(|row| (row.app_name, row.server_id))
        }
        TransferResourceKind::Redis => {
            find_redis_by_id(db, id).await?.map(|row| (row.app_name, row.server_id))
        }
        TransferResourceKind::Libsql => {
            find_libsql_by_id(db, id).await?.map(|row| (row.app_name, row.server_id))
        }
        // The eight engines in `engine_database` (P07.S08, P07.S11).
        _ => {
            let engine =
                Engine::of_transfer_kind(kind).ok_or_else(|| missing(kind.as_str(), id))?;
            find_database(db, engine, id).await?.map(|row| (row.app_name, row.server_id))
        }
    })
}

async fn queue_database(
    db: &DatabaseConnection,
    data_dir: &str,
    service: &ServiceRef,
    rest: &[ServiceRef],
    actor: Actor,
) -> JobResult<(String, String)> {
    let slug = service.service_type.as_str();
    let (app_name, server_id) = database_row(db, service.service_type, &service.service_id)
        .await?
        .ok_or_else(|| missing(slug, &service.service_id))?;
    let log_path =
        format!("{}/deployments/{slug}-{}/log", data_dir.trim_end_matches('/'), service.service_id);
    let database_type = crate::transfer::to_database_deploy_type(service.service_type)
        .ok_or_else(|| queued_message(service, "not a database"))?;

    let tx = db.begin().await?;
    let deployment =
        create_deployment(&tx, format!("{slug}-deploy-{app_name}"), log_path.clone(), None, None)
            .await?;
    let job = DatabaseDeployJob {
        deployment_id: deployment.deployment_id.clone(),
        database_type,
        database_id: service.service_id.clone(),
        server_id: server_id.clone(),
        data_dir: data_dir.to_owned(),
        log_path,
        upgrade_to: None,
    };
    let new_job = NewJob::new(JobKind::DatabaseDeploy, &job, job.server_id.as_deref(), actor)
        .map_err(|e| queued_message(service, e))?
        .with_cascade(rest);
    let queued = match crate::queue::enqueue_in(&tx, new_job).await {
        Ok(queued) => queued,
        Err(e) => {
            tx.rollback().await?;
            return Err(queued_message(service, e));
        }
    };
    tx.commit().await?;
    Ok((deployment.deployment_id, queued.id))
}

/// What [`continue_cascade`] could not do, for the worker that calls it: the
/// deploy that led to it is done and healthy, so its job still ends well, and
/// the failure is in the log and the server log instead.
pub fn report_cascade_failure(job: &job::Model, error: &JobError) {
    warn!(job_id = %job.id, error = %error, "the dependency cascade of a deploy could not continue");
}
