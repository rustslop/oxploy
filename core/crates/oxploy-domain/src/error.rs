//! Error types for the domain layer.

use std::path::PathBuf;

/// Errors that can occur within the domain layer.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum DomainError {
    /// An environment variable could not be resolved.
    #[error("failed to resolve environment variable: {name}")]
    EnvResolution {
        /// The name of the environment variable that could not be resolved.
        name: String,
    },

    /// A circular reference was detected in environment variable resolution.
    #[error("circular environment variable reference detected: {name}")]
    CircularEnvReference {
        /// The name of the variable causing the cycle.
        name: String,
    },

    /// An invalid ULID was encountered.
    #[error("invalid ULID: {0}")]
    InvalidUlid(String),

    /// An invalid path was provided.
    #[error("invalid path: {path}")]
    InvalidPath {
        /// The path that was invalid.
        path: PathBuf,
        /// The reason the path was invalid.
        reason: String,
    },

    /// A path traversal attempt was detected.
    #[error("path traversal detected: {path}")]
    PathTraversal {
        /// The path that contained traversal components.
        path: PathBuf,
    },

    /// An entity was not found.
    #[error("{resource_type} not found: {id}")]
    NotFound {
        /// The type of resource that was not found.
        resource_type: String,
        /// The ID of the resource that was not found.
        id: String,
    },

    /// An entity already exists.
    #[error("{resource_type} already exists: {id}")]
    AlreadyExists {
        /// The type of resource that already exists.
        resource_type: String,
        /// The ID of the existing resource.
        id: String,
    },

    /// A permission was denied.
    #[error("permission denied: {action} on {resource_type}")]
    PermissionDenied {
        /// The action that was denied.
        action: String,
        /// The resource type the action was denied on.
        resource_type: String,
    },

    /// An invalid application name was provided.
    #[error("invalid application name: {0}")]
    InvalidAppName(String),

    /// An invalid domain was provided.
    #[error("invalid domain: {0}")]
    InvalidDomain(String),

    /// An invalid cron expression was provided.
    #[error("invalid cron expression: {0}")]
    InvalidCronExpression(String),

    /// An invalid Traefik configuration was provided.
    #[error("invalid traefik configuration: {0}")]
    InvalidTraefikConfig(String),

    /// A configuration value is missing.
    #[error("missing configuration: {0}")]
    MissingConfig(String),

    /// An invalid Docker Compose YAML was provided.
    #[error("invalid compose YAML: {0}")]
    InvalidComposeYaml(String),
}
