//! Remote server management.
//!
//! Maps to: `dokploy/packages/server/src/services/server-setup.ts`

pub mod context;
pub mod provision;
pub mod volume_copy;

pub use context::{
    DockerAuthSession, FileApi, LocalFileApi, RemoteFileApi, ServerContext, ServerExecutor,
    ServerFiles, build_and_target_servers_differ, is_local_server_id,
};
pub use volume_copy::{
    CopySource, CopyTarget, DEFAULT_VOLUME_HELPER_IMAGE, VolumeCopyOptions, VolumeCopyReport,
    compute_tree_checksum, copy_volume_or_path,
};
