//! CRUD service layer for database entities.
//!
//! Each module provides create/read/update/delete operations for a group
//! of related entities, using SeaORM's active model patterns.

#![allow(clippy::doc_markdown)]

pub mod auth;
pub mod core;
#[cfg(feature = "email-verification")]
pub mod email_verification;
pub mod infra;
pub mod license;
pub mod whitelabel;
