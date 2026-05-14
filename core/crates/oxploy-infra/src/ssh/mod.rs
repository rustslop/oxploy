//! SSH module.

pub mod client;

pub use client::{CommandOutput, PtyEvent, PtySession, SshClient, SshConfig};
