//! Managed databases come back after their host restarts: their containers, and the TLS
//! listeners beside them, run with the restart policy `unless-stopped`.
//!
//! A container gets the policy once it is healthy, never at creation: a first start that
//! fails has to stay stopped for the deploy to see it. The containers that were made before
//! are given it without being restarted.

use std::time::Duration;

use oxploy_infra::databases::{DatabaseRecord, Engine, all_databases, tls_listener_name};
use oxploy_infra::db::entities::enums::ApplicationStatus;
use oxploy_infra::docker::DockerClient;
use oxploy_infra::error::InfraError;
use oxploy_infra::server::ServerContext;
use sea_orm::DatabaseConnection;
use tracing::{info, warn};

const RETRY_INTERVAL: Duration = Duration::from_secs(600);

fn is_absent(error: &InfraError) -> bool {
    matches!(
        error,
        InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })
    )
}

/// Give one container the policy. A container that is not there is left be, and a failure
/// is logged and returned as `false`.
pub async fn keep_running(docker: &DockerClient, name: &str) -> bool {
    match docker.restart_unless_stopped(name).await {
        Ok(changed) => {
            if changed {
                info!(container = name, "the container now restarts unless it is stopped");
            }
            true
        }
        Err(error) if is_absent(&error) => true,
        Err(error) => {
            warn!(container = name, %error, "the restart policy of the container could not be set");
            false
        }
    }
}

/// Whether the container of a database in `status`, `running` or not, is given the policy.
/// An idle database was stopped by its user, and one that is deploying gets it when its
/// deploy ends.
const fn wants_policy(status: ApplicationStatus, running: bool) -> bool {
    match status {
        ApplicationStatus::Done | ApplicationStatus::Exited => true,
        ApplicationStatus::Error | ApplicationStatus::Degraded | ApplicationStatus::Restarting => {
            running
        }
        ApplicationStatus::Idle | ApplicationStatus::Running | ApplicationStatus::Paused => false,
    }
}

async fn apply(
    db: &DatabaseConnection,
    engine: Engine,
    row: &DatabaseRecord,
) -> Result<(), String> {
    let ctx =
        ServerContext::resolve(db, row.server_id.as_deref()).await.map_err(|e| e.to_string())?;
    let docker = ctx.docker();
    let applied = match docker.inspect_container(&row.app_name).await {
        Ok(inspect) => {
            let running = inspect.state.is_some_and(|state| state.running.unwrap_or(false));
            if wants_policy(row.application_status, running) {
                let mut ok = keep_running(docker, &row.app_name).await;
                if row.enable_ssl && engine.tls_listener().is_some() {
                    ok &= keep_running(docker, &tls_listener_name(&row.app_name)).await;
                }
                ok.then_some(()).ok_or_else(|| "the policy was not set".to_owned())
            } else {
                Ok(())
            }
        }
        Err(error) if is_absent(&error) => Ok(()),
        Err(error) => Err(error.to_string()),
    };
    ctx.close().await;
    applied
}

/// Give every deployed database the policy, and say how many could not be seen to.
///
/// # Errors
///
/// What reading the database rows returns.
pub async fn reconcile(db: &DatabaseConnection) -> Result<usize, sea_orm::DbErr> {
    let mut failed = 0;
    for (engine, row) in all_databases(db).await? {
        if matches!(row.application_status, ApplicationStatus::Idle | ApplicationStatus::Running) {
            continue;
        }
        if let Err(error) = apply(db, engine, &row).await {
            warn!(database = %row.app_name, %error, "the database keeps its old restart policy");
            failed += 1;
        }
    }
    Ok(failed)
}

/// Run [`reconcile`] until it has seen to every database, or the server shuts down.
pub(crate) async fn reconcile_until_done(
    db: DatabaseConnection,
    mut signal: tokio::sync::watch::Receiver<bool>,
) {
    while !*signal.borrow() {
        match reconcile(&db).await {
            Ok(0) => break,
            Ok(failed) => info!(failed, "some databases will be seen to again"),
            Err(error) => warn!(%error, "the databases could not be read"),
        }
        tokio::select! {
            // A sleep dropped midway only delays the next pass.
            () = tokio::time::sleep(RETRY_INTERVAL) => {}
            // Reading the channel, which holds no state that a drop could lose.
            _ = signal.changed() => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stopped_or_deploying_database_keeps_its_policy() {
        for running in [false, true] {
            assert!(!wants_policy(ApplicationStatus::Idle, running));
            assert!(!wants_policy(ApplicationStatus::Running, running));
            assert!(wants_policy(ApplicationStatus::Done, running));
        }
        assert!(wants_policy(ApplicationStatus::Error, true));
        assert!(!wants_policy(ApplicationStatus::Error, false));
    }
}
