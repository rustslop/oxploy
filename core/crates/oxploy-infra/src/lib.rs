//! OXploy Infrastructure Layer
//!
//! Provides Docker, SSH, Git, and S3 client implementations backed by
//! bollard, russh/russh-sftp, git2, and reqwest respectively, and the cloud
//! providers that start instances for builds.

#![deny(unsafe_code)]
#![allow(clippy::items_after_statements)]
#![cfg_attr(test, allow(clippy::expect_used, clippy::unwrap_used))]
#![warn(missing_docs)]

pub mod cloud;
pub mod databases;
pub mod db;
pub mod docker;
pub mod error;
pub mod export;
pub mod git;
pub mod gpu;
/// Backup and restore of the panel itself.
pub mod instance_backup;
pub mod outbound;
/// Files and directories only their owner reads.
pub mod private_fs;
pub mod process;
pub mod s3;
pub mod server;
pub mod setup;
pub mod ssh;
pub mod update;
pub mod upload;
