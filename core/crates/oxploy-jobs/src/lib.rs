#![doc = include_str!("../README.md")]
#![warn(missing_docs)]
#![deny(unsafe_code)]

pub mod backup;
pub mod build;
pub mod restore;
pub mod cleanup;
pub mod deploy;
pub mod job;
pub mod layer;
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
    #[error("advisory lock not available for server {server_id}: deployment for {app_name} already in progress")]
    LockNotAvailable {
        /// The server ID.
        server_id: String,
        /// The application name.
        app_name: String,
    },

    /// Build type is not yet supported.
    #[error("unsupported build type: {0}")]
    UnsupportedBuildType(String),

    /// Generic error.
    #[error("{0}")]
    Other(String),
}

/// Result type for job operations.
pub type JobResult<T> = Result<T, JobError>;
