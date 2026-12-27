//! Live status reconciliation (RUN-032, RUN-033, RUN-038, P04.S08, P04.S10).
//!
//! Maps to: coolify/app/Actions/Docker/GetContainersStatus.php,
//!           coolify/app/Services/RestartCountTracker.php
//!
//! Every [`POLL_INTERVAL`] the scheduler runs [`Reconciler::run_pass`]. The
//! pass reads every application, compose, database and preview deployment
//! once, the engines whose rows are in `engine_database` included (P07.S08),
//! groups them by the server they run on, and polls only the servers
//! that have something. On a server it asks Docker what became of each
//! resource's containers or Swarm tasks and, when that means something else
//! than the status the row stores ([`is_status_change`]), writes the new
//! status and tells the channels.
//!
//! A resource with a deployment in progress is left alone: its status is the
//! deployment's to write. One whose containers are paused keeps `paused`
//! (RUN-036): a paused container neither runs nor exits, so the poll leaves
//! its status alone until something unpauses or replaces it.
//!
//! A preview deployment is polled like an application (RUN-038): by the
//! `com.oxploy.app-name` label of its containers, which carries the preview's
//! `app_name`, or by the Swarm service named after it, on the server of the
//! application it belongs to. Its deployment is in progress while a deploy
//! job names it, since its deployment row names the application only.
//!
//! Restart limit: each resource's restarts are counted in `resource_status`.
//! Once they reach `max_restart_count`, the poller stops the resource for
//! good (the restart policy is taken off its containers, or its Swarm
//! service is scaled to zero), writes `exited`, and tells the channels once.
//! A later poll that still finds it running stops it again without a
//! notification. The count starts again with a new generation of containers
//! or service version, so a deploy or a start is never stopped for the
//! restarts of the one before.

use std::collections::{HashMap, HashSet, hash_map::Entry};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bollard::models::{
    ContainerStateStatusEnum, ContainerSummary, ContainerUpdateBody, HealthStatusEnum,
    RestartPolicy, RestartPolicyNameEnum, Task, TaskState,
};
use bollard::query_parameters::ListContainersOptionsBuilder;
use oxploy_domain::RuntimeTarget;
use oxploy_domain::status::{
    ContainerObservation, LiveStatus, aggregate_containers, aggregate_service, is_status_change,
};
use oxploy_infra::databases::Engine;
use oxploy_infra::db::entities::enums::{
    ApplicationStatus, ComposeType, DeploymentStatus, JobKind, ServerStatus,
};
use oxploy_infra::db::entities::resource_status;
use oxploy_infra::db::entities::{
    application, compose, deployment, engine_database, libsql, mariadb, mongo, mysql, postgres,
    preview_deployment, redis, server,
};
use oxploy_infra::db::services::core::find_application_servers;
use oxploy_infra::docker::{DockerClient, swarm_service_name};
use oxploy_infra::error::InfraError;
use oxploy_infra::server::ServerContext;
use oxploy_notifications::fanout::StatusChange;
use oxploy_notifications::{NotificationEvent, Severity};
use sea_orm::entity::prelude::TimeDateTimeWithTimeZone;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, DatabaseConnection, EntityTrait, FromQueryResult,
    JoinType, QueryFilter, QuerySelect, RelationTrait, Set, TransactionTrait,
};
use tokio::sync::Mutex;
use tracing::{debug, info, instrument, warn};

use crate::queue::{self, IN_QUEUE, JobFilter, PreviewScope};
use crate::{JobResult, notify_event};

/// How often the servers are polled.
pub const POLL_INTERVAL: Duration = Duration::from_secs(30);

/// How long one server gets in a pass. A server that does not answer is
/// left to the next pass, and does not hold up the others.
const SERVER_TIMEOUT: Duration = Duration::from_secs(60);

/// The kinds of resource whose status is polled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    /// An application.
    Application,
    /// A compose stack.
    Compose,
    /// A managed PostgreSQL.
    Postgres,
    /// A managed MySQL.
    Mysql,
    /// A managed MariaDB.
    Mariadb,
    /// A managed MongoDB.
    Mongo,
    /// A managed Redis.
    Redis,
    /// A managed LibSQL.
    Libsql,
    /// A managed database whose row is in `engine_database`, which are KeyDB, Dragonfly,
    /// ClickHouse and SQLite (P07.S08) and the engines P07.S06 added to that table.
    EngineDatabase(Engine),
    /// A preview deployment (RUN-038).
    PreviewDeployment,
}

impl ResourceKind {
    /// The name the `resource_status` key and a notification's fields carry.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Compose => "compose",
            Self::Postgres => "postgres",
            Self::Mysql => "mysql",
            Self::Mariadb => "mariadb",
            Self::Mongo => "mongo",
            Self::Redis => "redis",
            Self::Libsql => "libsql",
            Self::EngineDatabase(engine) => engine.slug(),
            Self::PreviewDeployment => "preview_deployment",
        }
    }

    /// What a notification calls it.
    const fn label(self) -> &'static str {
        match self {
            Self::Application => "Application",
            Self::Compose => "Compose",
            Self::Postgres => "PostgreSQL",
            Self::Mysql => "MySQL",
            Self::Mariadb => "MariaDB",
            Self::Mongo => "MongoDB",
            Self::Redis => "Redis",
            Self::Libsql => "LibSQL",
            Self::EngineDatabase(engine) => engine.label(),
            Self::PreviewDeployment => "Preview deployment",
        }
    }

    /// Whether the resource is polled as one Swarm service, or as the
    /// containers that carry its `app_name` label.
    const fn is_polled_like_an_application(self) -> bool {
        matches!(self, Self::Application | Self::PreviewDeployment)
    }
}

/// One resource as a pass loads it.
#[derive(Debug, Clone)]
struct Resource {
    kind: ResourceKind,
    id: String,
    name: String,
    status: ApplicationStatus,
    /// The `app_name`: the label value of its Standalone containers, and what
    /// its Swarm service is named after.
    app_name: String,
    compose_type: Option<ComposeType>,
}

/// The columns a pass reads of a resource table.
#[derive(Debug, FromQueryResult)]
struct Row {
    id: String,
    name: String,
    app_name: String,
    status: ApplicationStatus,
    server_id: Option<String>,
    /// Only a compose row has this column.
    compose_type: Option<ComposeType>,
    /// Only a row of `engine_database` has this column: the engine's slug.
    engine: Option<String>,
}

/// A resource id, which may be absent on a deployment row.
#[derive(Debug, FromQueryResult)]
struct IdRow {
    id: Option<String>,
}

/// A server and whether it is active.
#[derive(Debug, FromQueryResult)]
struct ServerRow {
    id: String,
    active: bool,
}

/// A container the poller saw, on the server `server_id`.
#[derive(Debug, Clone)]
struct SeenContainer {
    server_id: Option<String>,
    id: String,
    observation: ContainerObservation,
    /// Docker's own count of the container's restarts.
    restart_count: i64,
}

/// A Swarm service the poller saw, on the server `server_id`.
#[derive(Debug, Clone)]
struct SeenService {
    server_id: Option<String>,
    name: String,
    /// The tasks of the service that run, and those it wants.
    running: usize,
    desired: usize,
    /// The service's version index: what tells one generation of tasks from
    /// the next.
    versions: Vec<String>,
    /// The ids of the service's tasks that failed, of which Swarm keeps a
    /// short history.
    failed: HashSet<String>,
    /// Whether the service is settled failed: nothing runs, nothing is on
    /// its way, and the restart policy is `none`, so Swarm will not replace
    /// the failed tasks (P04.S08).
    settled_failed: bool,
}

/// Everything the poller saw of one resource.
#[derive(Debug, Default)]
struct Seen {
    containers: Vec<SeenContainer>,
    services: Vec<SeenService>,
}

impl Seen {
    /// The resource's live status.
    fn status(&self) -> LiveStatus {
        if !self.services.is_empty() {
            let running = self.services.iter().map(|s| s.running).sum();
            let desired = self.services.iter().map(|s| s.desired).sum();
            // A service whose tasks failed under a `none` restart policy
            // is settled, not restarting: Swarm will not replace them, so
            // counting it restarting would report that forever (P04.S08).
            if running == 0 && desired > 0 && self.services.iter().all(|s| s.settled_failed) {
                return LiveStatus::Exited;
            }
            return aggregate_service(running, desired);
        }
        aggregate_containers(&self.containers.iter().map(|c| c.observation).collect::<Vec<_>>())
    }

    /// What tells one generation of the resource's containers or tasks from
    /// the next.
    fn generation(&self) -> String {
        let mut parts: Vec<String> = self
            .services
            .iter()
            .flat_map(|s| s.versions.iter().cloned())
            .chain(self.containers.iter().map(|c| c.id.clone()))
            .collect();
        parts.sort();
        parts.join(",")
    }

    /// Whether anything of it still runs.
    fn anything_alive(&self) -> bool {
        self.containers.iter().any(|c| c.observation != ContainerObservation::Exited)
            || self.services.iter().any(|s| s.running > 0)
    }
}

/// The restart tracking of one resource as this pass leaves it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tracking {
    restart_count: i32,
    restart_limit_reached: bool,
    last_restart_at: Option<TimeDateTimeWithTimeZone>,
    generation: String,
}

/// The failed tasks the pass before already counted, per Swarm service: the
/// key is the server the service is on and the service's name.
type SeenFailures = HashMap<(Option<String>, String), HashSet<String>>;

/// What the poller keeps in memory between two passes.
#[derive(Debug, Default)]
pub struct Reconciler {
    /// Set while a pass runs, so that passes never pile up on a slow server.
    running: AtomicBool,
    /// Per Swarm service, the failed tasks the pass before already counted.
    seen_failures: Mutex<SeenFailures>,
}

impl Reconciler {
    /// A poller with nothing remembered yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Poll every server that has resources, and bring their statuses up to
    /// date.
    #[instrument(skip_all)]
    pub async fn run_pass(&self, db: &DatabaseConnection) {
        if self.running.swap(true, Ordering::SeqCst) {
            debug!("status poll: the pass before has not finished, skipping");
            return;
        }
        let _guard = ReleaseOnDrop(&self.running);

        let resources = match load_resources(db).await {
            Ok(r) => r,
            Err(e) => {
                warn!(error = %e, "status poll: the resources could not be read");
                return;
            }
        };
        let busy = Busy::load(db).await;
        let max_restart = max_restart_count(db).await;

        for (server_id, resources) in resources {
            let server = server_id.as_deref();
            if busy.server(server) {
                continue;
            }
            let pass = reconcile_server(self, db, server, resources, &busy, max_restart);
            if tokio::time::timeout(SERVER_TIMEOUT, pass).await.is_err() {
                warn!(server = ?server, "status poll: the server did not answer in time");
            }
        }
    }

    /// Forget the failed tasks counted for the Swarm service `name`: the
    /// resource is mid-deployment, and the tasks its deploy fails must not
    /// count as restarts.
    async fn forget_service(&self, name: &str) {
        self.seen_failures.lock().await.retain(|(_, service), _| service != name);
    }

    /// The failed tasks of the services in `seen` that no pass counted yet.
    /// The first pass that sees a service counts nothing: it cannot tell its
    /// old failures from new ones.
    async fn new_failures(&self, seen: &Seen) -> usize {
        let mut seen_before = self.seen_failures.lock().await;
        seen.services
            .iter()
            .map(|service| {
                let key = (service.server_id.clone(), service.name.clone());
                match seen_before.entry(key) {
                    Entry::Occupied(mut previous) => {
                        let fresh = service.failed.difference(previous.get()).count();
                        previous.insert(service.failed.clone());
                        fresh
                    }
                    Entry::Vacant(vacant) => {
                        vacant.insert(service.failed.clone());
                        0
                    }
                }
            })
            .sum()
    }
}

/// Puts the flag back when the pass ends, however it ends.
struct ReleaseOnDrop<'a>(&'a AtomicBool);

impl Drop for ReleaseOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// The resources that must not be touched this pass.
struct Busy {
    applications: HashSet<String>,
    composes: HashSet<String>,
    previews: HashSet<String>,
    /// The remote servers that are not active or no longer exist.
    servers: HashSet<String>,
}

impl Busy {
    /// Applications and composes with a deployment in progress, the previews
    /// whose deploy job is in the queue, and the remote servers that are not
    /// active. A read that fails counts nothing as busy: a status written a
    /// moment early is better than a poll that updates nothing.
    async fn load(db: &DatabaseConnection) -> Self {
        let running = deployment::Column::Status.eq(DeploymentStatus::Running);
        // A preview's deployment names the application it belongs to as well,
        // and says so (`isPreviewDeployment`, PRV-012): it is the preview's
        // deploy, not the application's.
        let applications = deployment::Entity::find()
            .select_only()
            .column_as(deployment::Column::ApplicationId, "id")
            .filter(deployment::Column::ApplicationId.is_not_null())
            .filter(running.clone())
            .filter(
                Condition::any()
                    .add(deployment::Column::IsPreviewDeployment.is_null())
                    .add(deployment::Column::IsPreviewDeployment.ne(true)),
            )
            .into_model::<IdRow>()
            .all(db)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|row| row.id)
            .collect();
        let composes = deployment::Entity::find()
            .select_only()
            .column_as(deployment::Column::ComposeId, "id")
            .filter(deployment::Column::ComposeId.is_not_null())
            .filter(running)
            .into_model::<IdRow>()
            .all(db)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter_map(|row| row.id)
            .collect();
        // A preview's row does not say that a deploy of it is queued, so the
        // jobs say which previews are being deployed: a deploy job in the
        // queue whose payload names one, scoped as `cancel::supersede` scopes
        // a preview's deployments.
        let previews = queue::list_jobs(
            db,
            JobFilter {
                kinds: &[JobKind::Deploy],
                statuses: &IN_QUEUE,
                preview: PreviewScope::Any,
                ..Default::default()
            },
        )
        .await
        .unwrap_or_default()
        .into_iter()
        .filter_map(|job| {
            job.payload
                .get("preview_deployment_id")?
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
        .collect();
        let servers = server::Entity::find()
            .select_only()
            .column_as(server::Column::ServerId, "id")
            .column_as(server::Column::ServerStatus.eq(ServerStatus::Active), "active")
            .into_model::<ServerRow>()
            .all(db)
            .await
            .unwrap_or_default()
            .into_iter()
            .filter(|row| !row.active)
            .map(|row| row.id)
            .collect();
        Self { applications, composes, previews, servers }
    }

    fn resource(&self, resource: &Resource) -> bool {
        match resource.kind {
            ResourceKind::Application => self.applications.contains(&resource.id),
            ResourceKind::Compose => self.composes.contains(&resource.id),
            ResourceKind::PreviewDeployment => self.previews.contains(&resource.id),
            // A database is `running` from the moment its deploy starts until
            // it ends, and nothing else writes that status.
            _ => resource.status == ApplicationStatus::Running,
        }
    }

    /// The local server is always polled; a remote one only while it is
    /// active and still exists.
    fn server(&self, server_id: Option<&str>) -> bool {
        server_id.is_some_and(|id| self.servers.contains(id))
    }
}

/// Every application, compose, database and preview deployment, by the server
/// it runs on (`None` is the server Oxploy itself runs on).
async fn load_resources(
    db: &DatabaseConnection,
) -> JobResult<HashMap<Option<String>, Vec<Resource>>> {
    let mut by_server: HashMap<Option<String>, Vec<Resource>> = HashMap::new();

    // A preview has no server of its own: it runs where the application it
    // belongs to does, and is found by its `app_name`, which is its name to
    // a notification.
    let previews: Vec<Row> = preview_deployment::Entity::find()
        .select_only()
        .column_as(preview_deployment::Column::PreviewDeploymentId, "id")
        .column_as(preview_deployment::Column::AppName, "name")
        .column_as(preview_deployment::Column::AppName, "app_name")
        .column_as(preview_deployment::Column::PreviewStatus, "status")
        .column_as(application::Column::ServerId, "server_id")
        .join(JoinType::LeftJoin, preview_deployment::Relation::Application.def())
        .into_model::<Row>()
        .all(db)
        .await?;
    for row in previews {
        push(&mut by_server, row, ResourceKind::PreviewDeployment);
    }

    // Compose rows carry their type, which says whether a stack is polled
    // as services or as containers.
    let composes: Vec<Row> = compose::Entity::find()
        .select_only()
        .columns([compose::Column::Name, compose::Column::AppName])
        .column_as(compose::Column::ComposeId, "id")
        .column_as(compose::Column::ComposeStatus, "status")
        .column_as(compose::Column::ServerId, "server_id")
        .column_as(compose::Column::ComposeType, "compose_type")
        .into_model::<Row>()
        .all(db)
        .await?;
    for row in composes {
        push(&mut by_server, row, ResourceKind::Compose);
    }

    macro_rules! load {
        ($entity:ident, $id:ident, $status:ident, $kind:ident) => {{
            let rows: Vec<Row> = $entity::Entity::find()
                .select_only()
                .columns([$entity::Column::Name, $entity::Column::AppName])
                .column_as($entity::Column::$id, "id")
                .column_as($entity::Column::$status, "status")
                .column_as($entity::Column::ServerId, "server_id")
                .into_model::<Row>()
                .all(db)
                .await?;
            for row in rows {
                push(&mut by_server, row, ResourceKind::$kind);
            }
        }};
    }
    load!(application, ApplicationId, ApplicationStatus, Application);
    load!(postgres, PostgresId, ApplicationStatus, Postgres);
    load!(mysql, MysqlId, ApplicationStatus, Mysql);
    load!(mariadb, MariadbId, ApplicationStatus, Mariadb);
    load!(mongo, MongoId, ApplicationStatus, Mongo);
    load!(redis, RedisId, ApplicationStatus, Redis);
    load!(libsql, LibsqlId, ApplicationStatus, Libsql);

    // One table for several engines, so the kind comes from each row.
    let shared: Vec<Row> = engine_database::Entity::find()
        .select_only()
        .columns([engine_database::Column::Name, engine_database::Column::AppName])
        .column_as(engine_database::Column::EngineDatabaseId, "id")
        .column_as(engine_database::Column::ApplicationStatus, "status")
        .column_as(engine_database::Column::ServerId, "server_id")
        .column_as(engine_database::Column::Engine, "engine")
        .into_model::<Row>()
        .all(db)
        .await?;
    for row in shared {
        if let Some(engine) = row.engine.as_deref().and_then(Engine::parse) {
            push(&mut by_server, row, ResourceKind::EngineDatabase(engine));
        } else {
            warn!(
                engine = ?row.engine,
                database_id = %row.id,
                "status poll: a row of engine_database names no engine this build knows; skipped"
            );
        }
    }
    Ok(by_server)
}

/// File one resource under the server it runs on.
fn push(by_server: &mut HashMap<Option<String>, Vec<Resource>>, row: Row, kind: ResourceKind) {
    by_server.entry(row.server_id).or_default().push(Resource {
        kind,
        id: row.id,
        name: row.name,
        status: row.status,
        app_name: row.app_name,
        compose_type: row.compose_type,
    });
}

/// `web_server_settings.max_restart_count`, the default when there is no row.
async fn max_restart_count(db: &DatabaseConnection) -> i32 {
    oxploy_infra::db::services::core::find_web_server_settings(db, "default")
        .await
        .ok()
        .flatten()
        .map_or(oxploy_domain::status::DEFAULT_MAX_RESTART_COUNT, |s| s.max_restart_count)
}

/// Poll every resource on one server.
async fn reconcile_server(
    poller: &Reconciler,
    db: &DatabaseConnection,
    server_id: Option<&str>,
    resources: Vec<Resource>,
    busy: &Busy,
    max_restart: i32,
) {
    let ctx = match ServerContext::resolve(db, server_id).await {
        Ok(ctx) => ctx,
        Err(e) => {
            warn!(server = ?server_id, error = %e, "status poll: the server could not be reached");
            return;
        }
    };
    let mut changed = 0usize;
    for resource in &resources {
        if busy.resource(resource) {
            if resource.kind.is_polled_like_an_application() {
                poller.forget_service(&swarm_service_name(&resource.app_name)).await;
            }
            continue;
        }
        match reconcile_resource(poller, db, &ctx, resource, max_restart).await {
            Ok(true) => changed += 1,
            Ok(false) => {}
            Err(e) => {
                warn!(
                    resource_type = resource.kind.as_str(),
                    resource_id = %resource.id,
                    error = %e,
                    "status poll: the resource could not be polled"
                );
            }
        }
    }
    if changed > 0 {
        info!(server = ?server_id, changed, "status poll updated statuses");
    }
}

/// Bring one resource's status up to date. `true` when its status changed.
#[instrument(skip_all, fields(resource_type = resource.kind.as_str(), resource_id = %resource.id))]
async fn reconcile_resource(
    poller: &Reconciler,
    db: &DatabaseConnection,
    ctx: &ServerContext,
    resource: &Resource,
    max_restart: i32,
) -> JobResult<bool> {
    let mut seen = Seen::default();
    observe_on(ctx, resource, &mut seen).await?;
    // An application deployed to several servers runs on each of them
    // (RUN-025), and its status is the sum of what runs there.
    if resource.kind == ResourceKind::Application {
        for extra in find_application_servers(db, &resource.id).await? {
            if Some(extra.server_id.as_str()) == ctx.server_id() {
                continue;
            }
            match ServerContext::resolve(db, Some(&extra.server_id)).await {
                Ok(extra_ctx) => observe_on(&extra_ctx, resource, &mut seen).await?,
                Err(e) => {
                    warn!(server = %extra.server_id, error = %e, "status poll: server skipped");
                }
            }
        }
    }
    let observed = seen.status();

    let key = (resource.kind.as_str().to_owned(), resource.id.clone());
    let previous = resource_status::Entity::find_by_id(key).one(db).await?;
    let new_failures = poller.new_failures(&seen).await;
    let mut tracking = next_tracking(previous.as_ref(), &seen, new_failures, observed);

    let limit_reached = max_restart > 0 && tracking.restart_count >= max_restart;
    let mut status = None;
    let mut stop = false;
    let mut notify_limit = false;
    let mut notify_status = false;
    if limit_reached {
        if tracking.restart_limit_reached {
            // Told of once already. Stop it again while something still
            // runs: an earlier stop can fail or come too late.
            stop = seen.anything_alive();
        } else {
            tracking.restart_limit_reached = true;
            stop = true;
            notify_limit = true;
            warn!(
                resource_type = resource.kind.as_str(),
                resource_id = %resource.id,
                restart_count = tracking.restart_count,
                max_restart_count = max_restart,
                "status poll: restart limit reached, stopping the resource and notifying"
            );
        }
        if stop {
            status = Some(ApplicationStatus::Exited);
        }
    } else if let Some(change) = status_change(resource, observed) {
        status = Some(change);
        notify_status = true;
    }

    let tracking_changed = previous.as_ref().is_none_or(|p| !same_tracking(p, &tracking));
    if status.is_some() || tracking_changed {
        let tx = db.begin().await?;
        if let Some(status) = status {
            let unchanged_since_read =
                write_status(&tx, resource.kind, &resource.id, resource.status, status).await?;
            if !unchanged_since_read {
                return Ok(false);
            }
        }
        save_tracking(&tx, previous.as_ref(), resource.kind, &resource.id, &tracking).await?;
        tx.commit().await?;
    }

    if stop {
        stop_resource(db, &seen).await;
    }
    if notify_limit {
        notify_limit_reached(db, resource, &tracking, max_restart).await;
    } else if notify_status && let Some(status) = status {
        notify_status_change(db, resource, observed, status).await;
    }
    Ok(status.is_some())
}

/// What becomes of the resource's restart tracking after this poll.
fn next_tracking(
    previous: Option<&resource_status::Model>,
    seen: &Seen,
    new_failures: usize,
    observed: LiveStatus,
) -> Tracking {
    let generation = seen.generation();
    let mut tracking = Tracking {
        restart_count: 0,
        restart_limit_reached: false,
        last_restart_at: None,
        generation: generation.clone(),
    };
    if let Some(previous) = previous
        && previous.generation.as_deref() == Some(generation.as_str())
    {
        tracking.restart_count = previous.restart_count;
        tracking.restart_limit_reached = previous.restart_limit_reached;
        tracking.last_restart_at = previous.last_restart_at;
    }
    // Stopped by the limit and running all the same: it was deployed or
    // started again, and starts over.
    if observed == LiveStatus::Running && tracking.restart_limit_reached {
        return Tracking {
            restart_count: 0,
            restart_limit_reached: false,
            last_restart_at: None,
            generation,
        };
    }
    let now = TimeDateTimeWithTimeZone::now_utc();
    if seen.services.is_empty() {
        // Plain containers: Docker counts each one's restarts, and starts
        // over when it makes a new container.
        let docker_count = seen.containers.iter().map(|c| c.restart_count).max().unwrap_or(0);
        if docker_count > i64::from(tracking.restart_count) {
            tracking.restart_count = i32::try_from(docker_count).unwrap_or(i32::MAX);
            tracking.last_restart_at = Some(now);
        }
    } else if new_failures > 0 {
        tracking.restart_count =
            tracking.restart_count.saturating_add(i32::try_from(new_failures).unwrap_or(i32::MAX));
        tracking.last_restart_at = Some(now);
    }
    tracking
}

fn same_tracking(previous: &resource_status::Model, tracking: &Tracking) -> bool {
    previous.restart_count == tracking.restart_count
        && previous.restart_limit_reached == tracking.restart_limit_reached
        && previous.last_restart_at == tracking.last_restart_at
        && previous.generation.as_deref() == Some(tracking.generation.as_str())
}

/// Keep the tracking in `resource_status`, or drop the row when there is
/// nothing left to remember.
async fn save_tracking(
    tx: &sea_orm::DatabaseTransaction,
    previous: Option<&resource_status::Model>,
    kind: ResourceKind,
    id: &str,
    tracking: &Tracking,
) -> JobResult<()> {
    let empty = tracking.restart_count == 0
        && !tracking.restart_limit_reached
        && tracking.last_restart_at.is_none();
    if empty {
        if let Some(previous) = previous {
            resource_status::Entity::delete_by_id((
                previous.resource_type.clone(),
                previous.resource_id.clone(),
            ))
            .exec(tx)
            .await?;
        }
        return Ok(());
    }
    let active = resource_status::ActiveModel {
        resource_type: sea_orm::Set(kind.as_str().to_owned()),
        resource_id: sea_orm::Set(id.to_owned()),
        restart_count: sea_orm::Set(tracking.restart_count),
        restart_limit_reached: sea_orm::Set(tracking.restart_limit_reached),
        last_restart_at: sea_orm::Set(tracking.last_restart_at),
        generation: sea_orm::Set(Some(tracking.generation.clone())),
    };
    if previous.is_some() {
        active.update(tx).await?;
    } else {
        active.insert(tx).await?;
    }
    Ok(())
}

/// The status to write when the poll found a change, or `None`.
fn status_change(resource: &Resource, observed: LiveStatus) -> Option<ApplicationStatus> {
    if !is_status_change(to_domain(resource.status), observed) {
        return None;
    }
    Some(match observed {
        // A database is `running` while it deploys; `done` is what its start
        // writes, and what keeps it polled.
        LiveStatus::Running
            if !matches!(
                resource.kind,
                ResourceKind::Application | ResourceKind::Compose | ResourceKind::PreviewDeployment
            ) =>
        {
            ApplicationStatus::Done
        }
        LiveStatus::Running => ApplicationStatus::Running,
        LiveStatus::Degraded => ApplicationStatus::Degraded,
        LiveStatus::Exited => ApplicationStatus::Exited,
        LiveStatus::Restarting => ApplicationStatus::Restarting,
        LiveStatus::Paused => ApplicationStatus::Paused,
    })
}

fn to_domain(status: ApplicationStatus) -> oxploy_domain::types::ApplicationStatus {
    use oxploy_domain::types::ApplicationStatus as Domain;
    match status {
        ApplicationStatus::Idle => Domain::Idle,
        ApplicationStatus::Running => Domain::Running,
        ApplicationStatus::Done => Domain::Done,
        ApplicationStatus::Error => Domain::Error,
        ApplicationStatus::Degraded => Domain::Degraded,
        ApplicationStatus::Exited => Domain::Exited,
        ApplicationStatus::Restarting => Domain::Restarting,
        ApplicationStatus::Paused => Domain::Paused,
    }
}

/// The name the status column stores.
const fn status_name(status: ApplicationStatus) -> &'static str {
    match status {
        ApplicationStatus::Idle => "idle",
        ApplicationStatus::Running => "running",
        ApplicationStatus::Done => "done",
        ApplicationStatus::Error => "error",
        ApplicationStatus::Degraded => "degraded",
        ApplicationStatus::Exited => "exited",
        ApplicationStatus::Restarting => "restarting",
        ApplicationStatus::Paused => "paused",
    }
}

/// Write `status` to the resource's own status column.
async fn write_status(
    tx: &sea_orm::DatabaseTransaction,
    kind: ResourceKind,
    id: &str,
    read: ApplicationStatus,
    status: ApplicationStatus,
) -> JobResult<bool> {
    // `.set` binds the enum as its Postgres type; a bare `Expr::value` binds
    // text and Postgres refuses it in an enum column (the E2E log showed
    // `column "application_status" is of type application_status but
    // expression is of type text`).
    macro_rules! set {
        ($entity:ident, $pk:ident, $field:ident, $column:ident) => {
            $entity::Entity::update_many()
                .set($entity::ActiveModel { $field: Set(status), ..Default::default() })
                .filter($entity::Column::$pk.eq(id))
                .filter($entity::Column::$column.eq(read))
                .exec(tx)
                .await?
                .rows_affected
        };
    }
    let written = match kind {
        ResourceKind::Application => {
            set!(application, ApplicationId, application_status, ApplicationStatus)
        }
        ResourceKind::Compose => {
            set!(compose, ComposeId, compose_status, ComposeStatus)
        }
        ResourceKind::Postgres => {
            set!(postgres, PostgresId, application_status, ApplicationStatus)
        }
        ResourceKind::Mysql => {
            set!(mysql, MysqlId, application_status, ApplicationStatus)
        }
        ResourceKind::Mariadb => {
            set!(mariadb, MariadbId, application_status, ApplicationStatus)
        }
        ResourceKind::Mongo => {
            set!(mongo, MongoId, application_status, ApplicationStatus)
        }
        ResourceKind::Redis => {
            set!(redis, RedisId, application_status, ApplicationStatus)
        }
        ResourceKind::Libsql => {
            set!(libsql, LibsqlId, application_status, ApplicationStatus)
        }
        ResourceKind::EngineDatabase(_) => {
            set!(engine_database, EngineDatabaseId, application_status, ApplicationStatus)
        }
        ResourceKind::PreviewDeployment => {
            set!(preview_deployment, PreviewDeploymentId, preview_status, PreviewStatus)
        }
    };
    Ok(written > 0)
}

/// Look at one resource on the server `ctx` reaches.
async fn observe_on(ctx: &ServerContext, resource: &Resource, seen: &mut Seen) -> JobResult<()> {
    let docker = ctx.docker();
    let server_id = ctx.server_id().map(str::to_owned);
    let stack = resource.compose_type == Some(ComposeType::Stack);
    match (resource.kind, ctx.runtime_target()) {
        // A preview's service is named after its `app_name`, as an
        // application's is (RUN-038).
        (kind, RuntimeTarget::Swarm) if kind.is_polled_like_an_application() => {
            let name = swarm_service_name(&resource.app_name);
            if let Some(service) = observe_service(docker, &name).await? {
                seen.services.push(SeenService {
                    server_id,
                    name,
                    running: service.running,
                    desired: service.desired,
                    versions: service.versions,
                    failed: service.failed,
                    settled_failed: service.settled_failed,
                });
            }
        }
        (ResourceKind::Compose, RuntimeTarget::Swarm) if stack => {
            // A stack is a set of services, which may run on any node.
            let mut filters = HashMap::new();
            filters.insert(
                "label".to_owned(),
                vec![format!("com.docker.stack.namespace={}", resource.app_name)],
            );
            for service in docker.list_services(Some(filters)).await? {
                let Some(name) = service.spec.and_then(|spec| spec.name) else {
                    continue;
                };
                if let Some(service) = observe_service(docker, &name).await? {
                    seen.services.push(SeenService {
                        server_id: server_id.clone(),
                        name,
                        running: service.running,
                        desired: service.desired,
                        versions: service.versions,
                        failed: service.failed,
                        settled_failed: service.settled_failed,
                    });
                }
            }
        }
        _ => {
            for summary in list_labeled(docker, &container_label(resource)).await? {
                if let Some(container) =
                    seen_container(server_id.as_deref(), docker, &summary).await?
                {
                    seen.containers.push(container);
                }
            }
        }
    }
    Ok(())
}

/// The label filter that finds a resource's plain containers.
fn container_label(resource: &Resource) -> String {
    match resource.kind {
        kind if kind.is_polled_like_an_application() => {
            format!("com.oxploy.app-name={}", resource.app_name)
        }
        ResourceKind::Compose => format!("com.docker.compose.project={}", resource.app_name),
        _ => format!("com.oxploy.serviceId={}", resource.id),
    }
}

async fn list_labeled(docker: &DockerClient, label: &str) -> JobResult<Vec<ContainerSummary>> {
    let mut filters = HashMap::new();
    filters.insert("label".to_owned(), vec![label.to_owned()]);
    let options = ListContainersOptionsBuilder::default().all(true).filters(&filters).build();
    let containers =
        docker.bollard().list_containers(Some(options)).await.map_err(InfraError::Docker)?;
    Ok(containers)
}

/// One container as the poller sees it, or `None` when it is already gone or
/// is a compose one-off, which is not part of the resource.
async fn seen_container(
    server_id: Option<&str>,
    docker: &DockerClient,
    summary: &ContainerSummary,
) -> JobResult<Option<SeenContainer>> {
    let Some(id) = summary.id.as_deref() else {
        return Ok(None);
    };
    let oneoff = summary
        .labels
        .as_ref()
        .is_some_and(|labels| labels.get("com.docker.compose.oneoff").is_some_and(|v| v == "True"));
    if oneoff {
        return Ok(None);
    }
    let info = docker.inspect_container(id).await?;
    let Some(state) = info.state else {
        return Ok(None);
    };
    let observation = match state.status {
        Some(ContainerStateStatusEnum::RUNNING) => ContainerObservation::Running {
            healthy: !matches!(
                state.health.as_ref().and_then(|h| h.status),
                Some(HealthStatusEnum::UNHEALTHY)
            ),
        },
        Some(ContainerStateStatusEnum::RESTARTING) => ContainerObservation::Restarting,
        Some(ContainerStateStatusEnum::EXITED) => ContainerObservation::Exited,
        Some(ContainerStateStatusEnum::PAUSED) => ContainerObservation::Paused,
        // `created`, `removing` and `dead`.
        Some(_) => ContainerObservation::Unresponsive,
        None => return Ok(None),
    };
    Ok(Some(SeenContainer {
        server_id: server_id.map(str::to_owned),
        id: id.to_owned(),
        observation,
        restart_count: info.restart_count.unwrap_or(0),
    }))
}

/// What one Swarm service looked like.
#[derive(Debug, Clone, Default)]
struct ServiceObservation {
    running: usize,
    desired: usize,
    /// The service's version index: what tells one generation of tasks from
    /// the next.
    versions: Vec<String>,
    /// The ids of the service's tasks that failed, of which Swarm keeps a
    /// short history.
    failed: HashSet<String>,
    /// Whether the service is settled failed (see `SeenService`).
    settled_failed: bool,
}

/// One Swarm service: running and desired tasks, its version index, and the
/// ids of its failed tasks. `None` when there is no such service.
async fn observe_service(
    docker: &DockerClient,
    name: &str,
) -> JobResult<Option<ServiceObservation>> {
    let service = match docker.inspect_service(name).await {
        Ok(service) => service,
        Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut filters = HashMap::new();
    filters.insert("service".to_owned(), vec![name.to_owned()]);
    let tasks = docker.list_tasks(Some(filters)).await?;

    let live = |task: &Task| task.desired_state == Some(TaskState::RUNNING);
    let state = |task: &Task| task.status.as_ref().and_then(|s| s.state);
    let replicated = service
        .spec
        .as_ref()
        .and_then(|spec| spec.mode.as_ref())
        .and_then(|mode| mode.replicated.as_ref())
        .and_then(|replicated| replicated.replicas);
    // Global: one task per node.
    let global = tasks.iter().filter(|task| live(task)).count();
    let desired =
        replicated.map_or(global, |replicas| usize::try_from(replicas.max(0)).unwrap_or(0));
    let running =
        tasks.iter().filter(|task| live(task) && state(task) == Some(TaskState::RUNNING)).count();
    // Settled failed: a task failed and Swarm wants no task running any
    // more (the failed task's desired state is shutdown and no replacement
    // is on its way), P04.S08. The restart policy in the spec is not the
    // test: Swarm may store `none` as unset, and a service it keeps
    // replacing always has a live-desired or transient task. What settles
    // a service is that nothing it wants is trying to run.
    let settled_failed = running == 0
        && desired > 0
        && global == 0
        && tasks
            .iter()
            .any(|task| matches!(state(task), Some(TaskState::FAILED | TaskState::REJECTED)))
        && !tasks.iter().any(|task| {
            matches!(
                state(task),
                Some(
                    TaskState::NEW
                        | TaskState::ALLOCATED
                        | TaskState::PENDING
                        | TaskState::ASSIGNED
                        | TaskState::ACCEPTED
                        | TaskState::PREPARING
                        | TaskState::READY
                        | TaskState::STARTING
                        | TaskState::RUNNING
                )
            )
        });
    Ok(Some(ServiceObservation {
        running,
        settled_failed,
        desired,
        versions: service
            .version
            .and_then(|version| version.index)
            .map_or_else(Vec::new, |index| vec![format!("{name}:{index}")]),
        failed: tasks
            .iter()
            .filter(|task| matches!(state(task), Some(TaskState::FAILED | TaskState::REJECTED)))
            .filter_map(|task| task.id.clone())
            .collect(),
    }))
}

/// Stop a resource so that nothing restarts it: its containers lose their
/// restart policy and are stopped, and its Swarm services are scaled to
/// zero.
async fn stop_resource(db: &DatabaseConnection, seen: &Seen) {
    let mut contexts: HashMap<Option<String>, Option<ServerContext>> = HashMap::new();
    for container in &seen.containers {
        let Some(ctx) = context_for(db, &mut contexts, container.server_id.as_deref()).await else {
            continue;
        };
        let update = ContainerUpdateBody {
            restart_policy: Some(RestartPolicy {
                name: Some(RestartPolicyNameEnum::NO),
                maximum_retry_count: None,
            }),
            ..Default::default()
        };
        if let Err(e) = ctx.docker().bollard().update_container(&container.id, update).await {
            warn!(
                container = %container.id,
                error = %e,
                "restart limit: the restart policy could not be taken off"
            );
        }
        if let Err(e) = ctx.docker().stop_container(&container.id, Some(10)).await {
            warn!(container = %container.id, error = %e, "restart limit: the container could not be stopped");
        }
    }
    for service in &seen.services {
        let Some(ctx) = context_for(db, &mut contexts, service.server_id.as_deref()).await else {
            continue;
        };
        if let Err(e) = ctx.docker().scale_service(&service.name, 0).await {
            warn!(service = %service.name, error = %e, "restart limit: the service could not be scaled to zero");
        }
    }
}

/// The context of `server_id`, resolved once per stop. `None` when the
/// server cannot be reached.
async fn context_for(
    db: &DatabaseConnection,
    contexts: &mut HashMap<Option<String>, Option<ServerContext>>,
    server_id: Option<&str>,
) -> Option<ServerContext> {
    let key = server_id.map(str::to_owned);
    if !contexts.contains_key(&key) {
        let resolved = match ServerContext::resolve(db, server_id).await {
            Ok(ctx) => Some(ctx),
            Err(e) => {
                warn!(server = ?server_id, error = %e, "restart limit: the server could not be reached");
                None
            }
        };
        contexts.insert(key.clone(), resolved);
    }
    contexts.get(&key).cloned().flatten()
}

/// Tell the channels that a resource's status changed.
async fn notify_status_change(
    db: &DatabaseConnection,
    resource: &Resource,
    observed: LiveStatus,
    status: ApplicationStatus,
) {
    let was = status_name(resource.status);
    let now = status_name(status);
    let why = match observed {
        LiveStatus::Running => "everything of it runs again",
        LiveStatus::Degraded => "some of its containers do not run, or a running one is unhealthy",
        LiveStatus::Exited => "nothing of it runs any more",
        LiveStatus::Restarting => "Docker keeps restarting a container that crashes",
        LiveStatus::Paused => "its containers are paused and serve nothing until they are unpaused",
    };
    let severity = match observed {
        LiveStatus::Running => Severity::Info,
        LiveStatus::Degraded | LiveStatus::Paused => Severity::Warn,
        LiveStatus::Exited | LiveStatus::Restarting => Severity::Error,
    };
    let message = oxploy_notifications::fanout::container_status_changed_message(StatusChange {
        resource_type: resource.kind.as_str(),
        kind: resource.kind.label(),
        resource_id: resource.id.as_str(),
        name: &resource.name,
        previous_status: was,
        status: now,
        reason: why,
        severity,
    });
    let message = message.service(resource.id.as_str());
    notify_event(db, NotificationEvent::ContainerStatusChanged, message).await;
}

/// Tell the channels, once, that a resource was stopped by the restart limit.
async fn notify_limit_reached(
    db: &DatabaseConnection,
    resource: &Resource,
    tracking: &Tracking,
    max_restart: i32,
) {
    let message = oxploy_notifications::fanout::restart_limit_reached_message(
        resource.kind.as_str(),
        resource.kind.label(),
        resource.id.as_str(),
        &resource.name,
        tracking.restart_count,
        max_restart,
    );
    let message = message.service(resource.id.as_str());
    notify_event(db, NotificationEvent::RestartLimitReached, message).await;
}

#[cfg(test)]
mod tests {
    use sea_orm::ConnectionTrait as _;

    use super::*;

    fn seen_service(running: usize, desired: usize, settled_failed: bool) -> SeenService {
        SeenService {
            server_id: None,
            name: "oxploy-test".to_owned(),
            running,
            desired,
            versions: Vec::new(),
            failed: HashSet::new(),
            settled_failed,
        }
    }

    #[test]
    fn a_settled_failed_service_is_exited_not_restarting() {
        // P04.S08: a killed task under a `none` restart policy stays down;

        // counting it restarting would report that forever.
        let seen = Seen { containers: Vec::new(), services: vec![seen_service(0, 1, true)] };
        assert_eq!(seen.status(), LiveStatus::Exited);
        let replacing = Seen { containers: Vec::new(), services: vec![seen_service(0, 1, false)] };
        assert_eq!(replacing.status(), LiveStatus::Restarting);
        let running = Seen { containers: Vec::new(), services: vec![seen_service(1, 1, false)] };
        assert_eq!(running.status(), LiveStatus::Running);
    }

    #[tokio::test]
    async fn a_poll_leaves_the_status_a_deploy_wrote_after_the_poll_read_it() -> JobResult<()> {
        if oxploy_test_support::skip_without_database().await {
            return Ok(());
        }
        let db = oxploy_test_support::db::create_test_db().await;
        db.execute_unprepared(
            "BEGIN; SET LOCAL session_replication_role = replica; \
             INSERT INTO postgres (\"postgresId\", name, app_name, database_name, database_user, \
             database_password, docker_image, \"environmentId\", application_status, created_at) \
             VALUES ('pg', 'pg', 'pg', 'app', 'app', 'x', 'postgres:16', 'env', 'running', ''); \
             COMMIT",
        )
        .await?;
        let poll = async |read, status| -> JobResult<(bool, Option<ApplicationStatus>)> {
            let tx = db.begin().await?;
            let written = write_status(&tx, ResourceKind::Postgres, "pg", read, status).await?;
            tx.commit().await?;
            let row = postgres::Entity::find_by_id("pg").one(&db).await?;
            Ok((written, row.map(|row| row.application_status)))
        };

        assert_eq!(
            poll(ApplicationStatus::Done, ApplicationStatus::Exited).await?,
            (false, Some(ApplicationStatus::Running))
        );
        assert_eq!(
            poll(ApplicationStatus::Running, ApplicationStatus::Done).await?,
            (true, Some(ApplicationStatus::Done))
        );
        Ok(())
    }
}
