//! The health monitor of an application (OBS-023): the panel checks each
//! application it is asked to watch, keeps what it found, and restarts one
//! that keeps failing a limited number of times.
//!
//! Every [`TICK_CRON`] the scheduler runs [`AppHealthMonitor::run_pass`]. A
//! pass reads the policies of [`application_health_monitor`] and, for each
//! one whose interval has passed, asks the application its health endpoint:
//! the probe its own health check describes (`health_check_*`: the path,
//! port, method, status code and response text, or the command), run inside
//! the application's container through the [`ServerContext`] of its server
//! (D-05), as Docker would run it. The panel does the asking, the counting,
//! the restarting and the telling: no agent is needed, and a standalone
//! container, which Docker itself never restarts, is restarted too.
//!
//! Every check is a row of [`application_health_result`]; an application
//! keeps its newest [`KEEP_PER_APPLICATION`]. A check is `healthy`, or
//! `unhealthy` when the probe ran and failed, or `unknown` when the panel
//! could not ask: no container runs, the application is still in the start
//! period of its health check, or the server did not answer. `unknown`
//! counts for nothing and ends a run of failures, since the panel cannot
//! tell a failure it did not see.
//!
//! After `failure_threshold` checks in a row that failed the application is
//! restarted (its containers on Standalone, a rolling update of its service
//! on Swarm) and the channels are told. That is done at most `max_restarts`
//! times while the application keeps failing: then the monitor stops
//! restarting it and tells the channels once. A check that answers ends the
//! outage and the counts with it. The counts are kept in the row of the
//! policy, so a panel started again does not forget the restarts it made.
//!
//! An application with a deployment in progress is left alone, and one that
//! does not run, because someone stopped it or it exited, is not asked and
//! not restarted.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures::StreamExt as _;

use bollard::models::ContainerSummary;
use bollard::query_parameters::ListContainersOptionsBuilder;
use oxploy_domain::RuntimeTarget;
use oxploy_domain::health_check::{AppHealthCheckConfig, generate_health_check};
use oxploy_infra::db::entities::enums::{
    ApplicationStatus, DeploymentStatus, HealthCheckType as EntityHealthCheckType,
};
use oxploy_infra::db::entities::{
    application, application_health_monitor, application_health_result, deployment,
};
use oxploy_infra::db::services::core::generate_id;
use oxploy_infra::docker::recreate::is_running;
use oxploy_infra::docker::swarm_service_name;
use oxploy_infra::server::ServerContext;
use sea_orm::sea_query::{Condition, Expr};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, FromQueryResult, QueryFilter,
    QueryOrder, QuerySelect, Set, TransactionTrait,
};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tracing::{debug, info, warn};

use crate::{JobResult, notify_event};

/// The schedule the monitor runs on: every 15 seconds.
pub const TICK_CRON: &str = "*/15 * * * * *";

/// Checks in a row that fail before an application is restarted, where a
/// policy says nothing else.
pub const DEFAULT_FAILURE_THRESHOLD: i32 = 3;

/// Restarts while an application keeps failing before the monitor stops,
/// where a policy says nothing else.
pub const DEFAULT_MAX_RESTARTS: i32 = 3;

/// Seconds between two checks, where a policy says nothing else.
pub const DEFAULT_INTERVAL_SECS: i32 = 60;

/// The shortest and the longest interval a policy may name.
pub const INTERVAL_SECS_RANGE: (i32, i32) = (15, 86_400);

/// How many checks an application keeps. The older ones are deleted when the
/// next one is kept.
pub const KEEP_PER_APPLICATION: u64 = 1000;

/// What the probe of an HTTP check writes when the image of the application
/// has neither `curl` nor `wget`: the endpoint cannot be asked then, which is
/// not the application failing.
const NO_HTTP_CLIENT: &str = "oxploy-health-monitor: the image has neither curl nor wget";

/// How much of a reason a result keeps.
const REASON_LIMIT: usize = 512;

/// How long the probe of one application gets beyond the timeout of its
/// health check, for Docker to start it and report how it ended.
const PROBE_SLACK: Duration = Duration::from_secs(20);

/// The policy of the monitor of an application, as it is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// Checks in a row that fail before the application is restarted.
    pub failure_threshold: i32,
    /// Restarts while the application keeps failing before the monitor stops.
    pub max_restarts: i32,
    /// Seconds between two checks.
    pub interval_secs: i32,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            failure_threshold: DEFAULT_FAILURE_THRESHOLD,
            max_restarts: DEFAULT_MAX_RESTARTS,
            interval_secs: DEFAULT_INTERVAL_SECS,
        }
    }
}

impl Policy {
    /// Whether the policy is one the monitor can work with: a threshold and a
    /// limit of `1..=100`, and an interval inside [`INTERVAL_SECS_RANGE`].
    ///
    /// # Errors
    ///
    /// The name of the field that is wrong and why.
    pub fn validate(&self) -> Result<(), (&'static str, String)> {
        if !(1..=100).contains(&self.failure_threshold) {
            return Err((
                "failure_threshold",
                "failure_threshold must be between 1 and 100".to_owned(),
            ));
        }
        if !(1..=100).contains(&self.max_restarts) {
            return Err(("max_restarts", "max_restarts must be between 1 and 100".to_owned()));
        }
        if !(INTERVAL_SECS_RANGE.0..=INTERVAL_SECS_RANGE.1).contains(&self.interval_secs) {
            return Err((
                "interval_secs",
                format!(
                    "interval_secs must be between {} and {} seconds",
                    INTERVAL_SECS_RANGE.0, INTERVAL_SECS_RANGE.1
                ),
            ));
        }
        Ok(())
    }
}

/// An application the monitor watches, with the row of its policy and the
/// row of the application.
#[derive(Debug, Clone)]
pub struct Monitored {
    /// The policy and the counts of the monitor.
    pub policy: application_health_monitor::Model,
    /// The application.
    pub app: application::Model,
}

/// A deployment id, which a deployment row always has.
#[derive(Debug, FromQueryResult)]
struct IdRow {
    id: Option<String>,
}

/// What one check found.
#[derive(Debug)]
enum Found {
    /// The probe ran and ended with `0`.
    Healthy,
    /// The probe ran and failed: why, in the words of the probe.
    Unhealthy { reason: String },
    /// The probe did not end in time.
    TimedOut,
    /// The panel could not ask the application.
    Unknown { reason: String },
}

impl Found {
    /// `healthy`, `unhealthy` or `unknown`, as a result keeps it.
    const fn status(&self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Unhealthy { .. } | Self::TimedOut => "unhealthy",
            Self::Unknown { .. } => "unknown",
        }
    }
}

/// Why a check did not answer, as a result keeps it: the first line, cut.
fn reason_of(reason: &str) -> String {
    let first = reason.lines().next().unwrap_or_default().trim();
    let mut end = first.len().min(REASON_LIMIT);
    while !first.is_char_boundary(end) {
        end -= 1;
    }
    first[..end].to_owned()
}

/// How many applications are checked at once.
pub const CHECK_CONCURRENCY: usize = 16;

/// How much earlier than its interval an application is taken, so that a tick that fires a
/// moment early does not put the check off by a whole tick.
const DUE_SLACK: time::Duration = time::Duration::seconds(2);

/// Gives an application back when its check ends, however it ends.
struct Claim<'a> {
    checking: &'a Mutex<HashSet<String>>,
    application_id: String,
}

impl<'a> Claim<'a> {
    fn take(checking: &'a Mutex<HashSet<String>>, application_id: &str) -> Option<Self> {
        let mut held = checking.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(application_id.to_owned())
            .then(|| Self { checking, application_id: application_id.to_owned() })
    }
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.checking.lock().unwrap_or_else(PoisonError::into_inner).remove(&self.application_id);
    }
}

/// Every application the monitor watches. A policy whose application is gone
/// is left out: the database drops it with the application.
async fn load_monitored(db: &DatabaseConnection) -> JobResult<Vec<Monitored>> {
    let policies = application_health_monitor::Entity::find().all(db).await?;
    if policies.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<String> = policies.iter().map(|p| p.application_id.clone()).collect();
    let mut apps: HashMap<String, application::Model> = application::Entity::find()
        .filter(application::Column::ApplicationId.is_in(ids))
        .all(db)
        .await?
        .into_iter()
        .map(|app| (app.application_id.clone(), app))
        .collect();
    Ok(policies
        .into_iter()
        .filter_map(|policy| {
            apps.remove(&policy.application_id).map(|app| Monitored { policy, app })
        })
        .collect())
}

/// The applications with a deployment in progress, which the monitor leaves
/// alone: their status is the deployment's to write, and their containers
/// are about to be replaced. A read that fails counts none.
async fn deploying_applications(db: &DatabaseConnection) -> HashSet<String> {
    deployment::Entity::find()
        .select_only()
        .column_as(deployment::Column::ApplicationId, "id")
        .filter(deployment::Column::ApplicationId.is_not_null())
        .filter(deployment::Column::Status.eq(DeploymentStatus::Running))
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
        .collect()
}

/// The probe of the health check of `app`, as Docker runs it: its HTTP
/// endpoint or its command, on the port the application listens on where the
/// check names none.
///
/// # Errors
///
/// [`JobError::Database`] where the port of the application cannot be read; a
/// command check without a command gives `None`.
async fn probe_script(
    db: &DatabaseConnection,
    app: &application::Model,
) -> JobResult<Option<String>> {
    let mut cfg: AppHealthCheckConfig = crate::deploy::app_health_check_config(app);
    // The monitor asks the endpoint whether or not Docker's own check is on.
    cfg.enabled = true;
    let fallback_port = crate::deploy::resolve_internal_port(db, &app.application_id).await?;
    Ok(generate_health_check(&cfg, fallback_port)
        .and_then(|generated| generated.test.into_iter().nth(1)))
}

/// The containers of the application that run on the server `ctx` reaches:
/// on Standalone those Docker says are `running`; on Swarm the tasks of its
/// service that run on the node the panel reaches.
async fn running_containers(
    ctx: &ServerContext,
    app_name: &str,
) -> Result<Vec<ContainerSummary>, String> {
    let mut filters = HashMap::new();
    filters.insert("label".to_owned(), vec![format!("com.oxploy.app-name={app_name}")]);
    let options = ListContainersOptionsBuilder::default().all(false).filters(&filters).build();
    let listed =
        ctx.docker().bollard().list_containers(Some(options)).await.map_err(|e| e.to_string())?;
    let standalone = ctx.runtime_target() == RuntimeTarget::Standalone;
    Ok(listed
        .into_iter()
        .filter(|c| {
            let labels = c.labels.as_ref();
            !standalone
                || labels
                    .and_then(|l| l.get("com.oxploy.runtime"))
                    .is_some_and(|v| v == RuntimeTarget::Standalone.as_str())
        })
        .collect())
}

/// Ask the application its health endpoint once.
async fn probe(ctx: &ServerContext, monitored: &Monitored, script: &str) -> Found {
    let app = &monitored.app;
    let containers = match running_containers(ctx, &app.app_name).await {
        Ok(containers) => containers,
        Err(e) => {
            return Found::Unknown { reason: format!("the containers could not be listed: {e}") };
        }
    };
    let Some(container) = containers.iter().find_map(|c| c.id.as_deref()) else {
        return Found::Unknown {
            reason: format!(
                "no container of the application runs on {}",
                location(ctx.server_id())
            ),
        };
    };
    let inspect = match ctx.docker().inspect_container(container).await {
        Ok(inspect) => inspect,
        Err(e) => {
            return Found::Unknown { reason: format!("the container could not be read: {e}") };
        }
    };
    if !is_running(&inspect) {
        return Found::Unknown { reason: "its container is not running".to_owned() };
    }
    let now = OffsetDateTime::now_utc();
    let started = inspect
        .state
        .as_ref()
        .and_then(|state| state.started_at.as_deref())
        .and_then(|started| OffsetDateTime::parse(started, &Rfc3339).ok());
    let start_period = time::Duration::seconds(i64::from(app.health_check_start_period.max(0)));
    if let Some(started) = started
        && now - started < start_period
    {
        return Found::Unknown {
            reason: format!(
                "its container started {} seconds ago, within the start period of {} seconds",
                (now - started).whole_seconds(),
                app.health_check_start_period
            ),
        };
    }
    let budget = timeout_of(app.health_check_timeout) + PROBE_SLACK;
    let probe = ctx.docker().exec_in_container(container, "sh", script);
    match tokio::time::timeout(budget, probe).await {
        Ok(Ok(out)) if out.exit_code == 0 => Found::Healthy,
        Ok(Ok(out)) if out.stdout.contains(NO_HTTP_CLIENT) => Found::Unknown {
            reason: format!("{NO_HTTP_CLIENT}, so its endpoint cannot be asked from inside it"),
        },
        Ok(Ok(out)) => {
            let stderr = reason_of(&out.stderr);
            let detail = if stderr.is_empty() { reason_of(&out.stdout) } else { stderr };
            Found::Unhealthy {
                reason: if detail.is_empty() {
                    format!("the probe failed with exit code {}", out.exit_code)
                } else {
                    format!("the probe failed with exit code {}: {detail}", out.exit_code)
                },
            }
        }
        Ok(Err(e)) => {
            Found::Unknown { reason: format!("the probe could not run inside the container: {e}") }
        }
        Err(_) => Found::TimedOut,
    }
}

/// The timeout of a health check in seconds, as a duration: never less than
/// one second, whatever the row says.
fn timeout_of(timeout_secs: i32) -> Duration {
    Duration::from_secs(u64::try_from(timeout_secs.max(1)).unwrap_or(1))
}

/// How the server `server_id` is named to a user.
fn location(server_id: Option<&str>) -> String {
    server_id.map_or_else(|| "the local server".to_owned(), |id| format!("server {id}"))
}

/// Restart the application on the server `ctx` reaches: its containers on
/// Standalone, and on Swarm a rolling update of its service, which replaces
/// its tasks one by one with the image and the credentials it was deployed
/// with.
async fn restart(
    ctx: &ServerContext,
    app_name: &str,
    containers: &[ContainerSummary],
) -> Result<(), String> {
    match ctx.runtime_target() {
        RuntimeTarget::Swarm => {
            let name = swarm_service_name(app_name);
            let service = ctx.docker().inspect_service(&name).await.map_err(|e| e.to_string())?;
            ctx.docker()
                .update_service_from(&name, &service, None, |spec| {
                    // What `docker service update --force` sends: the
                    // counter Swarm compares to replace the tasks of the
                    // service one by one.
                    if let Some(task) = spec.task_template.as_mut() {
                        task.force_update = Some(task.force_update.unwrap_or(0).wrapping_add(1));
                    }
                })
                .await
                .map_err(|e| e.to_string())
        }
        RuntimeTarget::Standalone => {
            let mut result = Ok(());
            for container in containers.iter().filter_map(|c| c.id.as_deref()) {
                if let Err(e) = ctx.docker().restart_container(container, Some(10)).await {
                    result = Err(e.to_string());
                    break;
                }
            }
            result
        }
    }
}

/// The state of a policy as a check leaves it.
struct Counted {
    policy: application_health_monitor::Model,
    restarted: bool,
    restart_error: Option<String>,
    alert: Option<oxploy_notifications::NotificationMessage>,
}

/// Take what one check found into account: count it, restart the application
/// when its failures are due, and tell the channels.
fn count(monitored: &Monitored, found: &Found) -> Counted {
    let mut policy = monitored.policy.clone();
    let mut restarted = false;
    let mut alert = None;
    let where_it_is = location(monitored.app.server_id.as_deref());
    match found {
        Found::Healthy => {
            if policy.consecutive_failures > 0 || policy.restarts > 0 || policy.limit_reached {
                info!(
                    application = %monitored.app.app_name,
                    failures = policy.consecutive_failures,
                    restarts = policy.restarts,
                    "the application answers again"
                );
            }
            policy.consecutive_failures = 0;
            policy.restarts = 0;
            policy.limit_reached = false;
        }
        Found::Unknown { .. } => policy.consecutive_failures = 0,
        Found::Unhealthy { .. } | Found::TimedOut => {
            policy.consecutive_failures = policy.consecutive_failures.saturating_add(1);
            if policy.consecutive_failures < policy.failure_threshold.max(1) {
                return Counted { policy, restarted, restart_error: None, alert };
            }
            let failures = policy.consecutive_failures;
            // The next restart waits for as many failures again.
            policy.consecutive_failures = 0;
            let why = match found {
                Found::TimedOut => "it did not answer its probe in time".to_owned(),
                Found::Unhealthy { reason } => reason.clone(),
                _ => String::new(),
            };
            if policy.restarts >= policy.max_restarts {
                if !policy.limit_reached {
                    warn!(
                        application = %monitored.app.app_name,
                        server = %where_it_is,
                        failures,
                        restarts = policy.restarts,
                        "the application keeps failing after the limit of restarts; the monitor stops restarting it"
                    );
                    policy.limit_reached = true;
                    alert = Some(oxploy_notifications::fanout::app_restart_limit_message(
                        &monitored.app.name,
                        &where_it_is,
                        failures,
                        policy.restarts,
                    ));
                }
                return Counted { policy, restarted, restart_error: None, alert };
            }
            let restart_number = policy.restarts + 1;
            info!(
                application = %monitored.app.app_name,
                server = %where_it_is,
                failures,
                restart = restart_number,
                %why,
                "the application keeps failing; restarting it"
            );
            restarted = true;
            policy.restarts = restart_number;
            policy.last_restarted_at = Some(OffsetDateTime::now_utc());
            alert = Some(oxploy_notifications::fanout::app_restarted_message(
                &monitored.app.name,
                &where_it_is,
                failures,
                restart_number,
                policy.max_restarts,
                None,
            ));
        }
    }
    Counted { policy, restarted, restart_error: None, alert }
}

/// Keep what a check found: the row of its result, the counts of its policy,
/// and nothing of the application beyond its newest [`KEEP_PER_APPLICATION`]
/// checks; then tell the channels.
async fn record(
    db: &DatabaseConnection,
    monitored: &Monitored,
    found: &Found,
    counted: Counted,
    duration: Duration,
    exit_code: Option<i32>,
    due_at: OffsetDateTime,
) -> JobResult<()> {
    let now = OffsetDateTime::now_utc();
    let tx = db.begin().await?;
    application_health_result::ActiveModel {
        health_result_id: Set(generate_id()),
        application_id: Set(monitored.app.application_id.clone()),
        server_id: Set(monitored.app.server_id.clone()),
        status: Set(found.status().to_owned()),
        duration_ms: Set(i32::try_from(duration.as_millis()).unwrap_or(i32::MAX)),
        exit_code: Set(exit_code),
        reason: Set(match found {
            Found::Healthy => None,
            Found::TimedOut => Some(format!(
                "it did not answer its probe within {} seconds",
                monitored.app.health_check_timeout
            )),
            Found::Unhealthy { reason } | Found::Unknown { reason } => Some(reason_of(reason)),
        }),
        restarted: Set(counted.restarted),
        restart_error: Set(counted.restart_error.clone()),
        checked_at: Set(now),
    }
    .insert(&tx)
    .await?;
    let policy = counted.policy;
    let mut row: application_health_monitor::ActiveModel = policy.clone().into();
    row.consecutive_failures = Set(policy.consecutive_failures);
    row.restarts = Set(policy.restarts);
    row.limit_reached = Set(policy.limit_reached);
    row.last_restarted_at = Set(policy.last_restarted_at);
    row.last_status = Set(Some(found.status().to_owned()));
    row.last_checked_at = Set(Some(due_at));
    row.updated_at = Set(now);
    row.update(&tx).await?;
    tx.commit().await?;

    prune(db, &monitored.app.application_id).await?;

    if let Some(alert) = counted.alert {
        let alert = alert.service(&monitored.app.application_id);
        notify_event(db, oxploy_notifications::NotificationEvent::AppUnhealthy, alert).await;
    }
    Ok(())
}

/// Delete the checks of `application_id` beyond the newest
/// [`KEEP_PER_APPLICATION`].
async fn prune(db: &DatabaseConnection, application_id: &str) -> JobResult<()> {
    let older: Vec<String> = application_health_result::Entity::find()
        .select_only()
        .column(application_health_result::Column::HealthResultId)
        .filter(application_health_result::Column::ApplicationId.eq(application_id))
        .order_by_desc(application_health_result::Column::CheckedAt)
        .offset(KEEP_PER_APPLICATION)
        .into_tuple::<String>()
        .all(db)
        .await?;
    if !older.is_empty() {
        application_health_result::Entity::delete_many()
            .filter(application_health_result::Column::HealthResultId.is_in(older))
            .exec(db)
            .await?;
    }
    Ok(())
}

/// Forget the failures counted of `application_id`: it does not run, so what
/// was counted of the containers before says nothing of the next ones.
async fn forget_failures(db: &DatabaseConnection, application_id: &str) {
    if let Err(e) = application_health_monitor::Entity::update_many()
        .col_expr(application_health_monitor::Column::ConsecutiveFailures, Expr::value(0))
        .filter(application_health_monitor::Column::ApplicationId.eq(application_id))
        .filter(application_health_monitor::Column::ConsecutiveFailures.ne(0))
        .exec(db)
        .await
    {
        warn!(application_id, error = %e, "health monitor: the failures could not be forgotten");
    }
}

/// Check one application, as far as the server lets: the status it was
/// given, or `None` where nothing was kept.
async fn check(
    db: &DatabaseConnection,
    monitored: &Monitored,
    started: Instant,
    due_at: OffsetDateTime,
) -> Option<&'static str> {
    let script = match probe_script(db, &monitored.app).await {
        Ok(Some(script)) => script,
        Ok(None) => {
            let found = Found::Unknown {
                reason: "the health check of the application is a command and names none"
                    .to_owned(),
            };
            let counted = count(monitored, &found);
            let _ = record(db, monitored, &found, counted, started.elapsed(), None, due_at).await;
            return Some(found.status());
        }
        Err(e) => {
            warn!(application = %monitored.app.app_name, error = %e, "health monitor: the probe could not be built");
            return None;
        }
    };
    // An HTTP check needs `curl` or `wget` inside the image. The probe it is
    // built from fails where there is neither, which must not read as the
    // application failing: the script says so first.
    let guarded = if monitored.app.health_check_type == EntityHealthCheckType::Http {
        format!(
            "if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then echo '{NO_HTTP_CLIENT}'; exit 1; fi\n{script}"
        )
    } else {
        script
    };
    let ctx = match ServerContext::resolve(db, monitored.app.server_id.as_deref()).await {
        Ok(ctx) => ctx,
        Err(e) => {
            let found = Found::Unknown { reason: format!("the server could not be reached: {e}") };
            let counted = count(monitored, &found);
            let _ = record(db, monitored, &found, counted, started.elapsed(), None, due_at).await;
            return Some(found.status());
        }
    };
    let found = probe(&ctx, monitored, &guarded).await;
    let mut counted = count(monitored, &found);
    if counted.restarted {
        let containers =
            running_containers(&ctx, &monitored.app.app_name).await.unwrap_or_default();
        if let Err(e) = restart(&ctx, &monitored.app.app_name, &containers).await {
            warn!(application = %monitored.app.app_name, error = %e, "health monitor: the application could not be restarted");
            let error = reason_of(&e);
            if let Some(alert) = counted.alert.as_mut() {
                alert.fields.insert("restart_error".to_owned(), error.clone());
            }
            counted.restart_error = Some(error);
        }
    }
    ctx.close().await;
    let exit_code = match &found {
        Found::Healthy => Some(0),
        _ => None,
    };
    let spent = started.elapsed();
    if let Err(e) = record(db, monitored, &found, counted, spent, exit_code, due_at).await {
        warn!(application = %monitored.app.app_name, error = %e, "health monitor: the check could not be kept");
    }
    Some(found.status())
}

/// The health monitor. One is made when the daemon starts.
#[derive(Debug, Default)]
pub struct AppHealthMonitor {
    /// The applications being checked, so that a pass that starts while another waits for a
    /// slow server leaves those alone and checks the rest.
    checking: Mutex<HashSet<String>>,
}

impl AppHealthMonitor {
    /// A monitor with nothing in hand yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Check every application that is due, at most [`CHECK_CONCURRENCY`] at a time.
    pub async fn run_pass(&self, db: &DatabaseConnection) {
        let monitored = match load_monitored(db).await {
            Ok(monitored) => monitored,
            Err(e) => {
                warn!(error = %e, "health monitor: the policies could not be read");
                return;
            }
        };
        if monitored.is_empty() {
            return;
        }
        let deploying = deploying_applications(db).await;
        let now = OffsetDateTime::now_utc();
        let mut due: Vec<&Monitored> = monitored
            .iter()
            .filter(|one| {
                let policy = &one.policy;
                policy.last_checked_at.is_none_or(|at| {
                    now - at + DUE_SLACK
                        >= time::Duration::seconds(i64::from(policy.interval_secs.max(1)))
                }) && !deploying.contains(&one.app.application_id)
            })
            .collect();
        due.sort_by_key(|one| one.policy.last_checked_at);
        let mut checks = Vec::with_capacity(due.len());
        for one in due {
            checks.push(self.run_one(db, one, now));
        }
        let results: Vec<Option<bool>> =
            futures::stream::iter(checks).buffer_unordered(CHECK_CONCURRENCY).collect().await;
        let checked = results.iter().flatten().count();
        let failed = results.iter().flatten().filter(|&&failed| failed).count();
        if failed > 0 {
            info!(checked, failed, "the applications were checked");
        } else {
            debug!(checked, "the applications were checked");
        }
    }

    /// Check one application that was due at `now`, unless another pass has it or has done
    /// it since. Says whether it failed, or `None` where nothing was checked.
    async fn run_one(
        &self,
        db: &DatabaseConnection,
        one: &Monitored,
        now: OffsetDateTime,
    ) -> Option<bool> {
        let _claim = Claim::take(&self.checking, &one.app.application_id)?;
        let current = application_health_monitor::Entity::find()
            .filter(
                application_health_monitor::Column::ApplicationId
                    .eq(one.app.application_id.clone()),
            )
            .one(db)
            .await;
        if !matches!(current, Ok(Some(policy)) if policy.last_checked_at == one.policy.last_checked_at)
        {
            return None;
        }
        if !matches!(
            one.app.application_status,
            ApplicationStatus::Running | ApplicationStatus::Degraded
        ) {
            forget_failures(db, &one.app.application_id).await;
            return None;
        }
        // The probe gets its own budget; this bounds the rest, a server that does not
        // answer above all.
        let budget =
            timeout_of(one.app.health_check_timeout) + PROBE_SLACK + Duration::from_secs(60);
        let pass = Box::pin(check(db, one, Instant::now(), now));
        if let Ok(status) = tokio::time::timeout(budget, pass).await {
            status.map(|status| status == "unhealthy")
        } else {
            let found = Found::Unknown {
                reason: format!("the server did not answer within {} seconds", budget.as_secs()),
            };
            let counted = count(one, &found);
            if let Err(e) = record(db, one, &found, counted, budget, None, now).await {
                warn!(application = %one.app.app_name, error = %e, "health monitor: the check could not be kept");
            }
            Some(true)
        }
    }
}
