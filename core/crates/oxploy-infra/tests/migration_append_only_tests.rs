//! The migration freeze ledger test: dated migrations are append-only.
//!
//! sea-orm records applied migrations by *name* only — `seaql_migrations`
//! stores `version` + `applied_at` and no checksum — so a database that
//! already ran a migration keeps exactly the schema that migration produced
//! on the day it ran. Rewriting a dated migration in place splits the world
//! in two: fresh databases get the new schema, every database created before
//! the rewrite keeps the old one, and the entities can only match one of
//! them. That is rule 10 in `docs/engineering.md` ("Migrations are
//! append-only") and the reason the `m20261107_000002` rename of the
//! dokploy-era identifiers shipped as a forward migration.
//!
//! `migrations-append-only.txt` pins the sha256 of every migration file at
//! the moment it was frozen. The three tests below fail on the two ways the
//! ledger can be violated: a frozen file edited in place, and a file in the
//! tree the ledger does not know about (new migrations must be appended to
//! the ledger) or no longer on disk.

#![allow(clippy::expect_used)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use sha2::{Digest, Sha256};

/// filename -> sha256 hex, from the committed ledger.
fn ledger() -> BTreeMap<String, String> {
    include_str!("migrations-append-only.txt")
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .map(|line| {
            let (hash, name) = line.split_once("  ").expect("ledger lines are '<sha256>  <file>'");
            (name.trim().to_owned(), hash.trim().to_owned())
        })
        .collect()
}

/// filename -> sha256 hex, from the files on disk right now.
fn tree() -> BTreeMap<String, String> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/db/migrations");
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(&dir).expect("migration directory must be readable") {
        let path = entry.expect("directory entry").path();
        if path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let name = path.file_name().expect("checked .rs suffix").to_string_lossy().to_string();
        let bytes = std::fs::read(&path).expect("migration file must be readable");
        files.insert(name, sha256_hex(&bytes));
    }
    files
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[test]
fn no_frozen_migration_was_edited_in_place() {
    let tree = tree();
    for (name, frozen) in ledger() {
        if let Some(current) = tree.get(&name) {
            assert_eq!(
                current, &frozen,
                "{name} was edited after being frozen. Dated migrations are append-only \
                 (docs/engineering.md rule 10): restore {name} and ship the change as a \
                 new forward migration, then freeze that one",
            );
        }
    }
}

#[test]
fn every_migration_file_is_frozen_in_the_ledger() {
    let ledger = ledger();
    for name in tree().keys() {
        assert!(
            ledger.contains_key(name),
            "{name} is not in migrations-append-only.txt. New migrations must be appended \
             there with their sha256 (see the ledger header for the exact command)",
        );
    }
}

#[test]
fn no_frozen_migration_was_deleted() {
    let tree = tree();
    for name in ledger().keys() {
        assert!(
            tree.contains_key(name),
            "{name} is frozen in migrations-append-only.txt but missing from the tree; \
             dated migrations cannot be removed",
        );
    }
}
