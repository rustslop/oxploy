//! Giving a server to another Oxploy instance (SRV-022, P11.S09).
//!
//! [`ServerTransferJob`] is the job of the instance that manages a server
//! and gives it away, as [`oxploy_infra::server::transfer`] says it goes. It
//! runs what the request started, since a large bundle and a slow target take
//! longer than a request lasts.
//!
//! In this order: nothing else may be queued or running on the server, and
//! this instance must reach it over SSH; the target is asked whether it can
//! take the server, and answers with the key it made for it; that key is let
//! in on the server over the session this instance holds; the bundle is
//! exported, signed, encrypted and sent; and where the target says it took
//! the server and reached it, the server is marked as given away and the key
//! of this instance is taken out. Where the target did not take it, the key
//! that was let in is taken back out and this instance manages the server as
//! before.
//!
//! Containers on the server are not touched: they keep running throughout.
//!
//! Maps to: `coolify/app/Jobs/MigrateServerToInstanceJob.php`

use oxploy_infra::db::entities::enums::JobKind;
use oxploy_infra::db::entities::{job, server};
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::server::context::configured_known_hosts_path;
use oxploy_infra::server::transfer::{
    self, CLAIMED, FAILED, TRANSFERRED, TRANSFERRING, Target, TransferError,
};
use oxploy_infra::server::{ServerContext, security::key_fingerprint};
use oxploy_infra::ssh::{SshPool, resolve_hop_chain};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tracing::{info, instrument};

use crate::queue::{Actor, NewJob, QueueError};
use crate::server_patching::JobLog;
use crate::{JobError, JobResult, secrets};

/// How long the job waits before it asks the target where the export stands,
/// after the target did not answer the import: longer than the target takes
/// to reach the server, so that an import that is running has ended.
const SETTLE: Duration = Duration::from_secs(75);

/// Job payload: give `server_id` to the instance at `target_url`.
///
/// The token of the target is kept as a secret is, `enc:`-encrypted where a
/// data key is set, and is never written anywhere.
#[derive(Clone, Serialize, Deserialize)]
pub struct ServerTransferJob {
    /// The server.
    pub server_id: String,
    /// The instance that takes it.
    pub target_url: String,
    /// The address of this instance, as the other one should know it; empty
    /// where it was not given.
    pub source_url: String,
    /// The token of an API key of the target, as [`secrets::encrypt_stored`]
    /// keeps one.
    target_token: String,
    /// The data directory of the instance, where the log goes.
    pub data_dir: String,
}

impl std::fmt::Debug for ServerTransferJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerTransferJob")
            .field("server_id", &self.server_id)
            .field("target_url", &self.target_url)
            .finish_non_exhaustive()
    }
}

impl ServerTransferJob {
    /// The job, keeping the token as a secret is kept.
    ///
    /// # Errors
    ///
    /// [`JobError::Other`] where the token cannot be kept.
    pub fn new(
        server_id: &str,
        target_url: &str,
        source_url: &str,
        data_dir: &str,
        token: &str,
    ) -> JobResult<Self> {
        Ok(Self {
            server_id: server_id.to_owned(),
            target_url: target_url.to_owned(),
            source_url: source_url.to_owned(),
            target_token: secrets::encrypt_stored(token)
                .map_err(|e| JobError::Other(format!("the token cannot be kept: {e}")))?,
            data_dir: data_dir.to_owned(),
        })
    }

    fn target(&self) -> Result<Target, JobError> {
        let token = secrets::decrypt_stored(&self.target_token)
            .map_err(|e| JobError::Other(format!("the token cannot be read: {e}")))?;
        Target::new(&self.target_url, &token).map_err(|e| JobError::Other(e.to_string()))
    }
}

/// What became of the job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferOutcome {
    /// The server.
    pub server_id: String,
    /// The export the target was given.
    pub export_id: String,
    /// The instance that manages the server now.
    pub target_url: String,
    /// Whether the key of this instance was taken out of the server.
    pub own_key_removed: bool,
}

/// Put the giving away of a server on the queue.
///
/// # Errors
///
/// [`QueueError`] when the row cannot be written.
#[instrument(skip_all, fields(server_id = %job.server_id))]
pub async fn enqueue(
    db: &DatabaseConnection,
    job: &ServerTransferJob,
    actor: Actor,
) -> Result<String, QueueError> {
    let queued = crate::queue::enqueue(
        db,
        NewJob::new(JobKind::ServerTransfer, job, Some(&job.server_id), actor)?,
    )
    .await?;
    Ok(queued.id)
}

/// Run the job: give the server to the target, and say what became of it.
///
/// # Errors
///
/// When another job is queued or running on the server, when this instance
/// cannot reach it, or when the target did not take it: the server is then
/// still managed here, and its row says what went wrong.
#[instrument(skip_all, fields(server_id = %job.server_id))]
pub async fn run(
    db: &DatabaseConnection,
    job_id: &str,
    job: &ServerTransferJob,
) -> JobResult<TransferOutcome> {
    let log = JobLog::new(&job.data_dir, Some(&job.server_id), job_id)?;
    let server = find_server_by_id(db, &job.server_id).await?.ok_or_else(|| {
        JobError::NotFound { resource_type: "server".to_owned(), id: job.server_id.clone() }
    })?;
    let id = server.server_id.as_str();
    let target = job.target()?;
    let url = target.url().to_owned();
    log.write(&format!("Giving \"{}\" to {url}", server.name)).await;
    transfer::begin(db, id, &url).await?;

    let given = Box::pin(steps(db, &server, &target, &log, job, job_id)).await;
    match given {
        Ok(outcome) => {
            log.write(&format!(
                "The server is managed by {url} now, and the key of this instance was taken out \
                 of it."
            ))
            .await;
            info!(server_id = id, "a server was given to another instance");
            Ok(outcome)
        }
        Err(error) => {
            let reason = error.to_string();
            transfer::record(db, id, FAILED, None, Some(&reason), true).await?;
            log.write(&format!("The server was not given away: {reason}")).await;
            log.write("This instance manages the server as before.").await;
            Err(JobError::Other(reason))
        }
    }
}

async fn steps(
    db: &DatabaseConnection,
    server: &server::Model,
    target: &Target,
    log: &JobLog,
    job: &ServerTransferJob,
    job_id: &str,
) -> Result<TransferOutcome, TransferError> {
    let id = server.server_id.as_str();
    let url = target.url();
    let busy = job::Entity::find()
        .filter(job::Column::ServerId.eq(id))
        .filter(job::Column::Status.is_in(crate::queue::IN_QUEUE))
        .filter(job::Column::Id.ne(job_id))
        .count(db)
        .await?;
    if busy > 0 {
        return Err(TransferError::Refused(format!(
            "{busy} job(s) are queued or running on the server: wait until they end, then transfer \
             it again"
        )));
    }
    let ctx = ServerContext::resolve(db, Some(id)).await?;
    let own_key = resolve_hop_chain(db, id, &configured_known_hosts_path())
        .await?
        .pop()
        .ok_or_else(|| {
            TransferError::Refused("the server names no key of this instance".to_owned())
        })?
        .private_key;
    let own_fingerprint = key_fingerprint(&own_key).ok_or_else(|| {
        TransferError::Refused("the key of this instance cannot be read".to_owned())
    })?;

    log.write("Asking the other instance whether it can take the server").await;
    let check = target.check(id).await?;
    transfer::record(db, id, TRANSFERRING, Some(&check.export_id), None, false).await?;

    transfer::authorize_key(&ctx, &check.ssh_public_key).await?;
    log.write("The key the other instance made for the server was let in").await;

    log.write("Exporting the server and what is on it").await;
    let bundle = transfer::export_bundle(db, id).await?;
    let key = transfer::signing_key(db).await?;
    let envelope = transfer::seal_envelope(&bundle, &check, &job.source_url, &key)?;
    log.write(&format!(
        "Sending the bundle to the other instance: {} rows",
        bundle.tables.values().map(Vec::len).sum::<usize>()
    ))
    .await;

    let taken = match target.import(&envelope).await {
        Ok(answer) => answer.claimed.then_some(()).ok_or_else(|| {
            TransferError::Failed(format!(
                "the other instance did not take the server: {}",
                answer.error.unwrap_or_default()
            ))
        }),
        Err(TransferError::Unanswered(why)) => {
            log.write(&format!(
                "{why}. The other instance can have taken the server all the same: asking it \
                 where the export stands."
            ))
            .await;
            tokio::time::sleep(SETTLE).await;
            match target.status_of(&check.export_id).await {
                Ok(Some(status)) if status.status == CLAIMED => {
                    log.write("The other instance says it took the server").await;
                    Ok(())
                }
                Ok(Some(status)) => Err(TransferError::Failed(format!(
                    "the other instance says the export is {}{}",
                    status.status,
                    status.error.map_or_else(String::new, |error| format!(": {error}"))
                ))),
                Ok(None) => Err(TransferError::Failed(format!(
                    "{why}, and the other instance knows of no such export"
                ))),
                Err(second) => Err(TransferError::Failed(format!(
                    "{why}, and where the export stands could not be learnt: {second}"
                ))),
            }
        }
        Err(error) => Err(error),
    };
    if let Err(error) = taken {
        drop_key_quietly(db, id, &check.ssh_public_key, log).await;
        return Err(error);
    }

    // The row says the server is given away before the key is taken out:
    // were the job to stop between the two, nothing here would reach the
    // server again by that route, and the log says the key is still in.
    // The key is taken out over a freshly resolved context, not the one
    // above: the session that context holds may not survive to here (the
    // pool holds one session per server, and the other instance proving
    // its key -- or an eviction -- can have displaced it), and evicting
    // the pool entry disconnects the very client a context holds, so the
    // eviction that ends this instance's control comes after the removal.
    // The fresh context is resolved before the row is marked: resolving
    // a server this instance has given away is refused, by design, so
    // the removal session must be opened while the row still says ours.
    let key_out = "the server was given away, but the key of this instance could not be \
        taken out of it: take it out by hand";
    let ctx = ServerContext::resolve(db, Some(id))
        .await
        .map_err(|error| TransferError::Failed(format!("{key_out} ({error})")))?;
    transfer::record(db, id, TRANSFERRED, Some(&check.export_id), None, true).await?;
    transfer::drop_key(&ctx, &own_fingerprint)
        .await
        .map_err(|error| TransferError::Failed(format!("{key_out} ({error})")))?;
    SshPool::global().evict(id).await;
    Ok(TransferOutcome {
        server_id: id.to_owned(),
        export_id: check.export_id,
        target_url: url.to_owned(),
        own_key_removed: true,
    })
}

/// Take the key that was let in back out, saying so where that fails: the
/// server is still managed here, and the error of the transfer is the one
/// that matters.
async fn drop_key_quietly(db: &DatabaseConnection, id: &str, public_key: &str, log: &JobLog) {
    let Some(fingerprint) = transfer::public_key_fingerprint(public_key) else {
        return;
    };
    // Over a freshly resolved context: the session the transfer context
    // held can have been displaced from the pool by then (one pooled
    // session per server), which left this cleanup on a closed channel
    // while the let-in key stayed authorized on a server this instance
    // still manages.
    let removed = match ServerContext::resolve(db, Some(id)).await {
        Ok(ctx) => transfer::drop_key(&ctx, &fingerprint).await,
        Err(error) => Err(TransferError::Infra(error)),
    };
    if let Err(error) = removed {
        log.write(&format!(
            "The key the other instance made for the server could not be taken back out \
             ({error}): take it out by hand."
        ))
        .await;
    }
}
