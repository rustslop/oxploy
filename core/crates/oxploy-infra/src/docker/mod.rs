//! Docker module.

pub mod client;
pub mod compose;
pub mod registry_auth;
pub mod swarm_resources;
pub mod swarm_tasks;

pub use client::{DockerClient, ExecResult, JoinCommand};
pub use compose::{
    RandomizedCompose, randomize_deployable_spec, randomize_isolated_compose,
    randomize_spec_with_suffix,
};
