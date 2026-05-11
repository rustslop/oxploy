#![doc = include_str!("../README.md")]
#![warn(missing_docs)]

//! Infrastructure layer for OXploy.
//!
//! Provides database entities (SeaORM), Docker client (bollard),
//! Git operations (git2), and SSH client (russh).

pub mod db;
pub mod docker;
pub mod error;
pub mod git;
pub mod ssh;

// Re-export core error type
pub use error::InfraError;
