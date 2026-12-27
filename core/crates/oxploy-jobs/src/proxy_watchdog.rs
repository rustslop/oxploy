//! The proxy watchdog (PRX-019): the proxy of every server is probed on a
//! schedule, restarted after repeated failures, and the channels are told of
//! it once per outage.
//!
//! Every [`PROBE_CRON`] the scheduler runs [`ProxyWatchdog::run_pass`]. A
//! pass asks each server's proxy, inside the proxy container, the command its
//! implementation names ([`ReverseProxy::probe_command`]): Traefik its API,
//! Caddy its admin API. A server that routes through `none` has nothing to
//! probe, and one whose proxy is being upgraded is left alone, since the
//! upgrade owns the container.
//!
//! After [`FAILURES_BEFORE_RESTART`] probes in a row that fail, the container
//! is restarted, and again every [`FAILURES_BETWEEN_RESTARTS`] while it stays
//! down. The `proxy_down` alert and its recovery are tracked in Postgres via
//! [`oxploy_notifications::throttle`], so a restart of the daemon during an
//! outage does not re-send the alert, persisting outages re-alert on the
//! throttle interval, and recovery sends one recovery message. Docker's own
//! count of the container's restarts is read too, so a proxy that was killed
//! and started again by its restart policy between two probes is told of as
//! well, and not only one that stayed down.
//!
//! Only the per-server consecutive failure counter and last observed Docker
//! restart count live in memory; alert throttle and recovery state survive
//! restarts in Postgres.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bollard::models::ContainerInspectResponse;
use oxploy_infra::db::entities::enums::{JobKind, JobStatus};
use oxploy_infra::db::entities::job;
use oxploy_infra::db::services::core::find_all_servers;
use oxploy_infra::docker::recreate::{is_running, status_of};
use oxploy_infra::error::InfraError;
use oxploy_infra::server::ServerContext;
use oxploy_notifications::{AlertKey, NotificationEvent, ThrottlePolicy};
use oxploy_proxy::{ProxyType, ReverseProxy};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
use tokio::sync::Mutex;
use tracing::{debug, info, warn};

use crate::proxy_routes::{proxy_of, proxy_type_for_server};
use crate::{notify_event, notify_firing, notify_recovery};

/// The schedule the watchdog runs on: every 30 seconds.
pub const PROBE_CRON: &str = "*/30 * * * * *";

/// How often the watchdog runs.
pub const PROBE_INTERVAL: Duration = Duration::from_secs(30);

/// How long one server's probe gets.
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);

/// How many probes in a row may fail before the proxy is restarted.
pub const FAILURES_BEFORE_RESTART: u32 = 3;

/// How many more probes may fail, while the proxy stays down, before it is
/// restarted again.
pub const FAILURES_BETWEEN_RESTARTS: u32 = 10;

/// Ends the pass when it ends, however it ends.
struct ReleaseOnDrop<'a>(&'a AtomicBool);

impl Drop for ReleaseOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// What the watchdog keeps in memory about one server between two passes.
#[derive(Debug, Default, Clone, Copy)]
struct Remembered {
    /// Probes in a row that failed.
    failures: u32,
    /// Whether the channels were told of the outage being counted.
    alerted: bool,
    /// Docker's own count of the container's restarts, as the last probe that
    /// answered read it.
    restart_count: Option<i64>,
}

impl Remembered {
    /// Whether the failure counted now is one a restart is due after.
    const fn restart_due(&self) -> bool {
        self.failures == FAILURES_BEFORE_RESTART
            || (self.failures > FAILURES_BEFORE_RESTART
                && (self.failures - FAILURES_BEFORE_RESTART)
                    .is_multiple_of(FAILURES_BETWEEN_RESTARTS))
    }
}

/// What one probe found.
enum Probe {
    /// The command ended with `0`.
    Answered {
        /// Docker's own count of the container's restarts.
        restart_count: i64,
    },
    /// The container is not there, not running, or the command failed.
    Failed {
        /// Why, in the words of Docker or of the command.
        reason: String,
    },
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_owned()
}

/// Ask the proxy of the server whether it answers.
async fn probe(ctx: &ServerContext, proxy: &dyn ReverseProxy, command: &str) -> Probe {
    let name = proxy.container_name();
    let inspect: ContainerInspectResponse = match ctx.docker().inspect_container(name).await {
        Ok(inspect) => inspect,
        Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })) => {
            return Probe::Failed { reason: format!("there is no {name} container on the server") };
        }
        Err(e) => return Probe::Failed { reason: format!("the container could not be read: {e}") },
    };
    if !is_running(&inspect) {
        return Probe::Failed { reason: format!("the container is {}", status_of(&inspect)) };
    }
    let out = match ctx.docker().exec_in_container(name, "sh", command).await {
        Ok(out) => out,
        Err(e) => {
            return Probe::Failed { reason: format!("the probe could not run inside {name}: {e}") };
        }
    };
    if out.exit_code == 0 {
        return Probe::Answered { restart_count: inspect.restart_count.unwrap_or(0) };
    }
    let stderr = first_line(&out.stderr);
    let detail = if stderr.is_empty() { first_line(&out.stdout) } else { stderr };
    Probe::Failed {
        reason: if detail.is_empty() {
            format!("it did not answer its probe (exit {})", out.exit_code)
        } else {
            format!("it did not answer its probe (exit {}): {detail}", out.exit_code)
        },
    }
}

/// Whether an upgrade of the proxy of the server is queued or running. An
/// error reading the table counts as none: the watchdog then probes, and a
/// probe that fails during the swap is told of, which costs less than never
/// looking.
async fn proxy_upgrade_in_flight(db: &DatabaseConnection, server_id: Option<&str>) -> bool {
    let mut query = job::Entity::find().filter(job::Column::Kind.eq(JobKind::ProxyUpgrade)).filter(
        job::Column::Status.is_in([
            JobStatus::Queued,
            JobStatus::Running,
            JobStatus::CancelRequested,
        ]),
    );
    query = match server_id {
        Some(id) => query.filter(job::Column::ServerId.eq(id)),
        None => query.filter(job::Column::ServerId.is_null()),
    };
    query.count(db).await.is_ok_and(|queued| queued > 0)
}

/// The proxy watchdog. One is made when the daemon starts, and it keeps what
/// it remembers between passes.
#[derive(Debug, Default)]
pub struct ProxyWatchdog {
    /// Set while a pass runs, so that passes never pile up on a slow server.
    running: AtomicBool,
    /// Per server (`local`, or its id), what the last passes found.
    remembered: Mutex<HashMap<String, Remembered>>,
}

impl ProxyWatchdog {
    /// A watchdog with nothing remembered yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Probe the proxy of every server once.
    pub async fn run_pass(&self, db: &DatabaseConnection) {
        if self.running.swap(true, Ordering::SeqCst) {
            warn!("proxy watchdog: the pass before has not finished, skipping");
            return;
        }
        let _guard = ReleaseOnDrop(&self.running);

        let servers = match find_all_servers(db).await {
            Ok(servers) => servers,
            Err(e) => {
                warn!(error = %e, "proxy watchdog: the servers could not be read");
                return;
            }
        };
        let mut targets: Vec<(String, Option<String>, String)> =
            vec![("local".to_owned(), None, String::new())];
        for server in servers {
            targets.push((server.server_id.clone(), Some(server.server_id), server.name));
        }

        let (mut probed, mut failed) = (0usize, 0usize);
        for (key, server_id, name) in targets {
            let proxy_type = proxy_type_for_server(db, server_id.as_deref()).await;
            if proxy_type == ProxyType::None {
                self.remembered.lock().await.remove(&key);
                continue;
            }
            if proxy_upgrade_in_flight(db, server_id.as_deref()).await {
                // The upgrade replaces the container: what was counted of the
                // old one says nothing about the new one.
                self.remembered.lock().await.remove(&key);
                continue;
            }
            let ctx = match ServerContext::resolve(db, server_id.as_deref()).await {
                Ok(ctx) => ctx,
                Err(e) => {
                    warn!(server = %key, error = %e, "proxy watchdog: the server could not be reached, so its proxy was not probed");
                    self.remembered.lock().await.remove(&key);
                    continue;
                }
            };
            let proxy = proxy_of(proxy_type);
            let Some(command) = proxy.probe_command() else {
                ctx.close().await;
                continue;
            };
            let found = tokio::time::timeout(PROBE_TIMEOUT, probe(&ctx, proxy.as_ref(), &command))
                .await
                .unwrap_or_else(|_| Probe::Failed {
                    reason: format!(
                        "it did not answer its probe within {} seconds",
                        PROBE_TIMEOUT.as_secs()
                    ),
                });
            probed += 1;
            if matches!(found, Probe::Failed { .. }) {
                failed += 1;
            }
            self.observe(db, &ctx, &key, &name, proxy.as_ref(), found).await;
            ctx.close().await;
        }
        if failed > 0 {
            info!(probed, failed, "the proxies were probed");
        } else {
            debug!(probed, "the proxies were probed");
        }
    }

    /// What is remembered about `key`.
    async fn state_of(&self, key: &str) -> Remembered {
        self.remembered.lock().await.get(key).copied().unwrap_or_default()
    }

    /// Remember `state` about `key`.
    async fn remember(&self, key: &str, state: Remembered) {
        self.remembered.lock().await.insert(key.to_owned(), state);
    }

    /// Take what one probe found into account: count it, restart the proxy
    /// when its failures are due, and tell the channels once per outage.
    async fn observe(
        &self,
        db: &DatabaseConnection,
        ctx: &ServerContext,
        key: &str,
        name: &str,
        proxy: &dyn ReverseProxy,
        found: Probe,
    ) {
        let mut state = self.state_of(key).await;
        let proxy_name = proxy.proxy_type().to_string();
        let alert_key = AlertKey::server(NotificationEvent::ProxyDown, key);
        match found {
            Probe::Answered { restart_count } => {
                // Docker restarted the container by its restart policy since
                // the last probe that answered: it stopped or was killed.
                let rose = state.restart_count.is_some_and(|previous| restart_count > previous);
                let was_alerted = state.alerted;
                if state.failures > 0 {
                    info!(server = %key, proxy = %proxy_name, "the proxy answers again after {} failed probes", state.failures);
                }
                state = Remembered { restart_count: Some(restart_count), ..Remembered::default() };
                self.remember(key, state).await;
                let recovered = notify_recovery(
                    db,
                    &alert_key,
                    oxploy_notifications::fanout::proxy_recovered_message(name, &proxy_name)
                        .server(key),
                )
                .await
                .is_some_and(|outcome| outcome.was_sent());
                if rose && !was_alerted && !recovered {
                    info!(server = %key, proxy = %proxy_name, restart_count, "Docker restarted the proxy on its own since the last probe; telling the channels");
                    notify_event(
                        db,
                        NotificationEvent::ProxyDown,
                        oxploy_notifications::fanout::proxy_restarted_message(
                            name,
                            &proxy_name,
                            restart_count,
                        )
                        .server(key),
                    )
                    .await;
                }
            }
            Probe::Failed { reason } => {
                state.failures = state.failures.saturating_add(1);
                if !state.restart_due() {
                    self.remember(key, state).await;
                    return;
                }
                warn!(server = %key, proxy = %proxy_name, failures = state.failures, %reason, "the proxy is not answering; restarting its container");
                let restart_error = match ctx
                    .docker()
                    .restart_container(proxy.container_name(), Some(10))
                    .await
                {
                    Ok(()) => {
                        info!(server = %key, proxy = %proxy_name, "the proxy container was restarted");
                        None
                    }
                    Err(e) => {
                        warn!(server = %key, proxy = %proxy_name, error = %e, "the proxy container could not be restarted");
                        Some(e.to_string())
                    }
                };
                notify_firing(
                    db,
                    &alert_key,
                    oxploy_notifications::fanout::proxy_down_message(
                        name,
                        &proxy_name,
                        state.failures,
                        &reason,
                        restart_error.as_deref(),
                    )
                    .server(key),
                    ThrottlePolicy::default(),
                )
                .await;
                state.alerted = true;
                self.remember(key, state).await;
            }
        }
    }
}
