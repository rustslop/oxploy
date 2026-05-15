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

define_id!(ApplicationId, "app");
define_id!(ComposeId, "cmp");
define_id!(DeploymentId, "dpl");
define_id!(ServerId, "srv");
define_id!(ProjectId, "prj");
define_id!(EnvironmentId, "env");
define_id!(DomainId, "dom");
define_id!(CertificateId, "crt");
define_id!(MountId, "mnt");
define_id!(PortId, "prt");
define_id!(RedirectId, "rdr");
define_id!(SecurityId, "sec");
define_id!(ScheduleId, "sch");
define_id!(BackupId, "bkp");
define_id!(VolumeBackupId, "vbk");
define_id!(DestinationId, "dst");
define_id!(RegistryId, "reg");
define_id!(SshKeyId, "ssh");
define_id!(GitProviderId, "git");
define_id!(GithubId, "gh");
define_id!(GitlabId, "gl");
define_id!(BitbucketId, "bb");
define_id!(GiteaId, "gt");
define_id!(NotificationId, "ntf");
define_id!(PreviewDeploymentId, "prv");
define_id!(UserId, "usr");
define_id!(OrganizationId, "org");
define_id!(MemberId, "mbr");
define_id!(InvitationId, "inv");
define_id!(OrganizationRoleId, "orl");
define_id!(AuditLogId, "aud");
define_id!(SessionId, "ses");
define_id!(ApiKeyId, "apk");
define_id!(RollbackId, "rll");
define_id!(DatabaseId, "dbs");
define_id!(RedisId, "rds");
define_id!(TagId, "tag");
define_id!(PatchId, "pch");
define_id!(WebServerSettingsId, "wss");
define_id!(SsoProviderId, "sso");
define_id!(MonitoringId, "mon");

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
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
