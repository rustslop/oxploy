#![doc = include_str!("../README.md")]
#![warn(missing_docs)]
#![deny(unsafe_code)]

pub mod acme;
pub mod app_health;
pub mod automation;
pub mod automation_config;
pub mod automation_schedule;
pub mod automation_sync;
pub mod backup;
pub mod backup_safety;
pub mod build;
pub mod build_resource;
pub mod cancel;
pub mod catchup;
pub mod cleanup;
pub mod cloud_builder;
pub mod cloud_provision;
pub mod compose_builder;
pub mod compose_magic;
pub mod concurrency;
pub mod db_deploy;
pub mod db_import;
pub mod db_restart;
pub mod db_tls;
pub mod dependencies;
pub mod deploy;
mod deploy_hooks;
pub mod devtools;
pub mod digest;
pub mod dns_check;
pub mod edge_cache;
pub mod git_token;
pub mod github_app;
pub mod host_claim;
mod image_labels;
mod instance;
pub mod job;
pub mod log_cleanup;
pub mod monitoring;
pub mod observability;
mod orphan;
mod pg_data;
pub mod preset;
pub mod preview_data;
pub mod proxy_ops;
pub mod proxy_reconcile;
pub mod proxy_routes;
pub mod proxy_watchdog;
pub mod queue;
pub mod reconcile;
pub mod recovery;
pub mod redact;
mod restart_policy;
pub mod restore;
pub mod restore_plan;
pub mod rollback;
pub mod scale_to_zero;
pub mod schedule_history;
pub mod scheduler;
pub mod secrets;
pub mod server_health;
pub mod server_patching;
pub mod server_transfer;
pub mod supervision;
pub mod tasks;
pub mod timezone;
pub mod token_expiry;
pub mod traffic;
pub mod transfer;
mod vault;
mod volume_swap;
pub mod wal_archive;
pub mod worker;

/// Fire-and-forget notification fan-out for job completion events
/// (notifications-git task 1).
///
/// Job outcomes must never fail because a notification channel is down —
/// errors are logged and swallowed. The work is done by
/// [`oxploy_notifications::fanout::notify`], which any crate that depends on
/// the notifications crate can call the same way.
pub async fn notify_event(
    db: &sea_orm::DatabaseConnection,
    event: oxploy_notifications::NotificationEvent,
    message: oxploy_notifications::NotificationMessage,
) {
    oxploy_notifications::fanout::notify(db, event, message).await;
}

/// Fire-and-forget persistent throttled alert dispatch for state-based checks
/// (NTF-019, NTF-020).
///
/// Sends on transition from `ok` to `firing` and when the condition persists
/// past `policy.realert_interval` (default 6 hours). Deployment and backup
/// results bypass throttling. Never fails the caller.
pub async fn notify_firing(
    db: &sea_orm::DatabaseConnection,
    key: &oxploy_notifications::AlertKey,
    message: oxploy_notifications::NotificationMessage,
    policy: oxploy_notifications::ThrottlePolicy,
) -> Option<oxploy_notifications::ThrottleOutcome> {
    oxploy_notifications::throttle::notify_firing(db, key, message, policy).await
}

/// Fire-and-forget recovery dispatch for state-based checks (NTF-020).
///
/// Sends one recovery message when `key` transitions from `firing` to `ok` in
/// Postgres, and nothing when `key` is not firing. Never fails the caller.
pub async fn notify_recovery(
    db: &sea_orm::DatabaseConnection,
    key: &oxploy_notifications::AlertKey,
    recovery_message: oxploy_notifications::NotificationMessage,
) -> Option<oxploy_notifications::ThrottleOutcome> {
    oxploy_notifications::throttle::notify_recovery(db, key, recovery_message).await
}

/// Job execution error type.
#[derive(Debug, thiserror::Error)]
pub enum JobError {
    /// Docker API error.
    #[error("docker error: {0}")]
    Docker(#[from] bollard::errors::Error),

    /// Database error.
    #[error("database error: {0}")]
    Database(#[from] sea_orm::DbErr),

    /// IO error.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// Infrastructure layer error (Docker, SSH, Git, S3).
    #[error("infrastructure error: {0}")]
    Infra(#[from] oxploy_infra::error::InfraError),

    /// Domain layer error (env resolution, path validation, etc.).
    #[error("domain error: {0}")]
    Domain(#[from] oxploy_domain::DomainError),

    /// S3 storage error.
    #[error("s3 error: {0}")]
    S3(#[from] oxploy_infra::s3::S3Error),

    /// Build failed with a specific error message.
    #[error("build failed: {0}")]
    BuildFailed(String),

    /// Deployment failed with a specific error message.
    #[error("deploy failed: {0}")]
    DeployFailed(String),

    /// Restore failed with a specific error message.
    #[error("restore failed: {0}")]
    RestoreFailed(String),

    /// A resource was not found.
    #[error("{resource_type} not found: {id}")]
    NotFound {
        /// The type of resource that was not found.
        resource_type: String,
        /// The ID of the resource.
        id: String,
    },

    /// Build type is not yet supported.
    #[error("unsupported build type: {0}")]
    UnsupportedBuildType(String),

    /// The job was asked to stop, and its handler stopped it.
    #[error("cancelled while running")]
    Cancelled,

    /// The job had nothing left to do, and ends as cancelled.
    #[error("skipped: {0}")]
    Skipped(String),

    /// Generic error.
    #[error("{0}")]
    Other(String),
}

/// Result type for job operations.
pub type JobResult<T> = Result<T, JobError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_error_display_database() {
        let err = JobError::Database(sea_orm::DbErr::RecordNotFound("test".to_string()));
        let msg = err.to_string();
        assert!(msg.contains("database error"));
    }

    #[test]
    fn job_error_display_io() {
        let err = JobError::Io(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "pipe broke"));
        let msg = err.to_string();
        assert!(msg.contains("io error"));
    }

    #[test]
    fn job_error_display_build_failed() {
        let err = JobError::BuildFailed("docker build exit 1".to_string());
        let msg = err.to_string();
        assert!(msg.contains("build failed"));
        assert!(msg.contains("docker build exit 1"));
    }

    #[test]
    fn job_error_display_deploy_failed() {
        let err = JobError::DeployFailed("swarm update error".to_string());
        let msg = err.to_string();
        assert!(msg.contains("deploy failed"));
    }

    #[test]
    fn job_error_display_not_found() {
        let err = JobError::NotFound {
            resource_type: "application".to_string(),
            id: "app_123".to_string(),
        };
        let msg = err.to_string();
        assert!(msg.contains("application"));
        assert!(msg.contains("app_123"));
    }

    #[test]
    fn job_error_display_unsupported_build_type() {
        let err = JobError::UnsupportedBuildType("nixpacks".to_string());
        let msg = err.to_string();
        assert!(msg.contains("nixpacks"));
    }

    #[test]
    fn job_error_display_other() {
        let err = JobError::Other("something went wrong".to_string());
        let msg = err.to_string();
        assert_eq!(msg, "something went wrong");
    }

    #[test]
    fn job_error_restore_failed() {
        let err = JobError::RestoreFailed("pg_restore failed".to_string());
        let msg = err.to_string();
        assert!(msg.contains("restore failed"));
    }
}
