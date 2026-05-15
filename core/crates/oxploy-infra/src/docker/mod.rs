//! Docker module.

pub mod client;
pub mod registry_auth;

pub use client::{DockerClient, ExecResult};
