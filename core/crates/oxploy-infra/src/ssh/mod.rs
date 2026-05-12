//! SSH module.

pub mod client;

pub use client::{PtyEvent, PtySession, SshClient, SshConfig};
