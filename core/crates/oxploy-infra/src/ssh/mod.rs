//! SSH module.

pub mod client;
pub mod pool;

pub use client::{
    CommandOutput, PtyEvent, PtySession, SshChunk, SshClient, SshConfig, SshStreamExec,
};
pub use pool::{
    DEFAULT_IDLE_TIMEOUT, MAX_JUMP_HOPS, SshHopSpec, SshPool, SshPoolStats, SshRoute,
    resolve_hop_chain,
};
