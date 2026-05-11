//! Database migration stubs.
//!
//! Full migration SQL will be generated from the Dokploy schema reference.
//! Each table gets its own migration file in the `migrations/` directory.

/// Placeholder — returns the init SQL for creating the core tables.
pub fn init_sql() -> &'static str {
    "SELECT 1"
}
