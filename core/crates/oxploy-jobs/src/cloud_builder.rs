//! On-demand cloud builders (BLD-022, P05.S14).
//!
//! A build may name a builder that is a cloud provider instead of a server.
//! A run of such a build asks the provider for an instance, connects to it
//! through a [`ServerContext`], builds, and terminates the instance.
//!
//! The instance is always terminated, because the panel knows of it before
//! it exists. [`CloudSession::start`] writes a row of `cloud_builder_instance`
//! first, as `starting`, and only then asks for the instance. When the run
//! ends, however it ends, the row is asked to terminate and becomes
//! `terminated` once the provider confirms it. A run that stops before that
//! leaves its row as it is, and [`terminate_leftovers`] picks it up. It runs
//! before the panel accepts a request or starts a worker, where no run is
//! live and every instance that is left is ended, and then in each sweep of
//! the worker pool, after the jobs whose worker stopped are found. An
//! instance is live only while its job is held at the attempt that asked for
//! it, so the look also ends what a run could not: a row that stays
//! `terminating` until a sweep says it is `terminated`.
//!
//! A run asks for its instance with a client token, and when the provider
//! does not say which instance it started, the token says: a call that
//! failed after the instance was granted is still terminated.

use std::sync::Arc;
use std::time::{Duration, Instant};

use oxploy_domain::cloud_builder::{AwsBuilder, AwsCredentials, ServerBuilder};
use oxploy_infra::cloud::{
    AwsEc2, CloudInstance, CloudProvider, InstanceSpec, LeasedInstance, StartInstance,
};
use oxploy_infra::db::entities::builder;
use oxploy_infra::db::entities::cloud_builder_instance as lease;
use oxploy_infra::db::entities::enums::{BuilderTypeEnum, CloudInstanceStatus, JobStatus};
use oxploy_infra::db::entities::job;
use oxploy_infra::db::services::core::generate_id;
use oxploy_infra::db::services::infra::{find_builder_by_id, find_ssh_key_by_id};
use oxploy_infra::process::ProcessExecutor as _;
use oxploy_infra::server::ServerContext;
use oxploy_infra::ssh::SshClient;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder, Set,
};
use time::OffsetDateTime;
use tracing::{error, info, instrument};

use crate::JobError;
use crate::JobResult;
use crate::cancel::CancelScope;
use crate::deploy::append_log;

/// How long a run waits for the instance to answer on SSH. The AMI's user
/// data runs first, which may install what the build needs.
const SSH_WAIT: Duration = Duration::from_secs(600);

/// How long a run waits for the instance's Docker daemon to answer.
const DOCKER_WAIT: Duration = Duration::from_secs(180);

/// How often a run asks again while it waits.
const RETRY_EVERY: Duration = Duration::from_secs(5);

/// What a run of a build on a cloud builder is.
#[derive(Debug, Clone, Copy)]
pub struct CloudRun<'a> {
    /// The id of the job of the run.
    pub job_id: &'a str,
    /// Which run of that job, as the job counts its attempts from one.
    pub attempt: i32,
    /// The builder the build names.
    pub builder: &'a builder::Model,
    /// The run's log.
    pub log: Option<&'a str>,
}

/// The server a server builder builds on.
pub fn server_of(row: &builder::Model) -> JobResult<String> {
    let server: ServerBuilder = serde_json::from_value(row.config.clone()).map_err(|e| {
        JobError::Other(format!("the settings of builder \"{}\" cannot be read: {e}", row.name))
    })?;
    Ok(server.server_id)
}

/// The EC2 settings of an AWS builder.
pub fn aws_settings_of(row: &builder::Model) -> JobResult<AwsBuilder> {
    let aws: AwsBuilder = serde_json::from_value(row.config.clone()).map_err(|e| {
        JobError::Other(format!("the settings of builder \"{}\" cannot be read: {e}", row.name))
    })?;
    Ok(aws)
}

/// The provider a cloud builder starts instances with.
///
/// # Errors
///
/// [`JobError::Other`] when the builder is of no cloud kind, when it has no
/// keys, or when they cannot be read.
pub fn provider_of(row: &builder::Model) -> JobResult<Arc<dyn CloudProvider>> {
    if row.builder_type != BuilderTypeEnum::Aws {
        return Err(JobError::Other(format!(
            "builder \"{}\" is a {}, and starts no cloud instance",
            row.name, row.builder_type
        )));
    }
    let stored =
        row.credentials.as_deref().filter(|stored| !stored.is_empty()).ok_or_else(|| {
            JobError::Other(format!(
                "builder \"{}\" has no keys to ask EC2 with; write them on the builder",
                row.name
            ))
        })?;
    let plain = crate::secrets::decrypt_stored(stored).map_err(|e| {
        JobError::Other(format!("the keys of builder \"{}\" cannot be read: {e}", row.name))
    })?;
    let credentials: AwsCredentials = serde_json::from_str(&plain).map_err(|e| {
        JobError::Other(format!("the keys of builder \"{}\" cannot be read: {e}", row.name))
    })?;
    let provider = AwsEc2::new(credentials).map_err(JobError::Infra)?;
    Ok(Arc::new(provider))
}

/// The token a run asks for its instance with.
fn token_of(lease_id: &str) -> String {
    format!("oxploy-{lease_id}")
}

async fn say(log: Option<&str>, line: &str) {
    append_log(&log.map(str::to_owned), line).await;
}

async fn write(
    db: &DatabaseConnection,
    row: &lease::Model,
    status: CloudInstanceStatus,
    error: Option<String>,
) -> JobResult<()> {
    let mut active: lease::ActiveModel = row.clone().into();
    active.status = Set(status);
    active.error = Set(error);
    if status == CloudInstanceStatus::Terminated {
        active.terminated_at = Set(Some(OffsetDateTime::now_utc()));
    }
    active.update(db).await.map_err(JobError::Database)?;
    Ok(())
}

/// The row that says a run is about to ask for an instance.
async fn record_start(
    db: &DatabaseConnection,
    run: &CloudRun<'_>,
    region: &str,
) -> JobResult<lease::Model> {
    lease::ActiveModel {
        lease_id: Set(generate_id()),
        job_id: Set(run.job_id.to_owned()),
        attempt: Set(run.attempt),
        builder_id: Set(run.builder.builder_id.clone()),
        builder_name: Set(run.builder.name.clone()),
        region: Set(region.to_owned()),
        cloud_instance_id: Set(None),
        address: Set(None),
        status: Set(CloudInstanceStatus::Starting),
        created_at: Set(OffsetDateTime::now_utc()),
        terminated_at: Set(None),
        error: Set(None),
    }
    .insert(db)
    .await
    .map_err(JobError::Database)
}

/// The row that says which instance the provider started.
async fn record_up(
    db: &DatabaseConnection,
    row: &lease::Model,
    instance: &CloudInstance,
) -> JobResult<()> {
    let mut active: lease::ActiveModel = row.clone().into();
    active.cloud_instance_id = Set(Some(instance.id.clone()));
    active.address = Set(Some(instance.address.clone()));
    active.status = Set(CloudInstanceStatus::Up);
    active.update(db).await.map_err(JobError::Database)?;
    Ok(())
}

/// Ask the provider to terminate the instance of `row`, and write what it
/// answered. The row is `terminating` while the provider has not confirmed.
///
/// `cloud_instance_id` is `None` when the provider never said which instance
/// it started: it is then found by the token the run asked with.
async fn terminate(
    db: &DatabaseConnection,
    provider: &dyn CloudProvider,
    row: &lease::Model,
    cloud_instance_id: Option<&str>,
    aws: &AwsBuilder,
    log: Option<&str>,
) -> JobResult<()> {
    write(db, row, CloudInstanceStatus::Terminating, row.error.clone()).await?;
    let token = token_of(&row.lease_id);
    let spec = InstanceSpec::from(aws);
    let leased = LeasedInstance {
        client_token: &token,
        cloud_instance_id: cloud_instance_id.or(row.cloud_instance_id.as_deref()),
        spec: &spec,
    };
    let named = leased.cloud_instance_id.unwrap_or(&token).to_owned();
    say(log, &format!("Terminating cloud instance {named}")).await;
    match provider.terminate(&leased).await {
        Ok(()) => {
            write(db, row, CloudInstanceStatus::Terminated, None).await?;
            info!(
                lease_id = %row.lease_id,
                instance = %named,
                region = %row.region,
                "a cloud builder instance is terminated"
            );
            say(log, &format!("Cloud instance {named} is terminated")).await;
            Ok(())
        }
        Err(e) => {
            let message = e.to_string();
            write(db, row, CloudInstanceStatus::Terminating, Some(message.clone())).await?;
            error!(
                lease_id = %row.lease_id,
                instance = %named,
                region = %row.region,
                error = %message,
                "a cloud builder instance was not terminated; the next sweep asks again"
            );
            say(
                log,
                &format!(
                    "Cloud instance {named} was not terminated: {message}. The next sweep asks \
                     again"
                ),
            )
            .await;
            Err(JobError::Other(message))
        }
    }
}

/// Connect to the instance: wait for SSH, then for its Docker daemon.
///
/// The instance is new, and its address will belong to another instance
/// once it is gone, so its host key is trusted on first use into a file
/// that lasts as long as this connection and no longer. In the panel's own
/// `known_hosts` the next instance on the same address would fail as a
/// host key mismatch.
async fn connect(
    db: &DatabaseConnection,
    aws: &AwsBuilder,
    instance: &CloudInstance,
    lease_id: &str,
    log: Option<&str>,
    cancel: &CancelScope,
) -> JobResult<ServerContext> {
    let key_id = aws.ssh_key_id.trim();
    let key = find_ssh_key_by_id(db, key_id).await?.ok_or_else(|| JobError::NotFound {
        resource_type: "ssh key".to_owned(),
        id: key_id.to_owned(),
    })?;
    let known_hosts = tempfile::NamedTempFile::new().map_err(|e| {
        JobError::Other(format!("a known_hosts file for the cloud instance could not be made: {e}"))
    })?;
    let user = aws.ssh_user.trim();
    let deadline = Instant::now() + SSH_WAIT;
    say(log, &format!("Waiting for SSH on {}:{}", instance.address, aws.ssh_port)).await;
    loop {
        cancel.check()?;
        let attempt = SshClient::connect_with_key_memory(
            &instance.address,
            aws.ssh_port,
            user,
            &key.private_key,
            None,
            known_hosts.path(),
        );
        match cancel.until_stopped(async { attempt.await.map_err(JobError::Infra) }).await {
            Ok(ssh) => {
                let server =
                    ServerContext::from_ssh(format!("cloud-{lease_id}"), Arc::new(ssh)).await?;
                wait_for_docker(&server, log, cancel).await?;
                return Ok(server);
            }
            Err(JobError::Cancelled) => return Err(JobError::Cancelled),
            Err(e) => {
                if Instant::now() >= deadline {
                    return Err(JobError::Other(format!(
                        "cloud instance {} did not answer on SSH within {} seconds: {e}",
                        instance.id,
                        SSH_WAIT.as_secs()
                    )));
                }
                say(log, &format!("SSH is not up yet: {e}")).await;
            }
        }
        // Cancellation safety: `sleep` is cancel-safe, and `stopped` only waits.
        tokio::select! {
            () = cancel.stopped() => return Err(JobError::Cancelled),
            () = tokio::time::sleep(RETRY_EVERY) => {}
        }
    }
}

/// Wait for the instance's Docker daemon to answer.
async fn wait_for_docker(
    server: &ServerContext,
    log: Option<&str>,
    cancel: &CancelScope,
) -> JobResult<()> {
    let deadline = Instant::now() + DOCKER_WAIT;
    loop {
        cancel.check()?;
        // `docker info` changes nothing on the instance, so dropping it is safe.
        let asked = server.executor().exec("docker info --format '{{.ServerVersion}}'");
        match cancel.until_stopped(async { asked.await.map_err(JobError::Infra) }).await {
            Ok(out) if out.success() => {
                say(log, &format!("Docker {} answers on the instance", out.stdout.trim())).await;
                return Ok(());
            }
            Ok(out) => {
                say(log, &format!("Docker is not up yet: {}", out.stderr.trim())).await;
            }
            Err(JobError::Cancelled) => return Err(JobError::Cancelled),
            Err(e) => {
                say(log, &format!("Docker is not up yet: {e}")).await;
            }
        }
        if Instant::now() >= deadline {
            return Err(JobError::Other(format!(
                "Docker on the cloud instance did not answer within {} seconds",
                DOCKER_WAIT.as_secs()
            )));
        }
        // Cancellation safety: `sleep` is cancel-safe, and `stopped` only waits.
        tokio::select! {
            () = cancel.stopped() => return Err(JobError::Cancelled),
            () = tokio::time::sleep(RETRY_EVERY) => {}
        }
    }
}

/// An instance a run asked for, from the moment the run is recorded.
///
/// While it exists and [`Ongoing::end`] has not run, dropping it ends the
/// instance from a task of its own: a run that is dropped where it stands,
/// as a worker's is when it is stopped, still terminates its instance.
#[derive(Debug)]
struct Ongoing {
    db: DatabaseConnection,
    row: lease::Model,
    aws: AwsBuilder,
    provider: Arc<dyn CloudProvider>,
    log: Option<String>,
    /// The instance, once the provider said which it started.
    instance: Option<CloudInstance>,
    /// Whether [`Ongoing::end`] ran, or is running.
    ended: bool,
}

impl Ongoing {
    /// The id of the instance, once the provider said which it started.
    fn instance_id(&self) -> Option<&str> {
        self.instance.as_ref().map(|instance| instance.id.as_str())
    }

    /// Ask the provider to terminate the instance, and record what it said.
    async fn end(&mut self) -> JobResult<()> {
        self.ended = true;
        terminate(
            &self.db,
            self.provider.as_ref(),
            &self.row,
            self.instance_id(),
            &self.aws,
            self.log.as_deref(),
        )
        .await
    }
}

impl Drop for Ongoing {
    fn drop(&mut self) {
        if self.ended {
            return;
        }
        self.ended = true;
        let Ongoing { db, row, aws, provider, log, instance, ended: _ } = self;
        let mut left = Ongoing {
            db: db.clone(),
            row: row.clone(),
            aws: aws.clone(),
            provider: Arc::clone(provider),
            log: log.clone(),
            instance: instance.clone(),
            ended: false,
        };
        // Outside a runtime there is no task to give it to: the look that
        // runs before the workers start ends the instance then.
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Err(e) = left.end().await {
                    error!(error = %e, "a cloud builder instance was left by a run that was dropped");
                }
            });
        }
    }
}

/// A cloud instance that a run has started and connected to, to build on.
///
/// [`CloudSession::start`] records the run, starts the instance and connects
/// to it; [`CloudSession::server`] is the [`ServerContext`] to build
/// through; [`CloudSession::end`] closes the connection and terminates the
/// instance. A run that ends without calling [`CloudSession::end`], because
/// it was dropped, still terminates it: see [`Ongoing`].
#[derive(Debug)]
pub struct CloudSession {
    ongoing: Ongoing,
    server: ServerContext,
}

impl CloudSession {
    /// Record the run, start its instance and connect to it.
    ///
    /// If the provider starts no instance, the run ends with the error and
    /// what the cloud may have started for it is terminated by the token.
    /// A run asked to stop while it waits ends with [`JobError::Cancelled`],
    /// and terminates too.
    ///
    /// # Errors
    ///
    /// What the database, the provider and the connection return, and
    /// [`JobError::Cancelled`].
    #[instrument(skip_all, fields(job_id = run.job_id, attempt = run.attempt, builder_id = %run.builder.builder_id, builder_name = %run.builder.name))]
    pub async fn start(
        db: &DatabaseConnection,
        run: &CloudRun<'_>,
        provider: Arc<dyn CloudProvider>,
        cancel: &CancelScope,
    ) -> JobResult<Self> {
        cancel.check()?;
        let aws = aws_settings_of(run.builder)?;
        let row = record_start(db, run, aws.region.trim()).await?;
        let log = run.log.map(str::to_owned);
        let mut ongoing =
            Ongoing { db: db.clone(), row, aws, provider, log, instance: None, ended: false };
        let token = token_of(&ongoing.row.lease_id);
        let instance = {
            let spec = InstanceSpec::from(&ongoing.aws);
            let label = format!("oxploy-builder-{}", run.builder.name);
            say(
                ongoing.log.as_deref(),
                &format!(
                    "Starting an {} instance of type {} in {}",
                    ongoing.provider.name(),
                    spec.instance_type,
                    spec.region
                ),
            )
            .await;
            let request = StartInstance { client_token: &token, spec: &spec, label: &label };
            // Not cut short by a cancel: a request dropped in flight may
            // have been granted, and the instance it made would be known by
            // no one.
            match ongoing.provider.start(&request).await {
                Ok(instance) => instance,
                Err(e) => {
                    let error = JobError::Infra(e);
                    say(
                        ongoing.log.as_deref(),
                        &format!(
                            "No cloud instance was started: {error}. Anything the cloud started \
                             for this run is terminated"
                        ),
                    )
                    .await;
                    let _ = ongoing.end().await;
                    return Err(error);
                }
            }
        };
        // Kept before the record is written, so that a run dropped in
        // between still ends the instance by its id.
        ongoing.instance = Some(instance.clone());
        record_up(db, &ongoing.row, &instance).await?;
        say(
            ongoing.log.as_deref(),
            &format!("Cloud instance {} is up at {}", instance.id, instance.address),
        )
        .await;
        let connected = connect(
            db,
            &ongoing.aws,
            &instance,
            &ongoing.row.lease_id,
            ongoing.log.as_deref(),
            cancel,
        )
        .await;
        let server = match connected {
            Ok(server) => server,
            Err(e) => {
                let _ = ongoing.end().await;
                return Err(e);
            }
        };
        Ok(Self { ongoing, server })
    }

    /// The context to build through: the instance's Docker daemon, shell
    /// and files.
    pub fn server(&self) -> &ServerContext {
        &self.server
    }

    /// The provider's id of the instance.
    #[must_use]
    pub fn instance_id(&self) -> &str {
        self.ongoing.instance_id().unwrap_or_default()
    }

    /// Close the connection to the instance and terminate it.
    ///
    /// # Errors
    ///
    /// [`JobError::Database`] when the record cannot be written, and
    /// [`JobError::Other`] with what the provider said when it did not
    /// confirm the termination: the record stays `terminating`, and
    /// [`terminate_leftovers`] asks again.
    pub async fn end(self) -> JobResult<()> {
        let Self { mut ongoing, server } = self;
        server.close().await;
        ongoing.end().await
    }
}

/// Terminate every cloud instance that belongs to no live run.
///
/// An instance is live only while the job of its run is held, at the
/// attempt that asked for it. So this ends the instance of a run whose
/// worker stopped, whatever became of the job afterwards: put back on the
/// queue, failed, or gone. It is run before the panel starts a worker,
/// where nothing is live and every instance that is left is ended, and then
/// in each sweep, where it also ends what a run could not: a row stays
/// `terminating` until this says it is `terminated`.
///
/// # Errors
///
/// [`JobError::Database`] when the rows cannot be read.
pub async fn terminate_leftovers(db: &DatabaseConnection) -> JobResult<usize> {
    terminate_leftovers_with(db, &provider_of).await
}

/// [`terminate_leftovers`], with the provider of each builder made by
/// `provider_for`. Says how many instances ended.
///
/// A builder that no longer exists ends nothing: its row keeps its error,
/// and the instance has to be ended in the cloud's own console.
///
/// # Errors
///
/// [`JobError::Database`] when the rows cannot be read.
pub async fn terminate_leftovers_with(
    db: &DatabaseConnection,
    provider_for: &(dyn Fn(&builder::Model) -> JobResult<Arc<dyn CloudProvider>> + Sync),
) -> JobResult<usize> {
    let rows = lease::Entity::find()
        .filter(lease::Column::Status.ne(CloudInstanceStatus::Terminated))
        .order_by_asc(lease::Column::CreatedAt)
        .all(db)
        .await
        .map_err(JobError::Database)?;
    let mut ended = 0;
    for row in rows {
        if run_is_live(db, &row).await? {
            continue;
        }
        let builder = match find_builder_by_id(db, &row.builder_id).await? {
            Some(builder) => builder,
            None => {
                let message = format!(
                    "builder \"{}\" no longer exists, so its instance {} cannot be asked to end: \
                     end it in the cloud's console",
                    row.builder_name,
                    row.cloud_instance_id.as_deref().unwrap_or("of this run")
                );
                write(db, &row, row.status, Some(message)).await?;
                continue;
            }
        };
        let made = provider_for(&builder)
            .and_then(|provider| aws_settings_of(&builder).map(|aws| (provider, aws)));
        let (provider, aws) = match made {
            Ok(made) => made,
            Err(e) => {
                write(db, &row, row.status, Some(e.to_string())).await?;
                continue;
            }
        };
        if terminate(db, provider.as_ref(), &row, None, &aws, None).await.is_ok() {
            ended += 1;
        }
    }
    Ok(ended)
}

/// Whether the run that asked for the instance is still held by a worker:
/// its job is running, or asked to stop, at the attempt of the instance.
async fn run_is_live(db: &DatabaseConnection, row: &lease::Model) -> JobResult<bool> {
    let held = [JobStatus::Running, JobStatus::CancelRequested];
    let job = job::Entity::find_by_id(&row.job_id).one(db).await.map_err(JobError::Database)?;
    Ok(job.is_some_and(|job| held.contains(&job.status) && job.attempt == row.attempt))
}
