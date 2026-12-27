//! Creating a server at a cloud provider and making it one of Oxploy's
//! (CLD-002 to CLD-005, CLD-007; P11.S07, P11.S08).
//!
//! Hetzner, Vultr and DigitalOcean mark the server they make for Oxploy, and
//! one whose answer was lost is found by that mark. Hostinger marks nothing:
//! [`oxploy_cloud`] tells a machine bought without its answer from the others
//! by the ids the account had before, and an order that is still being paid
//! for fails the job saying that a machine may still be made and billed.
//! Deleting a server there asks only that it not be renewed.
//!
//! [`CloudProvisionJob`] does it as a job, in this order. The row of the
//! server is written by the request before anything is asked of the
//! provider, so that the panel knows of the server before it exists. The job
//! asks the provider for the server, with the key of Oxploy and the cloud-init
//! script it was given, and keeps the id the provider answers on the row at
//! once; waits until the server runs and says its address; waits until SSH
//! answers; runs the provisioning of P11.S02, with the proxy of a deploy
//! server; and marks the server `ready`.
//!
//! The provider is never asked to delete anything here. Where a step fails
//! after the server exists, the server stays and is billed until someone
//! deletes it: the row says `failed` and why, the job fails with the same
//! reason, the log of the job says it, and the channels subscribed to it are
//! told. A call to create that fails without a refusal may still have made
//! the server, so the job then looks for it by the label it asked with, and
//! says so where it cannot tell.
//!
//! [`status_pass`] reads, every two minutes, what the provider says of each
//! server it made, and keeps it on the row.
//!
//! Maps to: `coolify/app/Jobs/ValidateNewCloudServerJob.php`,
//! `coolify/app/Jobs/ServerCloudProviderStatusCheckJob.php`

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use oxploy_cloud::{
    CloudClient, CloudError, CloudProvider, CloudServer, CloudServerStatus, CreateServer,
    LABEL_SERVER_ID,
};
use oxploy_infra::db::entities::cloud_init_script as init_script;
use oxploy_infra::db::entities::cloud_provider_token as provider_token;
use oxploy_infra::db::entities::enums::{JobKind, ServerTypeEnum};
use oxploy_infra::db::entities::server;
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::db::services::infra::find_ssh_key_by_id;
use oxploy_infra::server::provision::{ProvisionOptions, provision_server_full};
use oxploy_infra::ssh::{SshClient, SshPool};
use oxploy_notifications::NotificationEvent;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::{info, instrument, warn};

use crate::queue::{Actor, NewJob, QueueError};
use crate::server_patching::JobLog;
use crate::{JobError, JobResult, notify_event};

impl From<CloudError> for JobError {
    fn from(err: CloudError) -> Self {
        Self::Other(err.to_string())
    }
}

/// The server is being asked of the provider.
pub const STATUS_CREATING: &str = "creating";

/// The provider made the server, and Oxploy is making it one of its own.
pub const STATUS_PROVISIONING: &str = "provisioning";

/// The server is one of Oxploy's.
pub const STATUS_READY: &str = "ready";

/// A step failed; `cloud_provision_error` on the row says which and why.
pub const STATUS_FAILED: &str = "failed";

/// When the provider is asked what it says of each server it made.
pub const STATUS_CRON: &str = "0 */2 * * * *";

/// How long the job waits for the provider to say the server runs.
const RUNNING_WAIT: Duration = Duration::from_mins(15);

/// How long the job waits for SSH to answer once the server runs.
const SSH_WAIT: Duration = Duration::from_mins(10);

/// How often the job asks again while it waits.
const RETRY_EVERY: Duration = Duration::from_secs(5);

/// How many times in a row the provider may fail to answer before the job
/// gives up.
const ASK_FAILURES: u32 = 6;

/// Job payload: make the server `server_id` one of Oxploy's.
///
/// It holds no secret: the token, the key and the cloud-init script are read
/// from their rows as the job runs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloudProvisionJob {
    /// The server, whose row says which provider made it and how to reach
    /// the account.
    pub server_id: String,
    /// The data directory of the instance, where the log goes and where
    /// `known_hosts` is.
    pub data_dir: String,
}

/// What became of the job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProvisionOutcome {
    /// The server.
    pub server_id: String,
    /// Its id at the provider.
    pub cloud_server_id: String,
    /// The provider that made it.
    pub provider: String,
    /// The address it was reached on.
    pub ip_address: String,
    /// How many seconds passed until the provider said it runs.
    pub waited_running_secs: u64,
    /// How many seconds passed until SSH answered.
    pub waited_ssh_secs: u64,
    /// Whether the proxy of a deploy server runs afterwards; `None` for a
    /// build server.
    pub proxy_running: Option<bool>,
}

/// Put the making of a cloud server on the queue.
///
/// # Errors
///
/// [`QueueError`] when the row cannot be written.
#[instrument(skip_all, fields(server_id = %job.server_id))]
pub async fn enqueue(
    db: &DatabaseConnection,
    job: &CloudProvisionJob,
    actor: Actor,
) -> Result<String, QueueError> {
    let queued = crate::queue::enqueue(
        db,
        NewJob::new(JobKind::CloudProvision, job, Some(&job.server_id), actor)?,
    )
    .await?;
    Ok(queued.id)
}

/// Run the job: make the server one of Oxploy's, and say where it is.
///
/// # Errors
///
/// When the provider made no server, when the server did not run or did not
/// answer on SSH in time, or when provisioning it failed. After the provider
/// made the server the error says that the server stays and is billed.
#[instrument(skip_all, fields(server_id = %job.server_id))]
pub async fn run(
    db: &DatabaseConnection,
    job_id: &str,
    job: &CloudProvisionJob,
) -> JobResult<ProvisionOutcome> {
    let log = JobLog::new(&job.data_dir, Some(&job.server_id), job_id)?;
    let server = find_server_by_id(db, &job.server_id).await?.ok_or_else(|| {
        JobError::NotFound { resource_type: "server".to_owned(), id: job.server_id.clone() }
    })?;
    let token = token_of(db, &server).await?;
    let (client, _) = client_of(&server, &token)?;
    let name = server.name.as_str();
    log.write(&format!("Making \"{name}\" one of Oxploy's servers")).await;

    // Set where the provider took an order whose server it has not made.
    let unmade_order = AtomicBool::new(false);
    let made = Box::pin(steps(db, &server, &client, &job.data_dir, &log, &unmade_order)).await;
    match made {
        Ok(outcome) => {
            log.write("The server is ready").await;
            info!(server_id = %job.server_id, "a server made at a cloud provider is ready");
            Ok(outcome)
        }
        Err(error) => {
            // Of an order the provider took nothing says that no server will
            // be billed: the error says what may still be made instead.
            let stays = if unmade_order.load(Ordering::Relaxed) {
                String::new()
            } else {
                what_stays(db, &job.server_id).await
            };
            let reason = format!("{error}{stays}");
            Box::pin(keep(db, &job.server_id, STATUS_FAILED, Some(reason.clone()))).await?;
            log.write(&format!("Provisioning failed: {reason}")).await;
            if let Some(server) = find_server_by_id(db, &job.server_id).await.ok().flatten() {
                let billed = server.cloud_provider_server_id.is_some();
                notify_event(
                    db,
                    NotificationEvent::CloudProvisionFailed,
                    oxploy_notifications::fanout::cloud_provision_failed_message(
                        &server.name,
                        &reason,
                        billed,
                    )
                    .server(&server.server_id),
                )
                .await;
            }
            Err(JobError::Other(reason))
        }
    }
}

/// The row of `id` with nothing else set.
fn blank(id: &str) -> server::ActiveModel {
    server::ActiveModel { server_id: Set(id.to_owned()), ..Default::default() }
}

/// Keep the provision status of `id`, and the error where there is one.
async fn keep(
    db: &DatabaseConnection,
    id: &str,
    status: &str,
    error: Option<String>,
) -> JobResult<()> {
    let mut row = blank(id);
    row.cloud_provision_status = Set(Some(status.to_owned()));
    row.cloud_provision_error = Set(error);
    server::Entity::update(row).exec(db).await?;
    Ok(())
}

/// Keep what the provider said of the server `id`.
async fn keep_status(
    db: &DatabaseConnection,
    id: &str,
    status: CloudServerStatus,
) -> JobResult<()> {
    let mut row = blank(id);
    row.cloud_status = Set(Some(status.as_str().to_owned()));
    row.cloud_status_checked_at = Set(Some(time::OffsetDateTime::now_utc().unix_timestamp()));
    server::Entity::update(row).exec(db).await?;
    Ok(())
}

/// The provider's client for `server`, from the token its row names.
///
/// # Errors
///
/// When the server was made by no provider this knows, its row names no
/// token, the token is gone, or it cannot be read.
#[instrument(skip_all, fields(server_id = %server.server_id))]
pub fn client_of(server: &server::Model, token: &str) -> JobResult<(CloudClient, CloudProvider)> {
    let provider = CloudProvider::parse(server.cloud_provider.as_deref().unwrap_or_default())
        .ok_or_else(|| {
            JobError::Other(format!(
                "server \"{}\" was made by no cloud provider this knows ({})",
                server.name,
                server.cloud_provider.as_deref().unwrap_or("none")
            ))
        })?;
    let client = provider.client(token).map_err(|error| JobError::Other(error.to_string()))?;
    Ok((client, provider))
}

/// The token of `server`, read from its row.
async fn token_of(db: &DatabaseConnection, server: &server::Model) -> JobResult<String> {
    let id = server.cloud_provider_token_id.as_deref().ok_or_else(|| {
        JobError::Other(format!("the row of \"{}\" names no cloud provider token", server.name))
    })?;
    let row =
        provider_token::Entity::find_by_id(id.to_owned()).one(db).await?.ok_or_else(|| {
            JobError::NotFound {
                resource_type: "cloud provider token".to_owned(),
                id: id.to_owned(),
            }
        })?;
    crate::secrets::decrypt_stored(&row.token).map_err(|error| {
        JobError::Other(format!("the token \"{}\" cannot be read: {error}", row.name))
    })
}

/// What stays at the provider after a step failed, for the error to say.
async fn what_stays(db: &DatabaseConnection, id: &str) -> String {
    let stays = find_server_by_id(db, id)
        .await
        .ok()
        .flatten()
        .is_some_and(|row| row.cloud_provider_server_id.is_some());
    if stays {
        format!(
            " The server exists at the provider and is billed until it is deleted. Oxploy does not \
             delete it without being asked to: DELETE /servers/{id} with delete_cloud_server, or \
             POST /servers/{id}/cloud/provision to try again."
        )
    } else {
        " The provider made no server, so nothing is billed.".to_owned()
    }
}

/// The steps, from the server at the provider to the server of Oxploy.
async fn steps(
    db: &DatabaseConnection,
    server: &server::Model,
    client: &CloudClient,
    data_dir: &str,
    log: &JobLog,
    unmade_order: &AtomicBool,
) -> JobResult<ProvisionOutcome> {
    let id = server.server_id.as_str();
    keep(db, id, STATUS_CREATING, None).await?;

    let made = match server.cloud_provider_server_id.as_deref() {
        Some(at_provider) => {
            log.write(&format!("The server is {at_provider} at the provider already")).await;
            match client.server(at_provider).await {
                Ok(cloud) => cloud,
                Err(error) if error.is_not_found() => {
                    let mut row = blank(id);
                    row.cloud_provider_server_id = Set(None);
                    server::Entity::update(row).exec(db).await?;
                    return Err(JobError::Other(format!(
                        "the provider has no server {at_provider} any more: it was deleted there"
                    )));
                }
                Err(error) => return Err(JobError::Other(error.to_string())),
            }
        }
        None => Box::pin(create(db, server, client, log, unmade_order)).await?,
    };

    let started = Instant::now();
    let cloud = Box::pin(wait_running(db, id, client, &made.id, log)).await?;
    let waited_running_secs = started.elapsed().as_secs();
    let address = cloud.ipv4.clone().unwrap_or_default();
    log.write(&format!("The server runs at {address}; making it one of Oxploy's")).await;

    let mut row = blank(id);
    row.ip_address = Set(address.clone());
    row.cloud_provision_status = Set(Some(STATUS_PROVISIONING.to_owned()));
    server::Entity::update(row).exec(db).await?;
    SshPool::global().evict(id).await;

    let started = Instant::now();
    let ssh = Box::pin(wait_for_ssh(db, id, data_dir, log)).await?;
    let waited_ssh_secs = started.elapsed().as_secs();

    let build_server = server.server_type == ServerTypeEnum::Build;
    log.write("Installing the prerequisites and Docker").await;
    if let Err(error) = provision_server_full(&ssh, ProvisionOptions { build_server }).await {
        return Err(JobError::Other(format!("provisioning failed: {error}")));
    }
    let proxy_running = if build_server {
        None
    } else {
        match crate::proxy_routes::ensure_proxy_container(db, Some(id), data_dir).await {
            Ok(running) => Some(running),
            Err(error) => {
                log.write(&format!("The proxy could not be made to run: {error}")).await;
                Some(false)
            }
        }
    };

    keep(db, id, STATUS_READY, None).await?;
    Ok(ProvisionOutcome {
        server_id: id.to_owned(),
        cloud_server_id: made.id,
        provider: client.provider().as_str().to_owned(),
        ip_address: address,
        waited_running_secs,
        waited_ssh_secs,
        proxy_running,
    })
}

/// Ask the provider for the server, and keep its id as soon as it answers.
async fn create(
    db: &DatabaseConnection,
    server: &server::Model,
    client: &CloudClient,
    log: &JobLog,
    unmade_order: &AtomicBool,
) -> JobResult<CloudServer> {
    let id = server.server_id.as_str();
    let key_id = server.ssh_key_id.as_deref().ok_or_else(|| {
        JobError::Other(format!("the row of \"{}\" names no SSH key", server.name))
    })?;
    let key = find_ssh_key_by_id(db, key_id).await?.ok_or_else(|| JobError::NotFound {
        resource_type: "ssh key".to_owned(),
        id: key_id.to_owned(),
    })?;
    let at_provider = client.ensure_ssh_key(&format!("oxploy-{id}"), &key.public_key).await?;
    let key_name = key.name.as_str();
    let key_id = at_provider.id.as_str();
    log.write(&format!("The key \"{key_name}\" is {key_id} at the provider")).await;
    // The script is never written to the log: it can hold secrets.
    let script = Box::pin(cloud_init(db, server)).await?;
    let region = server.cloud_region.as_deref().unwrap_or_default();
    let size = server.cloud_size.as_deref().unwrap_or_default();
    let image = server.cloud_image.as_deref().unwrap_or_default();
    let provider = client.provider().label();
    let key_at_provider = at_provider.id.as_str();
    log.write(&format!("Creating the server at {provider}: {region}, {size}, {image}")).await;
    let request = CreateServer {
        name: &server.name,
        region,
        size,
        image,
        ssh_key_ids: std::slice::from_ref(&key_at_provider),
        cloud_init: script.as_deref(),
        labels: &[(LABEL_SERVER_ID, id)],
    };
    let made = match client.create_server(&request).await {
        Ok(cloud) => cloud,
        Err(error) if error.is_definitive() => return Err(JobError::Other(error.to_string())),
        Err(error) => {
            // An order the provider took may still make a server: nothing is
            // known of one yet, and nothing says none will be billed.
            if error.is_accepted() {
                unmade_order.store(true, Ordering::Relaxed);
            }
            let marked = client.provider().marked(id);
            log.write(&format!(
                "The answer to the create was not heard in full ({error}): looking for the server, \
                 {marked}"
            ))
            .await;
            let found = client.find_servers(LABEL_SERVER_ID, id).await;
            match found {
                Ok(found) => found.into_iter().next().ok_or_else(|| {
                    JobError::Other(format!(
                        "{error}; the provider has no {marked}, so none was made"
                    ))
                })?,
                Err(CloudError::NoLabels { .. }) if error.is_accepted() => {
                    return Err(JobError::Other(order_taken(&error.to_string(), &marked)));
                }
                Err(second) => {
                    return Err(JobError::Other(if error.is_accepted() {
                        order_taken(&error.to_string(), &marked)
                    } else {
                        format!(
                            "{error}; and whether the provider made the server could not be checked \
                             ({second}): look for {marked} at {provider} and delete it by hand if it is \
                             there"
                        )
                    }));
                }
            }
        }
    };
    let mut row = blank(id);
    row.cloud_provider_server_id = Set(Some(made.id.clone()));
    row.cloud_status = Set(Some(made.status.as_str().to_owned()));
    row.cloud_status_checked_at = Set(Some(time::OffsetDateTime::now_utc().unix_timestamp()));
    server::Entity::update(row).exec(db).await?;
    Ok(made)
}

/// What the job fails with where the provider took the order and has made
/// no server yet.
fn order_taken(said: &str, marked: &str) -> String {
    format!(
        "{said}. The provider took the order: a server may still be made once it is complete, \
         and is billed from then. Look for {marked} and delete it by hand if it is not wanted"
    )
}

/// The cloud-init script the server was made with, read from its row.
async fn cloud_init(db: &DatabaseConnection, server: &server::Model) -> JobResult<Option<String>> {
    let Some(script_id) = server.cloud_init_script_id.as_deref() else {
        return Ok(None);
    };
    let row =
        init_script::Entity::find_by_id(script_id.to_owned()).one(db).await?.ok_or_else(|| {
            JobError::NotFound {
                resource_type: "cloud-init script".to_owned(),
                id: script_id.to_owned(),
            }
        })?;
    let plain = crate::secrets::decrypt_stored(&row.script).map_err(|error| {
        JobError::Other(format!("the script \"{}\" cannot be read: {error}", row.name))
    })?;
    Ok(Some(plain))
}

/// Wait until the provider says the server runs and gives its address.
async fn wait_running(
    db: &DatabaseConnection,
    id: &str,
    client: &CloudClient,
    cloud_id: &str,
    log: &JobLog,
) -> JobResult<CloudServer> {
    let deadline = Instant::now() + RUNNING_WAIT;
    let mut failures = 0;
    loop {
        let asked = client.server(cloud_id).await;
        match asked {
            Ok(cloud) => {
                failures = 0;
                keep_status(db, id, cloud.status).await?;
                if cloud.status == CloudServerStatus::Running && cloud.ipv4.is_some() {
                    return Ok(cloud);
                }
            }
            Err(error) if error.is_not_found() => {
                let mut row = blank(id);
                row.cloud_provider_server_id = Set(None);
                server::Entity::update(row).exec(db).await?;
                return Err(JobError::Other(format!(
                    "the provider has no server {cloud_id} any more: it was deleted there"
                )));
            }
            Err(error) => {
                failures += 1;
                log.write(&format!("The provider could not be asked: {error}")).await;
                if failures >= ASK_FAILURES {
                    return Err(JobError::Other(error.to_string()));
                }
            }
        }
        if Instant::now() >= deadline {
            return Err(JobError::Other(format!(
                "the provider did not say the server runs within {} seconds",
                RUNNING_WAIT.as_secs()
            )));
        }
        tokio::time::sleep(RETRY_EVERY).await;
    }
}

/// Wait until SSH answers on the server. The server is new, so the first
/// connection keeps its host key in the `known_hosts` of the instance, as for
/// a server added by its address.
async fn wait_for_ssh(
    db: &DatabaseConnection,
    id: &str,
    data_dir: &str,
    log: &JobLog,
) -> JobResult<Arc<SshClient>> {
    let known_hosts = SshClient::default_known_hosts_path(data_dir);
    let started = Instant::now();
    let mut attempt = 0;
    loop {
        attempt += 1;
        let asked = SshPool::global().acquire_for_server(db, id, &known_hosts).await;
        match asked {
            Ok(client) => return Ok(client),
            Err(error) => {
                if started.elapsed() >= SSH_WAIT {
                    return Err(JobError::Other(format!(
                        "SSH did not answer within {} seconds: {error}",
                        SSH_WAIT.as_secs()
                    )));
                }
                if attempt % 12 == 1 {
                    log.write(&format!("Waiting for SSH: {error}")).await;
                }
            }
        }
        tokio::time::sleep(RETRY_EVERY).await;
    }
}

/// Ask the provider what it says of the server `cloud_id`, and keep the
/// answer on the row of `id`.
///
/// A server the provider no longer has is kept as `gone` and answered as
/// [`CloudError::NotFound`]. A provider that cannot answer leaves what was
/// kept before, and its error is the answer.
///
/// # Errors
///
/// [`CloudError::NotFound`] when the provider has no such server, and any
/// other variant of [`CloudError`] when the API could not answer.
#[instrument(skip_all, fields(server_id))]
pub async fn refresh_status(
    db: &DatabaseConnection,
    id: &str,
    client: &CloudClient,
    cloud_id: &str,
) -> Result<CloudServer, CloudError> {
    let asked = client.server(cloud_id).await;
    let status = match &asked {
        Ok(cloud) => Some(cloud.status),
        Err(CloudError::NotFound { .. }) => Some(CloudServerStatus::Gone),
        Err(_) => None,
    };
    if let Some(status) = status
        && let Err(error) = keep_status(db, id, status).await
    {
        warn!(server_id = id, error = %error, "what the provider said could not be kept");
    }
    asked
}

/// Read what the provider says of every server it made, and keep it on the
/// row. A provider that cannot be answered leaves what was kept before.
#[instrument(skip_all)]
pub async fn status_pass(db: &DatabaseConnection) {
    let servers = server::Entity::find()
        .filter(server::Column::CloudProviderServerId.is_not_null())
        .all(db)
        .await;
    let servers = match servers {
        Ok(servers) => servers,
        Err(error) => {
            warn!(error = %error, "the servers made at a cloud provider could not be listed");
            return;
        }
    };
    for server in servers {
        let Some(cloud_id) = server.cloud_provider_server_id.clone() else {
            continue;
        };
        let token = match token_of(db, &server).await {
            Ok(token) => token,
            Err(error) => {
                warn!(server_id = %server.server_id, error = %error, "the provider of a server cannot be reached");
                continue;
            }
        };
        let (client, _) = match client_of(&server, &token) {
            Ok(client) => client,
            Err(error) => {
                warn!(server_id = %server.server_id, error = %error, "the provider of a server is not known");
                continue;
            }
        };
        if let Err(CloudError::NotFound { .. }) =
            refresh_status(db, &server.server_id, &client, &cloud_id).await
        {
            warn!(server_id = %server.server_id, cloud_server_id = %cloud_id, "the provider has no such server any more");
        }
    }
}
