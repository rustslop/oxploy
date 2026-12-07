//! The history of the runs of a schedule (OBS-022): a row in
//! `schedule_execution` for each, written when the run starts and finished
//! when the run ends, with what the command wrote cut at a limit.
//!
//! The scheduler's dispatch is the one caller: [`start`] before the command
//! runs and [`finish`] after, so every run its cron fired for has a row. A
//! schedule keeps its newest [`KEEP_PER_SCHEDULE`] runs.

use oxploy_infra::db::entities::{enums::ScheduleExecutionStatus, schedule_execution};
use oxploy_infra::db::services::core::generate_id;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder,
    QuerySelect, Set,
};
use time::OffsetDateTime;
use tracing::instrument;

use crate::JobResult;

/// How much of what a run wrote its row keeps: the first 64 KiB of stdout,
/// then the first 64 KiB of stderr.
pub const OUTPUT_LIMIT_BYTES: usize = 64 * 1024;

/// How many runs a schedule keeps. The older ones are deleted when the next
/// one ends.
pub const KEEP_PER_SCHEDULE: u64 = 100;

/// How many runs [`list`] answers at most.
pub const LIST_LIMIT: u64 = 200;

/// What the run of the command of a schedule did.
#[derive(Debug, Default)]
pub struct RunOutput {
    /// What the command wrote to its standard output.
    pub stdout: String,
    /// What the command wrote to its standard error.
    pub stderr: String,
    /// How the command ended. `None` where no command ran.
    pub exit_code: Option<i32>,
    /// Why the run failed or did nothing, in the panel's words, where it
    /// failed without an exit code saying so.
    pub error: Option<String>,
    /// The deployment whose log the run writes, where it made one.
    pub deployment_id: Option<String>,
}

impl RunOutput {
    /// A run that ran no command, for the reason given.
    pub fn without_a_command(error: impl Into<String>) -> Self {
        Self { error: Some(error.into()), ..Self::default() }
    }
}

/// `output` cut to its first [`OUTPUT_LIMIT_BYTES`] bytes, on a boundary of
/// a character, with a line that says it was cut.
#[must_use]
pub fn truncate_output(output: &str) -> String {
    if output.len() <= OUTPUT_LIMIT_BYTES {
        return output.to_owned();
    }
    let mut end = OUTPUT_LIMIT_BYTES;
    while !output.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[... output truncated at {OUTPUT_LIMIT_BYTES} bytes ...]", &output[..end])
}

/// What a run wrote, each stream cut at the limit: its stdout, and after a
/// line that names it its stderr, where it wrote any.
fn written_of(output: &RunOutput) -> String {
    let stdout = truncate_output(&output.stdout);
    if output.stderr.is_empty() {
        return stdout;
    }
    format!("{stdout}\n[stderr]\n{}", truncate_output(&output.stderr))
}

/// The row of a run that started.
#[derive(Debug)]
pub struct StartedRun {
    /// The id of the row.
    pub id: String,
}

/// Write the row of a run that starts now.
///
/// # Errors
///
/// Returns the database error where the row cannot be written. The run goes
/// on all the same: before this table a run had no row.
#[instrument(skip_all, fields(schedule_id))]
pub async fn start(db: &DatabaseConnection, schedule_id: &str) -> JobResult<StartedRun> {
    let row = schedule_execution::ActiveModel {
        schedule_execution_id: Set(generate_id()),
        schedule_id: Set(schedule_id.to_owned()),
        deployment_id: Set(None),
        status: Set(ScheduleExecutionStatus::Running),
        output: Set(None),
        error: Set(None),
        exit_code: Set(None),
        started_at: Set(OffsetDateTime::now_utc()),
        finished_at: Set(None),
    };
    let row = row.insert(db).await?;
    Ok(StartedRun { id: row.schedule_execution_id })
}

/// Finish the row of a run that ended: with what it wrote, cut at the
/// limit, how it ended, and the deployment it made.
///
/// A run that ended with an error of the panel, and not with an exit code,
/// is failed with that error and keeps nothing it wrote.
#[instrument(skip_all, fields(execution_id = %run.id))]
pub async fn finish(
    db: &DatabaseConnection,
    run: &StartedRun,
    output: Result<&RunOutput, &crate::JobError>,
) -> JobResult<()> {
    let Some(found) = schedule_execution::Entity::find_by_id(run.id.clone()).one(db).await? else {
        return Err(crate::JobError::Other(format!(
            "the run {} is no longer in the history",
            run.id
        )));
    };
    let schedule_id = found.schedule_id.clone();
    let mut row: schedule_execution::ActiveModel = found.into();

    let (status, written, exit_code, error, deployment_id) = match output {
        Ok(output) => {
            let failed = output.exit_code != Some(0) || output.error.is_some();
            let status = if failed {
                ScheduleExecutionStatus::Failed
            } else {
                ScheduleExecutionStatus::Success
            };
            (
                status,
                Some(written_of(output)),
                output.exit_code,
                output.error.clone(),
                output.deployment_id.clone(),
            )
        }
        Err(error) => (ScheduleExecutionStatus::Failed, None, None, Some(error.to_string()), None),
    };
    row.status = Set(status);
    row.output = Set(written);
    row.exit_code = Set(exit_code);
    row.error = Set(error);
    row.deployment_id = Set(deployment_id);
    row.finished_at = Set(Some(OffsetDateTime::now_utc()));
    row.update(db).await?;
    prune(db, &schedule_id).await
}

/// Delete the runs of the schedule beyond the newest [`KEEP_PER_SCHEDULE`].
async fn prune(db: &DatabaseConnection, schedule_id: &str) -> JobResult<()> {
    let older: Vec<String> = schedule_execution::Entity::find()
        .select_only()
        .column(schedule_execution::Column::ScheduleExecutionId)
        .filter(schedule_execution::Column::ScheduleId.eq(schedule_id))
        .order_by_desc(schedule_execution::Column::StartedAt)
        .offset(KEEP_PER_SCHEDULE)
        .into_tuple::<String>()
        .all(db)
        .await?;
    if !older.is_empty() {
        schedule_execution::Entity::delete_many()
            .filter(schedule_execution::Column::ScheduleExecutionId.is_in(older))
            .exec(db)
            .await?;
    }
    Ok(())
}

/// The runs of a schedule, newest first, at most [`LIST_LIMIT`] of them.
///
/// # Errors
///
/// Returns the database error where the read fails.
#[instrument(skip_all, fields(schedule_id))]
pub async fn list(
    db: &DatabaseConnection,
    schedule_id: &str,
) -> JobResult<Vec<schedule_execution::Model>> {
    Ok(schedule_execution::Entity::find()
        .filter(schedule_execution::Column::ScheduleId.eq(schedule_id))
        .order_by_desc(schedule_execution::Column::StartedAt)
        .limit(LIST_LIMIT)
        .all(db)
        .await?)
}
