//! Remote server management.
//!
//! Maps to: `dokploy/packages/server/src/services/server-setup.ts`

pub mod activator;
pub mod agent;
pub mod agent_transport;
pub mod ca;
pub mod cloudflared;
pub mod containers;
pub mod context;
pub mod federation;
pub mod host;
pub mod log_drain;
pub mod mesh;
pub mod netpol;
pub mod patching;
pub mod pg_cluster;
pub mod placement;
pub mod provision;
pub mod security;
pub mod sysbox;
pub mod telemetry;
pub mod transfer;
pub mod volume_copy;

pub use activator::ActivatorRegistry;
pub use agent::{AgentConfig, AgentContainer, Installed, Removed};
pub use agent_transport::{AgentExecutor, AgentFileApi, AgentHub, AgentSide, DockerEvent};
pub use cloudflared::{
    CONTAINER_NAME as CLOUDFLARED_CONTAINER_NAME, Started, Stopped, TunnelState,
    image as cloudflared_image, start, status, stop, stored_token,
};
pub use containers::{AllContainersAction, AllContainersReport, ContainerOutcome, ContainersError};
pub use context::{
    DockerAuthSession, FileApi, LocalFileApi, RemoteFileApi, ServerContext, ServerExecutor,
    ServerFiles, build_and_target_servers_differ, is_local_server_id,
    resolve_server_runtime_target,
};
pub use federation::{FederationError, PeerClient, sync_peer as federation_sync_peer};
pub use host::{HostError, LOG_UNITS, LogUnit, log_unit};
pub use log_drain::{
    DrainContainer, Kind as LogDrainKind, LogDrain, RESOURCE_LABEL, Started as DrainStarted,
    Stopped as DrainStopped,
};
pub use mesh::{
    apply_service_dns, disable as mesh_disable, facts as mesh_facts, is_up as mesh_is_up,
    preflight as mesh_preflight,
};
pub use sysbox::{
    SYSBOX_RUNTIME, SYSBOX_VERSION, SysboxInstallResult, SysboxStatus, check_sysbox_installed,
    install_sysbox,
};
pub use telemetry::{
    CollectorContainer, KINDS as TELEMETRY_KINDS, Kind as TelemetryKind, Needed,
    SIGNALS as TELEMETRY_SIGNALS, Settings as TelemetrySettings, Signal, Target,
};
pub use volume_copy::{
    CopySource, CopyTarget, DEFAULT_VOLUME_HELPER_IMAGE, VolumeCopyOptions, VolumeCopyReport,
    compute_tree_checksum, copy_volume_or_path,
};
