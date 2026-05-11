//! OXploy Infrastructure Layer
//!
//! Provides Docker, SSH, Git, and S3 client implementations backed by
//! bollard, russh/russh-sftp, git2, and reqwest respectively.

#![warn(missing_docs)]

pub mod db;
pub mod docker;
pub mod error;
pub mod git;
pub mod s3;
pub mod ssh;
