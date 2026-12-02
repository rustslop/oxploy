//! Remote server management.
//!
//! Maps to: `dokploy/packages/server/src/services/server-setup.ts`

pub mod context;
pub mod provision;

pub use context::{
    FileApi, LocalFileApi, RemoteFileApi, ServerContext, ServerExecutor, ServerFiles,
    is_local_server_id,
};
