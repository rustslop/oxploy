//! Cluster upload path validation.
//!
//! Maps to: dokploy/apps/dokploy/__test__/cluster/upload.test.ts
//!
//! Provides safe-upload helpers that reject path traversal, null bytes,
//! and other dangerous patterns when handling user-uploaded files on a
//! cluster server.

pub mod upload;

pub use upload::{is_safe_upload_path, sanitize_upload_filename};
