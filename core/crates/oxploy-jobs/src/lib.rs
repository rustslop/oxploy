#![doc = include_str!("../README.md")]
#![warn(missing_docs)]
#![deny(unsafe_code)]

pub mod backup;
pub mod build;
pub mod cancel;
pub mod cleanup;
pub mod deploy;
pub mod incremental_backup;
pub mod job;
pub mod layer;
pub mod queue;
pub mod restore;
pub mod scheduler;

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

    /// Advisory lock not available (another deployment in progress).
    #[error(
        "advisory lock not available for server {server_id}: deployment for {app_name} already in progress"
    )]
    LockNotAvailable {
        /// The server ID.
        server_id: String,
        /// The application name.
        app_name: String,
    },

    /// Build type is not yet supported.
    #[error("unsupported build type: {0}")]
    UnsupportedBuildType(String),

    /// Cannot cancel a deployment that is not in a running state.
    #[error("cannot cancel deployment {deployment_id}: current status is {current_status}, expected Running")]
    CancelNotRunning {
        /// The deployment ID that was requested to be cancelled.
        deployment_id: String,
        /// The current status of the deployment.
        current_status: String,
    },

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
    fn job_error_display_lock_not_available() {
        let err = JobError::LockNotAvailable {
            server_id: "srv_1".to_string(),
            app_name: "my-app".to_string(),
        };
        let msg = err.to_string();
        assert!(msg.contains("srv_1"));
        assert!(msg.contains("my-app"));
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

    #[test]
    fn job_error_display_cancel_not_running() {
        let err = JobError::CancelNotRunning {
            deployment_id: "dep_42".to_string(),
            current_status: "Done".to_string(),
        };
        let msg = err.to_string();
        assert!(msg.contains("dep_42"));
        assert!(msg.contains("Done"));
        assert!(msg.contains("cannot cancel deployment"));
    }

    #[test]
    fn job_error_cancel_not_running_with_none_status() {
        let err = JobError::CancelNotRunning {
            deployment_id: "dep_99".to_string(),
            current_status: "None".to_string(),
        };
        let msg = err.to_string();
        assert!(msg.contains("dep_99"));
    }
}
