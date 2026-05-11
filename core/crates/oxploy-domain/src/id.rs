//! ULID-based ID newtypes for all domain entities.
//!
//! Each ID type is a strongly-typed wrapper around a ULID string, providing
//! type safety and preventing accidental mixing of entity IDs.
//!
//! # Example
//! ```ignore
//! use oxploy_domain::id::ApplicationId;
//! let app_id = ApplicationId::new();
//! println!("App ID: {}", app_id.to_string());
//! ```

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use ulid::Ulid;

use crate::error::DomainError;

// ---------------------------------------------------------------------------
// Macro to define ID newtypes
// ---------------------------------------------------------------------------

macro_rules! define_id {
    (
        $(#[$meta:meta])*
        $name:ident,
        $prefix:literal
    ) => {
        $(#[$meta])*
        #[doc = concat!("Unique identifier for ", stringify!($name), ".")]
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Ulid);

        impl $name {
            /// Generate a new unique ID.
            #[must_use]
            pub fn new() -> Self {
                Self(Ulid::new())
            }

            /// Parse an ID from a ULID string.
            ///
            /// # Errors
            ///
            /// Returns [`DomainError::InvalidUlid`] if the string is not a valid ULID.
            pub fn parse(s: &str) -> Result<Self, DomainError> {
                let ulid = Ulid::from_string(s)
                    .map_err(|_| DomainError::InvalidUlid(s.to_owned()))?;
                Ok(Self(ulid))
            }

            /// Get the underlying ULID.
            #[must_use]
            pub const fn ulid(&self) -> Ulid {
                self.0
            }

            /// Convert to a string (owned).
            #[must_use]
            pub fn to_string(&self) -> String {
                self.0.to_string()
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        impl FromStr for $name {
            type Err = DomainError;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::parse(s)
            }
        }

        impl From<Ulid> for $name {
            fn from(ulid: Ulid) -> Self {
                Self(ulid)
            }
        }

        impl From<$name> for Ulid {
            fn from(id: $name) -> Self {
                id.0
            }
        }
    };
}

// ---------------------------------------------------------------------------
// Entity IDs
// ---------------------------------------------------------------------------

/// Unique identifier for an application.
define_id!(ApplicationId, "app");

/// Unique identifier for a compose service.
define_id!(ComposeId, "cmp");

/// Unique identifier for a deployment.
define_id!(DeploymentId, "dpl");

/// Unique identifier for a remote server.
define_id!(ServerId, "srv");

/// Unique identifier for a project.
define_id!(ProjectId, "prj");

/// Unique identifier for an environment.
define_id!(EnvironmentId, "env");

/// Unique identifier for a domain.
define_id!(DomainId, "dom");

/// Unique identifier for a certificate.
define_id!(CertificateId, "crt");

/// Unique identifier for a volume mount.
define_id!(MountId, "mnt");

/// Unique identifier for a published port.
define_id!(PortId, "prt");

/// Unique identifier for a redirect rule.
define_id!(RedirectId, "rdr");

/// Unique identifier for a security (basic auth) entry.
define_id!(SecurityId, "sec");

/// Unique identifier for a cron schedule.
define_id!(ScheduleId, "sch");

/// Unique identifier for a backup.
define_id!(BackupId, "bkp");

/// Unique identifier for a volume backup.
define_id!(VolumeBackupId, "vbk");

/// Unique identifier for a backup destination.
define_id!(DestinationId, "dst");

/// Unique identifier for a registry.
define_id!(RegistryId, "reg");

/// Unique identifier for an SSH key.
define_id!(SshKeyId, "ssh");

/// Unique identifier for a Git provider.
define_id!(GitProviderId, "git");

/// Unique identifier for a GitHub provider.
define_id!(GithubId, "gh");

/// Unique identifier for a GitLab provider.
define_id!(GitlabId, "gl");

/// Unique identifier for a Bitbucket provider.
define_id!(BitbucketId, "bb");

/// Unique identifier for a Gitea provider.
define_id!(GiteaId, "gt");

/// Unique identifier for a notification.
define_id!(NotificationId, "ntf");

/// Unique identifier for a preview deployment.
define_id!(PreviewDeploymentId, "prv");

/// Unique identifier for a user.
define_id!(UserId, "usr");

/// Unique identifier for an organization.
define_id!(OrganizationId, "org");

/// Unique identifier for an organization member.
define_id!(MemberId, "mbr");

/// Unique identifier for an organization invitation.
define_id!(InvitationId, "inv");

/// Unique identifier for an organization role.
define_id!(OrganizationRoleId, "orl");

/// Unique identifier for an audit log entry.
define_id!(AuditLogId, "aud");

/// Unique identifier for a session.
define_id!(SessionId, "ses");

/// Unique identifier for an API key.
define_id!(ApiKeyId, "apk");

/// Unique identifier for a rollback.
define_id!(RollbackId, "rll");

/// Unique identifier for a database service.
define_id!(DatabaseId, "dbs");

/// Unique identifier for a Redis service.
define_id!(RedisId, "rds");

/// Unique identifier for a tag.
define_id!(TagId, "tag");

/// Unique identifier for a patch.
define_id!(PatchId, "pch");

/// Unique identifier for a web server settings record.
define_id!(WebServerSettingsId, "wss");

/// Unique identifier for an SSO provider.
define_id!(SsoProviderId, "sso");

/// Unique identifier for a monitoring service.
define_id!(MonitoringId, "mon");

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_id_roundtrip() {
        let id = ApplicationId::new();
        let s = id.to_string();
        assert_eq!(s.len(), 26);
        let parsed = ApplicationId::parse(&s).map_err(|e| e.to_string());
        assert!(parsed.is_ok());
        assert_eq!(id, parsed.unwrap());
    }

    #[test]
    fn application_id_display() {
        let id = ApplicationId::new();
        let displayed = format!("{id}");
        assert_eq!(displayed.len(), 26);
    }

    #[test]
    fn server_id_default() {
        let id = ServerId::default();
        let _ = format!("{id}");
    }

    #[test]
    fn invalid_ulid_rejected() {
        let result = ProjectId::parse("not-a-ulid");
        assert!(result.is_err());
    }

    #[test]
    fn from_ulid_conversion() {
        let ulid = Ulid::new();
        let app_id: ApplicationId = ulid.into();
        let back: Ulid = app_id.into();
        assert_eq!(ulid, back);
    }
}
