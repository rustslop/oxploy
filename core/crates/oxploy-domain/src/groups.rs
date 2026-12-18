//! Groups and per-resource capabilities (IAM-032, IAM-033).
//!
//! A group holds permissions (`"resource:action"`) and capability grants
//! (`"resource.capability"`), and a member of a group inherits both. Each
//! organization has one built-in `everyone` group, whose grants every member
//! of the organization has, whether or not anyone added them to it.
//!
//! A capability is what lets a member read logs, inspect a container, open a
//! terminal, attach a resource to a server or list processes, separately from
//! the read, write and execute permissions on the resource: reading the logs
//! of an application does not open a terminal in it.

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::error::DomainError;
use crate::permissions::{Permission, PermissionSet};

/// The name of the built-in group of every organization. No other group of
/// the organization may take it.
pub const EVERYONE_GROUP_NAME: &str = "everyone";

/// The kinds a capability is granted on.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityResource {
    /// A server: its journal, its processes, its shell, and any container on it.
    Server,
    /// An application's containers.
    Application,
    /// A compose's containers.
    Compose,
    /// A database's containers.
    Database,
    /// A redis service's containers.
    Redis,
    /// The output of a deployment, which the panel keeps itself.
    Deployment,
}

impl CapabilityResource {
    /// Every kind, in the order the matrix lists them.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::Server,
            Self::Application,
            Self::Compose,
            Self::Database,
            Self::Redis,
            Self::Deployment,
        ]
    }

    /// Whether the kind is a container on a server, so that a grant on
    /// [`Self::Server`] of the same capability covers it too.
    #[must_use]
    pub const fn is_container_backed(self) -> bool {
        matches!(self, Self::Application | Self::Compose | Self::Database | Self::Redis)
    }
}

impl fmt::Display for CapabilityResource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Server => "server",
            Self::Application => "application",
            Self::Compose => "compose",
            Self::Database => "database",
            Self::Redis => "redis",
            Self::Deployment => "deployment",
        })
    }
}

impl FromStr for CapabilityResource {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "server" => Ok(Self::Server),
            "application" => Ok(Self::Application),
            "compose" => Ok(Self::Compose),
            "database" => Ok(Self::Database),
            "redis" => Ok(Self::Redis),
            "deployment" => Ok(Self::Deployment),
            other => Err(unknown(other, "capability resource")),
        }
    }
}

/// What a capability lets its holder do.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Read the logs of the resource.
    Logs,
    /// Inspect the containers of the resource.
    Inspect,
    /// Open a shell in the resource, and run a command in it.
    Terminal,
    /// Point an application, compose, database or redis service at a server.
    Attach,
    /// List the processes that run on a server.
    Processes,
}

impl Capability {
    /// Every capability, in the order the matrix lists them.
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[Self::Logs, Self::Inspect, Self::Terminal, Self::Attach, Self::Processes]
    }

    /// The capabilities that mean something on `resource`: the others have
    /// no route to open, so a group cannot hold them for that kind.
    #[must_use]
    pub const fn valid_on(self, resource: CapabilityResource) -> bool {
        match self {
            Self::Logs => true,
            Self::Inspect | Self::Terminal => matches!(
                resource,
                CapabilityResource::Server
                    | CapabilityResource::Application
                    | CapabilityResource::Compose
                    | CapabilityResource::Database
                    | CapabilityResource::Redis
            ),
            Self::Attach | Self::Processes => matches!(resource, CapabilityResource::Server),
        }
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Logs => "logs",
            Self::Inspect => "inspect",
            Self::Terminal => "terminal",
            Self::Attach => "attach",
            Self::Processes => "processes",
        })
    }
}

impl FromStr for Capability {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "logs" => Ok(Self::Logs),
            "inspect" => Ok(Self::Inspect),
            "terminal" => Ok(Self::Terminal),
            "attach" => Ok(Self::Attach),
            "processes" => Ok(Self::Processes),
            other => Err(unknown(other, "capability")),
        }
    }
}

fn unknown(value: &str, what: &str) -> DomainError {
    DomainError::PermissionDenied {
        action: "parse".to_owned(),
        resource_type: format!("unknown {what}: {value}"),
    }
}

/// One capability on one kind of resource, written `"resource.capability"`
/// (for example `"application.logs"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CapabilityGrant {
    /// The kind the capability is granted on.
    pub resource: CapabilityResource,
    /// The capability.
    pub capability: Capability,
}

impl CapabilityGrant {
    /// A grant of `capability` on `resource`.
    #[must_use]
    pub const fn new(resource: CapabilityResource, capability: Capability) -> Self {
        Self { resource, capability }
    }
}

impl fmt::Display for CapabilityGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.resource, self.capability)
    }
}

impl FromStr for CapabilityGrant {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (resource, capability) =
            s.split_once('.').ok_or_else(|| DomainError::PermissionDenied {
                action: "parse".to_owned(),
                resource_type: format!(
                    "invalid capability grant: {s} (expected \"resource.capability\")"
                ),
            })?;
        let grant = Self {
            resource: CapabilityResource::from_str(resource)?,
            capability: Capability::from_str(capability)?,
        };
        if !grant.capability.valid_on(grant.resource) {
            return Err(DomainError::PermissionDenied {
                action: "parse".to_owned(),
                resource_type: format!("{} is not a capability of a {resource}", grant.capability),
            });
        }
        Ok(grant)
    }
}

/// The capabilities a principal holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilitySet(BTreeSet<CapabilityGrant>);

impl CapabilitySet {
    /// No capability.
    #[must_use]
    pub const fn new() -> Self {
        Self(BTreeSet::new())
    }

    /// Add a grant. A grant that is not valid on its kind is left out.
    pub fn grant(&mut self, resource: CapabilityResource, capability: Capability) -> bool {
        if capability.valid_on(resource) {
            self.0.insert(CapabilityGrant::new(resource, capability))
        } else {
            false
        }
    }

    /// Add every grant of `other`.
    pub fn merge(&mut self, other: &Self) {
        self.0.extend(other.0.iter().copied());
    }

    /// Every grant, sorted.
    pub fn iter(&self) -> impl Iterator<Item = &CapabilityGrant> {
        self.0.iter()
    }

    /// The grants, sorted, as `"resource.capability"` strings.
    #[must_use]
    pub fn to_strings(&self) -> Vec<String> {
        self.0.iter().map(ToString::to_string).collect()
    }

    /// Whether the holder has `capability` on `resource`. On a container of
    /// an application, compose, database or redis service, the same
    /// capability granted on the server covers it.
    #[must_use]
    pub fn has(&self, resource: CapabilityResource, capability: Capability) -> bool {
        self.0.contains(&CapabilityGrant::new(resource, capability))
            || (resource.is_container_backed()
                && self.0.contains(&CapabilityGrant::new(CapabilityResource::Server, capability)))
    }

    /// Read a stored JSON array of `"resource.capability"` strings.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::PermissionDenied`] when the value is not an
    /// array, or when an entry is not a valid grant for its kind.
    pub fn parse_json(value: &serde_json::Value) -> Result<Self, DomainError> {
        let entries = value.as_array().ok_or_else(|| DomainError::PermissionDenied {
            action: "parse".to_owned(),
            resource_type: "capabilities must be a JSON array".to_owned(),
        })?;
        let mut set = Self::new();
        for entry in entries {
            let raw = entry.as_str().ok_or_else(|| DomainError::PermissionDenied {
                action: "parse".to_owned(),
                resource_type: "capability grants must be strings".to_owned(),
            })?;
            set.0.insert(CapabilityGrant::from_str(raw)?);
        }
        Ok(set)
    }

    /// The grants as the JSON array that [`Self::parse_json`] reads.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self.to_strings()).unwrap_or(serde_json::Value::Array(Vec::new()))
    }
}

/// What a new `everyone` group starts with.
///
/// It is what a member could read before capabilities existed, and what the
/// migration gives the organizations that exist when it runs. A terminal and
/// attaching to a server are not in it; those an admin grants.
#[must_use]
pub fn default_everyone_capabilities() -> CapabilitySet {
    let mut set = CapabilitySet::new();
    for resource in [
        CapabilityResource::Server,
        CapabilityResource::Application,
        CapabilityResource::Compose,
        CapabilityResource::Database,
        CapabilityResource::Redis,
    ] {
        set.grant(resource, Capability::Logs);
        set.grant(resource, Capability::Inspect);
    }
    set.grant(CapabilityResource::Deployment, Capability::Logs);
    set.grant(CapabilityResource::Server, Capability::Processes);
    set
}

/// Read a stored JSON array of `"resource:action"` permissions.
///
/// # Errors
///
/// Returns [`DomainError::PermissionDenied`] when the value is not an array
/// or an entry is not a permission.
pub fn parse_permission_json(value: &serde_json::Value) -> Result<PermissionSet, DomainError> {
    let entries = value.as_array().ok_or_else(|| DomainError::PermissionDenied {
        action: "parse".to_owned(),
        resource_type: "permissions must be a JSON array".to_owned(),
    })?;
    let mut set = PermissionSet::new();
    for entry in entries {
        let raw = entry.as_str().ok_or_else(|| DomainError::PermissionDenied {
            action: "parse".to_owned(),
            resource_type: "permissions must be strings".to_owned(),
        })?;
        set.insert(Permission::from_str(raw)?);
    }
    Ok(set)
}

/// The permissions of a group, cut to what an admin of the organization may
/// do: a group cannot hand out what only an owner has.
#[must_use]
pub fn bound_group_permissions(granted: &PermissionSet) -> PermissionSet {
    granted.intersect(&PermissionSet::admin_role())
}

/// The matrix of capabilities: for each kind, the capabilities that are
/// valid on it.
#[must_use]
pub fn capability_matrix() -> Vec<(CapabilityResource, Vec<Capability>)> {
    CapabilityResource::all()
        .iter()
        .map(|&resource| {
            let valid = Capability::all()
                .iter()
                .copied()
                .filter(|capability| capability.valid_on(resource))
                .collect();
            (resource, valid)
        })
        .collect()
}
