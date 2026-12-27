//! Docker module.

pub mod client;
pub mod recreate;
pub mod registry_auth;
pub mod swarm_resources;
pub mod volume_files;

pub use client::{
    AttachedContainer, AttachedExec, ContainerHardening, ContainerResourceLimits,
    ContainerRunConfig, DockerClient, ExecChunk, ExecOutput, ExecResult, is_conflict,
};
pub use swarm_resources::{
    NodeUpdate, Rotation, STACK_NAMESPACE_LABEL, Stack, StackRemoval, StackSummary,
    SwarmResourceError,
};
pub use volume_files::{VolumeFile, VolumeFileEntry, VolumeFileError, VolumeListing};

/// Single source of truth for the Swarm service name of an application.
///
/// Oxploy deploys applications as Swarm services named `oxploy-{app_name}`
/// (with the app name also attached as a network alias so both forms resolve
/// inside the overlay network). Every place that inspects, scales, restores
/// into, or routes to a deployed application MUST use this helper instead of
/// formatting the name inline — mismatches here silently break
/// stop/start/reload and Traefik routing (docs/plans/wiring-fixes.md task 1).
///
/// Maps to: dokploy's service naming in deployApplication.ts.
#[must_use]
pub fn swarm_service_name(app_name: &str) -> String {
    format!("oxploy-{app_name}")
}

#[cfg(test)]
mod tests {
    use super::swarm_service_name;

    #[test]
    fn prefixes_app_name_with_oxploy() {
        assert_eq!(swarm_service_name("my-app"), "oxploy-my-app");
    }

    #[test]
    fn empty_app_name_is_bare_prefix() {
        assert_eq!(swarm_service_name(""), "oxploy-");
    }
}
