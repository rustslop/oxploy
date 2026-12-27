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

    /// A reference to a secret of a vault provider is not
    /// `${{vault.provider/name}}` (P15.S05).
    #[error("not a reference to a secret: {reference}; write ${{{{vault.provider/name}}}}")]
    InvalidVaultReference {
        /// The reference as it was written.
        reference: String,
    },

    /// The value of a secret a reference names was not read before the
    /// environment was resolved (P15.S05).
    #[error("the secret of a vault provider was not read: {reference}")]
    VaultSecretUnresolved {
        /// The reference as it is written, without `vault.`.
        reference: String,
    },

    /// A reference `[[NAME]]` names no instance variable (P15.S06, ENV-011).
    #[error(
        "[[{name}]] is not an instance variable: define it among the instance variables or remove the reference"
    )]
    UnknownInstanceVariable {
        /// The name as it was written between the brackets.
        name: String,
    },

    /// A reference `[[NAME]]` names an instance variable that has no value
    /// (P15.S06, ENV-011).
    #[error("the instance variable {name} has no value, so it cannot be put in a deployment")]
    EmptyInstanceVariable {
        /// The name as it was written between the brackets.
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

    /// The name belongs to a container of the panel itself.
    #[error("the name '{0}' is taken by Oxploy itself: choose another")]
    ReservedAppName(String),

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn env_resolution_display() {
        let err = DomainError::EnvResolution { name: "DATABASE_URL".to_string() };
        assert!(err.to_string().contains("DATABASE_URL"));
    }

    #[test]
    fn circular_env_display() {
        let err = DomainError::CircularEnvReference { name: "VAR".to_string() };
        assert!(err.to_string().contains("circular"));
        assert!(err.to_string().contains("VAR"));
    }

    #[test]
    fn invalid_ulid_display() {
        let err = DomainError::InvalidUlid("not-a-ulid".to_string());
        assert!(err.to_string().contains("not-a-ulid"));
    }

    #[test]
    fn invalid_path_display() {
        let err = DomainError::InvalidPath {
            path: PathBuf::from("/etc/shadow"),
            reason: "not allowed".to_string(),
        };
        let msg = err.to_string();
        assert!(msg.contains("/etc/shadow"));
    }

    #[test]
    fn path_traversal_display() {
        let err = DomainError::PathTraversal { path: PathBuf::from("/etc/passwd") };
        assert!(err.to_string().contains("traversal"));
        assert!(err.to_string().contains("/etc/passwd"));
    }

    #[test]
    fn not_found_display() {
        let err = DomainError::NotFound {
            resource_type: "application".to_string(),
            id: "abc".to_string(),
        };
        let msg = err.to_string();
        assert!(msg.contains("application"));
        assert!(msg.contains("abc"));
    }

    #[test]
    fn permission_denied_display() {
        let err = DomainError::PermissionDenied {
            action: "delete".to_string(),
            resource_type: "server".to_string(),
        };
        let msg = err.to_string();
        assert!(msg.contains("delete"));
        assert!(msg.contains("server"));
    }

    #[test]
    fn invalid_cron_display() {
        let err = DomainError::InvalidCronExpression("bad".to_string());
        assert!(err.to_string().contains("bad"));
    }

    #[test]
    fn invalid_compose_yaml_display() {
        let err = DomainError::InvalidComposeYaml("missing services".to_string());
        assert!(err.to_string().contains("missing services"));
    }
}
