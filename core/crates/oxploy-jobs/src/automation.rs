//! Automation execution (P20): procedures, scripted actions, repo
//! resources and batch runs, all through the durable job queue.
//!
//! A procedure is stages of steps. Steps in a stage run in parallel;
//! the next stage starts only when every step of the stage ended well.
//! A failure stops the run (later stages never start) and a cancel
//! request stops it the same way, through the job's `CancelScope`.
//! Deploy steps enqueue real deploy jobs and wait for them, so a
//! procedure run observes the same outcomes as a manual deploy.
//!
//! Scripted actions (AUT-003) run in an isolated container with CPU,
//! memory and PID limits, holding a short-lived API token scoped to
//! the action owner's permissions. The token row is deleted when the
//! run ends and expires on its own as a backstop, so a runaway or
//! finished script's token stops working (P20.S02 acceptance).
//!
//! Every remote operation goes through `ServerContext` (D-05): repo
//! clone/pull and `command` steps exec on the target server through
//! it, never through a local client for a remote resource.

use std::collections::HashMap;
use std::time::Duration;

use oxploy_domain::automation::{ProcedureStep, name_pattern_matches};
use oxploy_domain::service_dependency::ServiceRef;
use oxploy_domain::transfer::TransferResourceKind;
use oxploy_infra::db::entities::enums::{JobKind, JobStatus};
use oxploy_infra::db::entities::{
    application, automation_action, automation_procedure, automation_repo, automation_run, compose,
};
use oxploy_infra::db::services::core::generate_id;
use oxploy_infra::process::ProcessExecutor;
use oxploy_infra::server::ServerContext;
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, Set};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tracing::{instrument, warn};

use crate::cancel::CancelScope;
use crate::queue::{Actor, NewJob};
use crate::{JobError, JobResult};

/// How much run output is kept.
const OUTPUT_LIMIT: usize = 65_536;
/// How long a repo clone/pull + script may run before it is failed.
const REPO_TIMEOUT: Duration = Duration::from_secs(600);
/// Poll interval while waiting for a child deploy job.
const CHILD_POLL: Duration = Duration::from_millis(250);

/// Payload of an `automation_procedure` job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcedureJob {
    /// The run row this job drives.
    pub run_id: String,
    /// The procedure, when the run belongs to one.
    #[serde(default)]
    pub procedure_id: Option<String>,
    /// Resolved steps for a batch run (pattern already expanded by the
    /// handler when absent).
    #[serde(default)]
    pub steps: Option<Vec<Vec<ProcedureStep>>>,
    /// `application` or `compose` for a batch run.
    #[serde(default)]
    pub batch_kind: Option<String>,
    /// The name pattern for a batch run.
    #[serde(default)]
    pub batch_pattern: Option<String>,
    /// The user who started the run, for child-job actors and tokens.
    #[serde(default)]
    pub actor_user_id: Option<String>,
    /// Canonical data directory (shared with the API's `AppConfig::data_dir`).
    pub data_dir: String,
    /// Base URL scripted actions call the panel at.
    #[serde(default)]
    pub api_url: Option<String>,
}

/// Payload of an `automation_action` job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionJob {
    /// The run row this job drives.
    pub run_id: String,
    /// The scripted action to run.
    pub action_id: String,
    /// Canonical data directory.
    #[serde(default)]
    pub data_dir: String,
    /// Base URL the script calls the panel at.
    #[serde(default)]
    pub api_url: Option<String>,
}

/// Payload of an `automation_repo` job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoJob {
    /// The run row this job drives.
    pub run_id: String,
    /// The repo resource to clone/pull and script.
    pub repo_id: String,
    /// Canonical data directory.
    #[serde(default)]
    pub data_dir: String,
}

/// The outcome of one step (or one script/repo run), as recorded on the run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepOutcome {
    /// What the step was.
    pub label: String,
    /// `done`, `failed` or `cancelled`.
    pub status: String,
    /// Child job ids the step queued (deploy steps), for cancellation.
    #[serde(default)]
    pub job_ids: Vec<String>,
    /// Child run id (scripted action / repo steps).
    #[serde(default)]
    pub run_id: Option<String>,
    /// Captured output, cut at [`OUTPUT_LIMIT`].
    #[serde(default)]
    pub output: Option<String>,
    /// Why it failed.
    #[serde(default)]
    pub error: Option<String>,
}

fn truncate(text: &str) -> String {
    if text.len() <= OUTPUT_LIMIT {
        text.to_owned()
    } else {
        text[..text.floor_char_boundary(OUTPUT_LIMIT)].to_owned()
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

async fn new_run(
    db: &DatabaseConnection,
    kind: &str,
    procedure_id: Option<&str>,
    action_id: Option<&str>,
    repo_id: Option<&str>,
    sync_id: Option<&str>,
    actor_user_id: Option<&str>,
) -> JobResult<String> {
    let id = generate_id();
    automation_run::Entity::insert(automation_run::ActiveModel {
        id: Set(id.clone()),
        kind: Set(kind.to_owned()),
        procedure_id: Set(procedure_id.map(str::to_owned)),
        action_id: Set(action_id.map(str::to_owned)),
        repo_id: Set(repo_id.map(str::to_owned)),
        sync_id: Set(sync_id.map(str::to_owned)),
        job_id: Set(None),
        status: Set("queued".to_owned()),
        stage_results: Set(None),
        output: Set(None),
        error: Set(None),
        actor_user_id: Set(actor_user_id.map(str::to_owned)),
        started_at: Set(None),
        finished_at: Set(None),
        created_at: Set(now()),
    })
    .exec(db)
    .await?;
    Ok(id)
}

async fn set_run_status(
    db: &DatabaseConnection,
    run_id: &str,
    status: &str,
    output: Option<&str>,
    error: Option<&str>,
    stage_results: Option<serde_json::Value>,
) {
    let Some(model) =
        automation_run::Entity::find_by_id(run_id.to_owned()).one(db).await.ok().flatten()
    else {
        return;
    };
    let mut active: automation_run::ActiveModel = model.into();
    active.status = Set(status.to_owned());
    if status == "running" {
        active.started_at = Set(Some(now()));
    }
    if matches!(status, "done" | "failed" | "cancelled") {
        active.finished_at = Set(Some(now()));
    }
    if let Some(o) = output {
        active.output = Set(Some(truncate(o)));
    }
    if let Some(e) = error {
        active.error = Set(Some(truncate(e)));
    }
    if let Some(s) = stage_results {
        active.stage_results = Set(Some(s));
    }
    if let Err(e) = active.update(db).await {
        warn!(run_id, error = %e, "could not update the automation run row");
    }
}

async fn set_run_job(db: &DatabaseConnection, run_id: &str, job_id: &str) {
    if let Ok(Some(model)) = automation_run::Entity::find_by_id(run_id.to_owned()).one(db).await {
        let mut active: automation_run::ActiveModel = model.into();
        active.job_id = Set(Some(job_id.to_owned()));
        let _ = active.update(db).await;
    }
}

// ---------------------------------------------------------------------------
// Enqueue helpers (called by the API, schedules and webhooks)
// ---------------------------------------------------------------------------

fn actor_of(actor_user_id: Option<&str>, api_key: bool) -> Actor {
    match actor_user_id.filter(|s| !s.is_empty()) {
        Some(id) if api_key => Actor::ApiKey(id.to_owned()),
        Some(id) => Actor::User(id.to_owned()),
        None => Actor::System,
    }
}

/// Queue a procedure run. Returns `(run_id, job_id)`.
#[instrument(skip(db))]
pub async fn enqueue_procedure(
    db: &DatabaseConnection,
    procedure_id: &str,
    actor_user_id: Option<&str>,
    data_dir: &str,
    api_url: Option<&str>,
) -> JobResult<(String, String)> {
    let run_id =
        new_run(db, "procedure", Some(procedure_id), None, None, None, actor_user_id).await?;
    let payload = ProcedureJob {
        run_id: run_id.clone(),
        procedure_id: Some(procedure_id.to_owned()),
        steps: None,
        batch_kind: None,
        batch_pattern: None,
        actor_user_id: actor_user_id.map(str::to_owned),
        data_dir: data_dir.to_owned(),
        api_url: api_url.map(str::to_owned),
    };
    let job = crate::queue::enqueue(
        db,
        NewJob::new(JobKind::AutomationProcedure, &payload, None, actor_of(actor_user_id, false))
            .map_err(|e| JobError::Other(e.to_string()))?,
    )
    .await
    .map_err(|e| JobError::Other(e.to_string()))?;
    set_run_job(db, &run_id, &job.id).await;
    Ok((run_id, job.id))
}

/// Queue a batch deploy by name pattern (AUT-002). Returns `(run_id, job_id)`.
#[instrument(skip(db))]
pub async fn enqueue_batch(
    db: &DatabaseConnection,
    kind: &str,
    pattern: &str,
    actor_user_id: Option<&str>,
    data_dir: &str,
    api_url: Option<&str>,
) -> JobResult<(String, String)> {
    let run_id = new_run(db, "batch", None, None, None, None, actor_user_id).await?;
    let payload = ProcedureJob {
        run_id: run_id.clone(),
        procedure_id: None,
        steps: None,
        batch_kind: Some(kind.to_owned()),
        batch_pattern: Some(pattern.to_owned()),
        actor_user_id: actor_user_id.map(str::to_owned),
        data_dir: data_dir.to_owned(),
        api_url: api_url.map(str::to_owned),
    };
    let job = crate::queue::enqueue(
        db,
        NewJob::new(JobKind::AutomationProcedure, &payload, None, actor_of(actor_user_id, false))
            .map_err(|e| JobError::Other(e.to_string()))?,
    )
    .await
    .map_err(|e| JobError::Other(e.to_string()))?;
    set_run_job(db, &run_id, &job.id).await;
    Ok((run_id, job.id))
}

/// Queue a scripted action run. Returns `(run_id, job_id)`.
#[instrument(skip(db))]
pub async fn enqueue_action(
    db: &DatabaseConnection,
    action_id: &str,
    actor_user_id: Option<&str>,
    data_dir: &str,
    api_url: Option<&str>,
) -> JobResult<(String, String)> {
    let run_id = new_run(db, "action", None, Some(action_id), None, None, actor_user_id).await?;
    let payload = ActionJob {
        run_id: run_id.clone(),
        action_id: action_id.to_owned(),
        data_dir: data_dir.to_owned(),
        api_url: api_url.map(str::to_owned),
    };
    let job = crate::queue::enqueue(
        db,
        NewJob::new(JobKind::AutomationAction, &payload, None, actor_of(actor_user_id, false))
            .map_err(|e| JobError::Other(e.to_string()))?,
    )
    .await
    .map_err(|e| JobError::Other(e.to_string()))?;
    set_run_job(db, &run_id, &job.id).await;
    Ok((run_id, job.id))
}

/// Queue a repo resource run. Returns `(run_id, job_id)`.
#[instrument(skip(db))]
pub async fn enqueue_repo(
    db: &DatabaseConnection,
    repo_id: &str,
    actor_user_id: Option<&str>,
    data_dir: &str,
) -> JobResult<(String, String)> {
    let run_id = new_run(db, "repo", None, None, Some(repo_id), None, actor_user_id).await?;
    let payload = RepoJob {
        run_id: run_id.clone(),
        repo_id: repo_id.to_owned(),
        data_dir: data_dir.to_owned(),
    };
    let job = crate::queue::enqueue(
        db,
        NewJob::new(JobKind::AutomationRepo, &payload, None, actor_of(actor_user_id, false))
            .map_err(|e| JobError::Other(e.to_string()))?,
    )
    .await
    .map_err(|e| JobError::Other(e.to_string()))?;
    set_run_job(db, &run_id, &job.id).await;
    Ok((run_id, job.id))
}

/// What a batch preview shows: the resources a pattern would act on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BatchMatch {
    /// The resource id.
    pub id: String,
    /// Its display name.
    pub name: String,
    /// Its `app_name`.
    pub app_name: String,
}

/// Preview a batch pattern (AUT-002): what would run, before anything runs.
#[instrument(skip(db))]
pub async fn preview_batch(
    db: &DatabaseConnection,
    kind: &str,
    pattern: &str,
) -> JobResult<Vec<BatchMatch>> {
    match kind {
        "application" => {
            let mut out = Vec::new();
            for app in application::Entity::find().all(db).await? {
                if name_pattern_matches(pattern, &app.name)
                    || name_pattern_matches(pattern, &app.app_name)
                {
                    out.push(BatchMatch {
                        id: app.application_id,
                        name: app.name,
                        app_name: app.app_name,
                    });
                }
            }
            Ok(out)
        }
        "compose" => {
            let mut out = Vec::new();
            for c in compose::Entity::find().all(db).await? {
                if name_pattern_matches(pattern, &c.name)
                    || name_pattern_matches(pattern, &c.app_name)
                {
                    out.push(BatchMatch { id: c.compose_id, name: c.name, app_name: c.app_name });
                }
            }
            Ok(out)
        }
        _ => Err(JobError::Other(format!(
            "unknown batch kind '{kind}' (expected application or compose)"
        ))),
    }
}

/// Cancel a run: its queue job and every child deploy job it queued.
#[instrument(skip(db))]
pub async fn cancel_run(db: &DatabaseConnection, run_id: &str) -> JobResult<bool> {
    let Some(run) = automation_run::Entity::find_by_id(run_id.to_owned()).one(db).await? else {
        return Ok(false);
    };
    let mut job_ids: Vec<String> = Vec::new();
    if let Some(job_id) = &run.job_id {
        job_ids.push(job_id.clone());
    }
    fn collect(value: &serde_json::Value, out: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (k, v) in map {
                    if k == "job_id" {
                        if let Some(s) = v.as_str() {
                            out.push(s.to_owned());
                        }
                    } else {
                        collect(v, out);
                    }
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    collect(item, out);
                }
            }
            _ => {}
        }
    }
    if let Some(results) = &run.stage_results {
        collect(results, &mut job_ids);
    }
    if job_ids.is_empty() {
        set_run_status(db, run_id, "cancelled", None, Some("cancelled before it started"), None)
            .await;
        return Ok(true);
    }
    let mut models = Vec::new();
    for id in &job_ids {
        if let Ok(Some(m)) = crate::queue::find_job(db, id).await {
            models.push(m);
        }
    }
    crate::queue::cancel_jobs(db, models).await.map_err(|e| JobError::Other(e.to_string()))?;
    Ok(true)
}

// ---------------------------------------------------------------------------
// Procedure execution
// ---------------------------------------------------------------------------

async fn wait_child_job(
    db: &DatabaseConnection,
    job_id: &str,
    cancel: &CancelScope,
) -> JobResult<JobStatus> {
    loop {
        cancel.check()?;
        let Some(job) =
            crate::queue::find_job(db, job_id).await.map_err(|e| JobError::Other(e.to_string()))?
        else {
            return Err(JobError::Other(format!("child job {job_id} vanished")));
        };
        match job.status {
            JobStatus::Queued | JobStatus::Running | JobStatus::CancelRequested => {
                if job.status == JobStatus::CancelRequested {
                    // The child was asked to stop; keep watching until it lands.
                }
                tokio::time::sleep(CHILD_POLL).await;
            }
            terminal => return Ok(terminal),
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_step(
    db: DatabaseConnection,
    step: ProcedureStep,
    data_dir: String,
    api_url: Option<String>,
    actor_user_id: Option<String>,
    cancel: &CancelScope,
) -> StepOutcome {
    let label = step.label_or(&step.kind);
    let fail = |error: String, output: Option<String>| StepOutcome {
        label: label.clone(),
        status: "failed".into(),
        job_ids: Vec::new(),
        run_id: None,
        output,
        error: Some(error),
    };
    match step.kind.as_str() {
        "deploy_application" | "deploy_compose" => {
            let is_app = step.kind == "deploy_application";
            let targets: Vec<(TransferResourceKind, String, String)> = if let Some(id) =
                step.application_id.as_deref().filter(|s| !s.is_empty())
            {
                vec![(TransferResourceKind::Application, id.to_owned(), id.to_owned())]
            } else if let Some(id) = step.compose_id.as_deref().filter(|s| !s.is_empty()) {
                vec![(TransferResourceKind::Compose, id.to_owned(), id.to_owned())]
            } else if let Some(pattern) = step.name_pattern.as_deref() {
                // Patterns expand here, at run time, so the batch
                // acts on what matches when it runs.
                match preview_batch(&db, if is_app { "application" } else { "compose" }, pattern)
                    .await
                {
                    Ok(matches) => matches
                        .into_iter()
                        .map(|m| {
                            (
                                if is_app {
                                    TransferResourceKind::Application
                                } else {
                                    TransferResourceKind::Compose
                                },
                                m.id,
                                m.app_name,
                            )
                        })
                        .collect(),
                    Err(e) => return fail(e.to_string(), None),
                }
            } else {
                return fail("no target".into(), None);
            };
            let actor = actor_of(actor_user_id.as_deref(), false);
            let mut job_ids = Vec::new();
            let mut outputs = Vec::new();
            for (kind, id, display) in targets {
                let service = ServiceRef::new(kind, id);
                match crate::dependencies::queue_dependent(
                    &db,
                    &data_dir,
                    &service,
                    &[],
                    actor.clone(),
                )
                .await
                {
                    Ok((_deployment_id, job_id)) => {
                        job_ids.push(job_id.clone());
                        match wait_child_job(&db, &job_id, cancel).await {
                            Ok(JobStatus::Done) => outputs.push(format!("{display}: done")),
                            Ok(status) => {
                                return StepOutcome {
                                    label,
                                    status: "failed".into(),
                                    job_ids,
                                    run_id: None,
                                    output: Some(outputs.join("\n")),
                                    error: Some(format!("deploy of {display} ended {status}")),
                                };
                            }
                            Err(JobError::Cancelled) => {
                                return StepOutcome {
                                    label,
                                    status: "cancelled".into(),
                                    job_ids,
                                    run_id: None,
                                    output: Some(outputs.join("\n")),
                                    error: Some("cancelled".into()),
                                };
                            }
                            Err(e) => {
                                return StepOutcome {
                                    label,
                                    status: "failed".into(),
                                    job_ids,
                                    run_id: None,
                                    output: Some(outputs.join("\n")),
                                    error: Some(e.to_string()),
                                };
                            }
                        }
                    }
                    Err(e) => {
                        return StepOutcome {
                            label,
                            status: "failed".into(),
                            job_ids,
                            run_id: None,
                            output: Some(outputs.join("\n")),
                            error: Some(format!("could not queue the deploy of {display}: {e}")),
                        };
                    }
                }
            }
            StepOutcome {
                label,
                status: "done".into(),
                job_ids,
                run_id: None,
                output: Some(outputs.join("\n")),
                error: None,
            }
        }
        "deploy_database" => {
            let (Some(engine_slug), Some(id)) =
                (step.database_type.as_deref(), step.database_id.as_deref())
            else {
                return fail(
                    "a deploy_database step needs database_type and database_id".into(),
                    None,
                );
            };
            let Some(engine) = oxploy_infra::databases::Engine::parse(engine_slug) else {
                return fail(format!("unknown database engine '{engine_slug}'"), None);
            };
            let kind = match engine {
                oxploy_infra::databases::Engine::Postgres => TransferResourceKind::Postgres,
                oxploy_infra::databases::Engine::Mysql => TransferResourceKind::Mysql,
                oxploy_infra::databases::Engine::Mariadb => TransferResourceKind::Mariadb,
                oxploy_infra::databases::Engine::Mongo => TransferResourceKind::Mongo,
                oxploy_infra::databases::Engine::Redis => TransferResourceKind::Redis,
                oxploy_infra::databases::Engine::Libsql => TransferResourceKind::Libsql,
                oxploy_infra::databases::Engine::Keydb => TransferResourceKind::Keydb,
                oxploy_infra::databases::Engine::Dragonfly => TransferResourceKind::Dragonfly,
                oxploy_infra::databases::Engine::Clickhouse => TransferResourceKind::Clickhouse,
                oxploy_infra::databases::Engine::Sqlite => TransferResourceKind::Sqlite,
                oxploy_infra::databases::Engine::Valkey => TransferResourceKind::Valkey,
                oxploy_infra::databases::Engine::Postgis => TransferResourceKind::Postgis,
                oxploy_infra::databases::Engine::Timescaledb => TransferResourceKind::Timescaledb,
                oxploy_infra::databases::Engine::Rustfs => TransferResourceKind::Rustfs,
                oxploy_infra::databases::Engine::Cassandra
                | oxploy_infra::databases::Engine::Scylladb => {
                    return fail(
                        format!(
                            "deploy steps do not queue {engine_slug} through the dependency cascade yet"
                        ),
                        None,
                    );
                }
            };
            let actor = actor_of(actor_user_id.as_deref(), false);
            let service = ServiceRef::new(kind, id.to_owned());
            match crate::dependencies::queue_dependent(&db, &data_dir, &service, &[], actor).await {
                Ok((_deployment_id, job_id)) => match wait_child_job(&db, &job_id, cancel).await {
                    Ok(JobStatus::Done) => StepOutcome {
                        label,
                        status: "done".into(),
                        job_ids: vec![job_id],
                        run_id: None,
                        output: None,
                        error: None,
                    },
                    Ok(status) => StepOutcome {
                        label,
                        status: "failed".into(),
                        job_ids: vec![job_id],
                        run_id: None,
                        output: None,
                        error: Some(format!("database deploy ended {status}")),
                    },
                    Err(e) => {
                        let cancelled = matches!(e, JobError::Cancelled);
                        StepOutcome {
                            label,
                            status: if cancelled { "cancelled" } else { "failed" }.into(),
                            job_ids: vec![job_id],
                            run_id: None,
                            output: None,
                            error: Some(e.to_string()),
                        }
                    }
                },
                Err(e) => fail(format!("could not queue the database deploy: {e}"), None),
            }
        }
        "run_action" => {
            let Some(action_id) = step.action_id.as_deref().filter(|s| !s.is_empty()) else {
                return fail("a run_action step needs action_id".into(), None);
            };
            match automation_action::Entity::find_by_id(action_id.to_owned()).one(&db).await {
                Ok(Some(action)) => {
                    match run_scripted_action(&db, &action, None, api_url.as_deref(), cancel).await
                    {
                        Ok(outcome) => {
                            let ok = outcome.exit_code == Some(0) && outcome.error.is_none();
                            StepOutcome {
                                label,
                                status: if ok {
                                    "done"
                                } else if cancel.is_stopped() {
                                    "cancelled"
                                } else {
                                    "failed"
                                }
                                .into(),
                                job_ids: Vec::new(),
                                run_id: Some(outcome.run_id),
                                output: Some(outcome.output),
                                error: outcome.error,
                            }
                        }
                        Err(e) => fail(e.to_string(), None),
                    }
                }
                Ok(None) => fail(format!("action {action_id} not found"), None),
                Err(e) => fail(e.to_string(), None),
            }
        }
        "run_repo" => {
            let Some(repo_id) = step.repo_id.as_deref().filter(|s| !s.is_empty()) else {
                return fail("a run_repo step needs repo_id".into(), None);
            };
            match automation_repo::Entity::find_by_id(repo_id.to_owned()).one(&db).await {
                Ok(Some(repo)) => {
                    match run_repo_resource(&db, &repo, None, &data_dir, cancel).await {
                        Ok(outcome) => StepOutcome {
                            label,
                            status: if outcome.error.is_none() { "done" } else { "failed" }.into(),
                            job_ids: Vec::new(),
                            run_id: Some(outcome.run_id),
                            output: Some(outcome.output),
                            error: outcome.error,
                        },
                        Err(e) => fail(e.to_string(), None),
                    }
                }
                Ok(None) => fail(format!("repo {repo_id} not found"), None),
                Err(e) => fail(e.to_string(), None),
            }
        }
        "command" => {
            let Some(command) = step.command.as_deref().filter(|s| !s.trim().is_empty()) else {
                return fail("a command step needs command".into(), None);
            };
            let command = command.to_owned();
            match ServerContext::resolve(&db, step.server_id.as_deref()).await {
                Ok(ctx) => {
                    let exec = ctx.executor().exec(&command);
                    tokio::select! {
                        result = exec => match result {
                            Ok(out) => {
                                let output = format!("{}{}", out.stdout, out.stderr);
                                if out.exit_code == 0 {
                                    StepOutcome { label, status: "done".into(), job_ids: Vec::new(), run_id: None, output: Some(output), error: None }
                                } else {
                                    StepOutcome { label, status: "failed".into(), job_ids: Vec::new(), run_id: None, output: Some(output), error: Some(format!("command exited {}", out.exit_code)) }
                                }
                            }
                            Err(e) => fail(e.to_string(), None),
                        },
                        () = cancel.stopped() => StepOutcome {
                            label, status: "cancelled".into(), job_ids: Vec::new(), run_id: None, output: None, error: Some("cancelled".into()),
                        },
                    }
                }
                Err(e) => fail(e.to_string(), None),
            }
        }
        other => fail(format!("unknown step kind '{other}'"), None),
    }
}

/// Run a procedure (or batch) job to its end.
#[instrument(skip(db, payload, cancel))]
pub async fn run_procedure(
    db: &DatabaseConnection,
    payload: ProcedureJob,
    cancel: &CancelScope,
) -> JobResult<serde_json::Value> {
    let run_id = payload.run_id.clone();
    set_run_status(db, &run_id, "running", None, None, None).await;

    let stages: Vec<Vec<ProcedureStep>> = if let Some(steps) = &payload.steps {
        steps.clone()
    } else if let (Some(kind), Some(pattern)) = (&payload.batch_kind, &payload.batch_pattern) {
        vec![vec![ProcedureStep {
            kind: if kind == "compose" {
                "deploy_compose".into()
            } else {
                "deploy_application".into()
            },
            label: Some(format!("batch {kind} by pattern '{pattern}'")),
            name_pattern: Some(pattern.clone()),
            ..Default::default()
        }]]
    } else if let Some(procedure_id) = &payload.procedure_id {
        let Some(procedure) =
            automation_procedure::Entity::find_by_id(procedure_id.clone()).one(db).await?
        else {
            set_run_status(db, &run_id, "failed", None, Some("procedure not found"), None).await;
            return Err(JobError::NotFound {
                resource_type: "procedure".into(),
                id: procedure_id.clone(),
            });
        };
        serde_json::from_value(procedure.stages)
            .map_err(|e| JobError::Other(format!("the procedure's stages are not readable: {e}")))?
    } else {
        set_run_status(db, &run_id, "failed", None, Some("no procedure or batch named"), None)
            .await;
        return Err(JobError::Other("the job names no procedure".into()));
    };

    let mut stage_results: Vec<Vec<StepOutcome>> = Vec::new();
    for (stage_index, stage) in stages.iter().enumerate() {
        if let Err(e) = cancel.check() {
            let cancelled = matches!(e, JobError::Cancelled);
            set_run_status(
                db,
                &run_id,
                if cancelled { "cancelled" } else { "failed" },
                None,
                Some(&e.to_string()),
                Some(serde_json::to_value(&stage_results).unwrap_or_default()),
            )
            .await;
            return Err(e);
        }
        // Parallel within the stage (AUT-001): every step of the stage
        // is started, and the stage ends only when all of them have.
        let mut pending = Vec::with_capacity(stage.len());
        for step in stage {
            pending.push(Box::pin(run_step(
                db.clone(),
                step.clone(),
                payload.data_dir.clone(),
                payload.api_url.clone(),
                payload.actor_user_id.clone(),
                cancel,
            )));
        }
        let outcomes = futures::future::join_all(pending).await;
        let failed = outcomes.iter().find(|o| o.status != "done").map(|o| {
            (o.label.clone(), o.error.clone().unwrap_or_else(|| "step failed".to_owned()))
        });
        let all_output: String = outcomes
            .iter()
            .filter_map(|o| o.output.as_ref().map(|text| format!("{}: {text}", o.label)))
            .collect::<Vec<_>>()
            .join("\n");
        let cancelled = outcomes.iter().any(|o| o.status == "cancelled") || cancel.is_stopped();
        if let Some((bad_label, error)) = failed {
            stage_results.push(outcomes);
            set_run_status(
                db,
                &run_id,
                if cancelled { "cancelled" } else { "failed" },
                Some(&all_output),
                Some(&format!("stage {} step '{}' failed: {error}", stage_index + 1, bad_label)),
                Some(serde_json::to_value(&stage_results).unwrap_or_default()),
            )
            .await;
            if cancelled {
                return Err(JobError::Cancelled);
            }
            return Err(JobError::Other(format!(
                "stage {} step '{}' failed: {error}",
                stage_index + 1,
                bad_label
            )));
        }
        stage_results.push(outcomes);
        set_run_status(
            db,
            &run_id,
            "running",
            Some(&all_output),
            None,
            Some(serde_json::to_value(&stage_results).unwrap_or_default()),
        )
        .await;
    }

    set_run_status(
        db,
        &run_id,
        "done",
        None,
        None,
        Some(serde_json::to_value(&stage_results).unwrap_or_default()),
    )
    .await;
    Ok(serde_json::json!({ "run_id": run_id, "stages": stage_results.len() }))
}

// ---------------------------------------------------------------------------
// Scripted actions (P20.S02)
// ---------------------------------------------------------------------------

/// What a scripted action (or repo) run produced.
#[derive(Debug, Clone)]
pub struct ScriptOutcome {
    /// The run row.
    pub run_id: String,
    /// Captured output.
    pub output: String,
    /// Exit code, when the process reported one.
    pub exit_code: Option<i32>,
    /// Why it failed (non-zero exit, timeout, infra error), when it did.
    pub error: Option<String>,
}

/// The small generated client prepended to a Python action script (D-24).
///
/// `client.get/post/patch/delete(path, body)` call the panel at
/// `OXPLOY_API_URL` with the run's token and return parsed JSON.
/// Standard library only, so the image needs no installs.
pub const PYTHON_CLIENT_HELPER: &str = r#"
import json as _json, urllib.request as _urlreq, urllib.error as _urlerr, os as _os
class _Client:
    def _call(self, method, path, body=None):
        url = _os.environ["OXPLOY_API_URL"].rstrip("/") + path
        data = None if body is None else _json.dumps(body).encode()
        req = _urlreq.Request(url, data=data, method=method)
        req.add_header("Authorization", "Bearer " + _os.environ["OXPLOY_TOKEN"])
        req.add_header("Content-Type", "application/json")
        try:
            with _urlreq.urlopen(req, timeout=120) as resp:
                raw = resp.read().decode()
                return _json.loads(raw) if raw else None
        except _urlerr.HTTPError as e:
            raise RuntimeError(f"{method} {path} -> {e.code}: {e.read().decode()}")
    def get(self, path): return self._call("GET", path)
    def post(self, path, body=None): return self._call("POST", path, body)
    def patch(self, path, body=None): return self._call("PATCH", path, body)
    def delete(self, path): return self._call("DELETE", path)
client = _Client()
api = client
"#;

/// The container image a runtime runs in when the action names none (D-24).
#[must_use]
pub fn default_image(runtime: &str) -> &'static str {
    match runtime {
        "sh" => "alpine:3.20",
        _ => "python:3.12-alpine",
    }
}

/// Parse a Docker memory limit (`256m`, `1g`, plain bytes) to bytes.
#[must_use]
pub fn parse_memory_limit(raw: &str) -> Option<i64> {
    let raw = raw.trim().to_ascii_lowercase();
    let (digits, mult) = raw.strip_suffix('g').map_or_else(
        || {
            raw.strip_suffix('m').map_or_else(
                || raw.strip_suffix('k').map_or((raw.as_str(), 1), |rest| (rest, 1024)),
                |rest| (rest, 1024 * 1024),
            )
        },
        |rest| (rest, 1024 * 1024 * 1024),
    );
    let value: f64 = digits.parse().ok()?;
    if value <= 0.0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    Some((value * f64::from(mult)) as i64)
}

/// Parse a CPU limit (`0.5`, `2`) into Docker nano-CPUs.
#[must_use]
pub fn parse_cpu_limit(raw: &str) -> Option<i64> {
    let value: f64 = raw.trim().parse().ok()?;
    if value <= 0.0 {
        return None;
    }
    #[allow(clippy::cast_possible_truncation)]
    Some((value * 1_000_000_000.0) as i64)
}

struct ScopedToken {
    api_key_id: String,
    raw: String,
}

/// Mint the short-lived token a script runs with: the action owner's
/// key, scoped `read`/`write`/`deploy` (never `root`), expiring just
/// after the run's hard limit. The owner's own permissions still gate
/// every call, so the script cannot reach beyond its user.
async fn mint_scoped_token(
    db: &DatabaseConnection,
    action: &automation_action::Model,
    run_id: &str,
    timeout_secs: i32,
) -> JobResult<ScopedToken> {
    let raw = oxploy_auth::api_key::generate_api_key("oxploy")
        .map_err(|e| JobError::Other(format!("could not mint the run token: {e}")))?;
    let key_hash = oxploy_auth::api_key::hash_api_key(&raw);
    let body = raw.strip_prefix("oxploy_").unwrap_or(&raw);
    let prefix: String = body.chars().take(8).collect();
    let id = generate_id();
    let now_naive = chrono::Utc::now().naive_utc();
    let ttl = i64::from(timeout_secs.max(30)) + 120;
    let expires_at = now_naive + chrono::Duration::try_seconds(ttl).unwrap_or_default();
    oxploy_infra::db::entities::api_key::Entity::insert(
        oxploy_infra::db::entities::api_key::ActiveModel {
            id: Set(id.clone()),
            name: Set(Some(format!("automation-run-{run_id}"))),
            start: Set(Some(prefix.clone())),
            prefix: Set(Some(prefix)),
            key: Set(key_hash),
            config_id: Set("default".to_owned()),
            reference_id: Set(action.owner_user_id.clone()),
            refill_interval: Set(None),
            refill_amount: Set(None),
            last_refill_at: Set(None),
            enabled: Set(Some(true)),
            rate_limit_enabled: Set(Some(false)),
            rate_limit_time_window: Set(None),
            rate_limit_max: Set(None),
            request_count: Set(Some(0)),
            remaining: Set(None),
            last_request: Set(None),
            expires_at: Set(Some(expires_at)),
            created_at: Set(now_naive),
            updated_at: Set(now_naive),
            permissions: Set(None),
            metadata: Set(None),
            scopes: Set(Some(serde_json::json!(["read", "write", "deploy"]))),
            legacy_root_warning: Set(false),
            limit_projects: Set(None),
            limit_services: Set(None),
            expiration_warning_sent_at: Set(None),
        },
    )
    .exec(db)
    .await
    .map_err(JobError::Database)?;
    Ok(ScopedToken { api_key_id: id, raw })
}

async fn revoke_token(db: &DatabaseConnection, token: &ScopedToken) {
    let _ = oxploy_infra::db::entities::api_key::Entity::delete_by_id(token.api_key_id.clone())
        .exec(db)
        .await;
}

/// Run a scripted action in an isolated, limited container (AUT-003).
#[instrument(skip(db, action, cancel), fields(action_id = %action.id))]
pub async fn run_scripted_action(
    db: &DatabaseConnection,
    action: &automation_action::Model,
    run_id: Option<&str>,
    api_url: Option<&str>,
    cancel: &CancelScope,
) -> JobResult<ScriptOutcome> {
    let run_id = match run_id {
        Some(id) => id.to_owned(),
        None => {
            new_run(db, "action", None, Some(&action.id), None, None, Some(&action.owner_user_id))
                .await?
        }
    };
    set_run_status(db, &run_id, "running", None, None, None).await;

    let outcome = run_scripted_inner(db, action, &run_id, api_url, cancel).await;
    match &outcome {
        Ok(o) if o.error.is_none() => {
            set_run_status(db, &run_id, "done", Some(&o.output), None, None).await;
        }
        Ok(o) => {
            let status = if cancel.is_stopped() { "cancelled" } else { "failed" };
            set_run_status(db, &run_id, status, Some(&o.output), o.error.as_deref(), None).await;
        }
        Err(e) => {
            let status = if matches!(e, JobError::Cancelled) { "cancelled" } else { "failed" };
            set_run_status(db, &run_id, status, None, Some(&e.to_string()), None).await;
        }
    }
    outcome
}

async fn run_scripted_inner(
    db: &DatabaseConnection,
    action: &automation_action::Model,
    run_id: &str,
    api_url: Option<&str>,
    cancel: &CancelScope,
) -> JobResult<ScriptOutcome> {
    cancel.check()?;
    let token = mint_scoped_token(db, action, run_id, action.timeout_secs).await?;
    let result = run_in_container(db, action, &token, api_url, cancel).await;
    // The token stops working after the run, whatever became of it.
    revoke_token(db, &token).await;
    match result {
        Ok(o) => Ok(ScriptOutcome { run_id: run_id.to_owned(), ..o }),
        Err(e) => {
            revoke_token(db, &token).await;
            Err(e)
        }
    }
}

async fn run_in_container(
    db: &DatabaseConnection,
    action: &automation_action::Model,
    token: &ScopedToken,
    api_url: Option<&str>,
    cancel: &CancelScope,
) -> JobResult<ScriptOutcome> {
    // A host-network container shares the server's loopback, where
    // `host.docker.internal` does not point; it reaches the panel at
    // 127.0.0.1 instead.
    let api_url: String = api_url
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| std::env::var("OXPLOY_API_URL").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "http://host.docker.internal:3000".to_owned());
    let api_url = if action.network.trim() == "host" {
        api_url.replace("host.docker.internal", "127.0.0.1")
    } else {
        api_url
    };
    let runtime = if action.runtime.trim().is_empty() { "python" } else { action.runtime.trim() };
    let image = action
        .image
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default_image(runtime))
        .to_owned();
    let (cmd, program) = if runtime == "sh" {
        (vec!["sh".to_owned(), "-c".to_owned(), action.script.clone()], "sh")
    } else {
        let source = format!("{PYTHON_CLIENT_HELPER}\n{}", action.script);
        (vec!["python3".to_owned(), "-c".to_owned(), source], "python3")
    };
    let _ = program;

    let ctx = ServerContext::resolve(db, None).await.map_err(JobError::Infra)?;
    let docker = ctx.docker();

    let mut env: HashMap<String, String> = HashMap::new();
    env.insert("OXPLOY_API_URL".into(), api_url);
    env.insert("OXPLOY_TOKEN".into(), token.raw.clone());
    env.insert("OXPLOY_RUN_ID".into(), String::new());

    let memory =
        action.memory_limit.as_deref().and_then(parse_memory_limit).unwrap_or(256 * 1024 * 1024);
    let nano_cpus = action.cpu_limit.as_deref().and_then(parse_cpu_limit).unwrap_or(1_000_000_000);

    let container_name =
        format!("oxploy-action-{}", generate_id().chars().take(12).collect::<String>());
    let body = bollard::models::ContainerCreateBody {
        image: Some(image.clone()),
        env: Some(env.into_iter().map(|(k, v)| format!("{k}={v}")).collect()),
        cmd: Some(cmd),
        attach_stdout: Some(true),
        attach_stderr: Some(true),
        tty: Some(false),
        host_config: Some(bollard::models::HostConfig {
            network_mode: Some(if action.network.trim() == "host" {
                "host".to_owned()
            } else {
                "bridge".to_owned()
            }),
            memory: Some(memory),
            nano_cpus: Some(nano_cpus),
            pids_limit: Some(128),
            auto_remove: Some(false),
            // host-gateway resolves host.docker.internal on bridge networks;
            // host network mode does not support extra_hosts (and does not
            // need it, the host's loopback is directly reachable).
            extra_hosts: if action.network.trim() == "host" {
                None
            } else {
                Some(vec!["host.docker.internal:host-gateway".to_owned()])
            },
            ..Default::default()
        }),
        ..Default::default()
    };

    // The image is pulled first: a fresh server has none of the runtime
    // images, and creating a container from a missing one is a 404.
    docker
        .pull_image_blocking(&image)
        .await
        .map_err(|e| JobError::Other(format!("could not pull the action image ({image}): {e}")))?;
    let container_id =
        docker.create_and_start_container_body(&container_name, body).await.map_err(|e| {
            JobError::Other(format!("could not start the action container ({image}): {e}"))
        })?;

    let timeout = Duration::from_secs(u64::try_from(action.timeout_secs.max(1)).unwrap_or(300));
    let deadline = std::time::Instant::now() + timeout;
    let mut timed_out = false;
    loop {
        if cancel.is_stopped() {
            let _ = docker.stop_container(&container_id, Some(5)).await;
            let _ = docker.container_log_tail(&container_id, 200).await;
            let _ = docker.remove_container(&container_id, true).await;
            return Err(JobError::Cancelled);
        }
        let inspected = docker.inspect_container(&container_id).await;
        let running = inspected
            .as_ref()
            .ok()
            .and_then(|i| i.state.as_ref())
            .and_then(|s| s.running)
            .unwrap_or(false);
        if !running {
            break;
        }
        if std::time::Instant::now() >= deadline {
            timed_out = true;
            let _ = docker.stop_container(&container_id, Some(5)).await;
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let exit_code = docker
        .inspect_container(&container_id)
        .await
        .ok()
        .and_then(|i| i.state.and_then(|s| s.exit_code))
        .and_then(|c| i32::try_from(c).ok());
    let output = docker.container_log_tail(&container_id, 200).await.unwrap_or_default();
    let _ = docker.remove_container(&container_id, true).await;

    if timed_out {
        return Ok(ScriptOutcome {
            run_id: String::new(),
            output: truncate(&output),
            exit_code,
            error: Some(format!("the script was killed at its {}s limit", timeout.as_secs())),
        });
    }
    let error = match exit_code {
        Some(0) | None => None,
        Some(code) => Some(format!("the script exited with code {code}")),
    };
    Ok(ScriptOutcome { run_id: String::new(), output: truncate(&output), exit_code, error })
}

/// Run an `automation_action` job.
#[instrument(skip(db, payload))]
pub async fn run_action_job(
    db: &DatabaseConnection,
    payload: ActionJob,
    cancel: &CancelScope,
) -> JobResult<serde_json::Value> {
    let Some(action) =
        automation_action::Entity::find_by_id(payload.action_id.clone()).one(db).await?
    else {
        set_run_status(db, &payload.run_id, "failed", None, Some("action not found"), None).await;
        return Err(JobError::NotFound {
            resource_type: "automation action".into(),
            id: payload.action_id,
        });
    };
    let outcome =
        run_scripted_action(db, &action, Some(&payload.run_id), payload.api_url.as_deref(), cancel)
            .await?;
    if let Some(error) = &outcome.error {
        return Err(JobError::Other(format!("{error}: {}", outcome.output)));
    }
    Ok(serde_json::json!({ "run_id": outcome.run_id, "exit_code": outcome.exit_code }))
}

// ---------------------------------------------------------------------------
// Repo resources (P20.S06)
// ---------------------------------------------------------------------------

/// Run a repo resource job.
#[instrument(skip(db, payload, cancel))]
pub async fn run_repo_job(
    db: &DatabaseConnection,
    payload: RepoJob,
    cancel: &CancelScope,
) -> JobResult<serde_json::Value> {
    let Some(repo) = automation_repo::Entity::find_by_id(payload.repo_id.clone()).one(db).await?
    else {
        set_run_status(db, &payload.run_id, "failed", None, Some("repo not found"), None).await;
        return Err(JobError::NotFound {
            resource_type: "automation repo".into(),
            id: payload.repo_id,
        });
    };
    let outcome =
        run_repo_resource(db, &repo, Some(&payload.run_id), &payload.data_dir, cancel).await?;
    if let Some(error) = &outcome.error {
        return Err(JobError::Other(format!("{error}: {}", outcome.output)));
    }
    Ok(serde_json::json!({ "run_id": outcome.run_id }))
}

/// Clone or pull `repo` on its server through `ServerContext`, then run its script there.
#[instrument(skip(db, repo, cancel), fields(repo_id = %repo.id))]
pub async fn run_repo_resource(
    db: &DatabaseConnection,
    repo: &automation_repo::Model,
    run_id: Option<&str>,
    data_dir: &str,
    cancel: &CancelScope,
) -> JobResult<ScriptOutcome> {
    let run_id = match run_id {
        Some(id) => id.to_owned(),
        None => new_run(db, "repo", None, None, Some(&repo.id), None, None).await?,
    };
    set_run_status(db, &run_id, "running", None, None, None).await;
    let outcome = run_repo_inner(db, repo, &run_id, data_dir, cancel).await;
    match &outcome {
        Ok(o) if o.error.is_none() => {
            set_run_status(db, &run_id, "done", Some(&o.output), None, None).await;
        }
        Ok(o) => {
            let status = if cancel.is_stopped() { "cancelled" } else { "failed" };
            set_run_status(db, &run_id, status, Some(&o.output), o.error.as_deref(), None).await;
        }
        Err(e) => {
            let status = if matches!(e, JobError::Cancelled) { "cancelled" } else { "failed" };
            set_run_status(db, &run_id, status, None, Some(&e.to_string()), None).await;
        }
    }
    // Record the run on the repo row.
    if let Ok(Some(model)) = automation_repo::Entity::find_by_id(repo.id.clone()).one(db).await {
        let mut active: automation_repo::ActiveModel = model.into();
        active.last_run_at = Set(Some(now()));
        let _ = active.update(db).await;
    }
    outcome
}

async fn run_repo_inner(
    db: &DatabaseConnection,
    repo: &automation_repo::Model,
    run_id: &str,
    data_dir: &str,
    cancel: &CancelScope,
) -> JobResult<ScriptOutcome> {
    cancel.check()?;
    let ctx =
        ServerContext::resolve(db, repo.server_id.as_deref()).await.map_err(JobError::Infra)?;
    let executor = ctx.executor();
    let path = repo.repo_path.as_deref().filter(|s| !s.trim().is_empty()).map_or_else(
        || format!("{}/repos/{}", data_dir.trim_end_matches('/'), repo.id),
        str::to_owned,
    );

    let exec = |command: String| {
        let executor = executor.clone();
        async move { executor.exec(&command).await }
    };

    let mut output = String::new();
    // Clone when there is no checkout yet; pull when there is.
    let probe = format!("if [ -d {}/.git ]; then echo present; fi", shell_quote(&path));
    let probe_out = tokio::time::timeout(REPO_TIMEOUT, exec(probe))
        .await
        .map_err(|_| JobError::Other("timed out checking the repo checkout".into()))?
        .map_err(JobError::Infra)?;
    if probe_out.stdout.trim() == "present" {
        let pull = repo
            .branch
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map_or_else(
                || format!("git -C {} pull --ff-only", shell_quote(&path)),
                |branch| {
                    format!(
                        "git -C {} fetch origin {} && git -C {} checkout {} && git -C {} pull --ff-only origin {}",
                        shell_quote(&path),
                        shell_quote(branch),
                        shell_quote(&path),
                        shell_quote(branch),
                        shell_quote(&path),
                        shell_quote(branch)
                    )
                },
            );
        let out = exec_with_cancel(exec(pull), cancel, "pull").await?;
        output.push_str(&out.stdout);
        output.push_str(&out.stderr);
        if out.exit_code != 0 {
            return Ok(ScriptOutcome {
                run_id: run_id.to_owned(),
                output: truncate(&output),
                exit_code: Some(out.exit_code),
                error: Some(format!("git pull failed with exit code {}", out.exit_code)),
            });
        }
    } else {
        let clone = repo.branch.as_deref().filter(|s| !s.trim().is_empty()).map_or_else(
            || {
                format!(
                    "mkdir -p {} && git clone {} {}",
                    shell_quote(&parent_dir(&path)),
                    shell_quote(&repo.git_url),
                    shell_quote(&path)
                )
            },
            |branch| {
                format!(
                    "mkdir -p {} && git clone --branch {} --single-branch {} {}",
                    shell_quote(&parent_dir(&path)),
                    shell_quote(branch),
                    shell_quote(&repo.git_url),
                    shell_quote(&path)
                )
            },
        );
        let out = exec_with_cancel(exec(clone), cancel, "clone").await?;
        output.push_str(&out.stdout);
        output.push_str(&out.stderr);
        if out.exit_code != 0 {
            return Ok(ScriptOutcome {
                run_id: run_id.to_owned(),
                output: truncate(&output),
                exit_code: Some(out.exit_code),
                error: Some(format!("git clone failed with exit code {}", out.exit_code)),
            });
        }
    }

    if !repo.script.trim().is_empty() {
        let run = format!("cd {} && {}", shell_quote(&path), repo.script);
        let out = exec_with_cancel(exec(run), cancel, "script").await?;
        output.push_str(&out.stdout);
        output.push_str(&out.stderr);
        if out.exit_code != 0 {
            return Ok(ScriptOutcome {
                run_id: run_id.to_owned(),
                output: truncate(&output),
                exit_code: Some(out.exit_code),
                error: Some(format!("the repo script failed with exit code {}", out.exit_code)),
            });
        }
    }
    Ok(ScriptOutcome {
        run_id: run_id.to_owned(),
        output: truncate(&output),
        exit_code: Some(0),
        error: None,
    })
}

fn parent_dir(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((parent, _)) if !parent.is_empty() => parent.to_owned(),
        _ => ".".to_owned(),
    }
}

async fn exec_with_cancel<Fut>(
    work: Fut,
    cancel: &CancelScope,
    what: &str,
) -> JobResult<oxploy_infra::process::ProcessOutput>
where
    Fut: std::future::Future<
            Output = Result<oxploy_infra::process::ProcessOutput, oxploy_infra::error::InfraError>,
        >,
{
    tokio::select! {
        result = work => result.map_err(JobError::Infra),
        () = cancel.stopped() => Err(JobError::Cancelled),
        () = tokio::time::sleep(REPO_TIMEOUT) => {
            Err(JobError::Other(format!("the repo {what} timed out")))
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    #[test]
    fn automation_memory_and_cpu_limits_parse() {
        use super::{parse_cpu_limit, parse_memory_limit};
        assert_eq!(parse_memory_limit("256m"), Some(256 * 1024 * 1024));
        assert_eq!(parse_memory_limit("1g"), Some(1024 * 1024 * 1024));
        assert_eq!(parse_memory_limit("1024"), Some(1024));
        assert_eq!(parse_memory_limit("bogus"), None);
        assert_eq!(parse_cpu_limit("0.5"), Some(500_000_000));
        assert_eq!(parse_cpu_limit("2"), Some(2_000_000_000));
        assert_eq!(parse_cpu_limit("0"), None);
    }
}
