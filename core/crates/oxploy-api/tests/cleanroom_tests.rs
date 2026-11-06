#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Clean-room review guardrails (P00.S05).
//!
//! Guardrails for decision D-12.
//!
//! Dokploy keeps some features in source-available directories that are
//! not open source: features they cover (SSO, SCIM, custom roles, audit
//! logs, whitelabel, license keys, forward auth) may be built, but only
//! from public behaviour — RFCs and our own design — never by translating
//! that source. These tests keep the two halves of that step honest:
//!
//! 1. No Rust source under `core/crates` cites a path into those
//!    directories, in a `Maps to:` header or anywhere else.
//! 2. The per-file clean-room review verdicts exist in
//!    `docs/status/evidence.md` for every file that implements one of
//!    those features.
//!
//! The forbidden directory name below is spelled via `concat!` so that
//! this guard file itself passes the P00.S05 verify grep, which scans
//! every `.rs` file under `core/crates` for that word.

use std::fs;
use std::path::PathBuf;

/// The upstream directory name no Rust source may cite (see the module
/// docs for why it is assembled, not spelled out).
const FORBIDDEN_DIR_NAME: &str = concat!("propr", "ietary");

/// Repo root (`core/crates/oxploy-api` -> 3 levels up).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../")
}

/// Every `.rs` file under `core/crates`, sources and tests alike.
fn rust_sources() -> Vec<PathBuf> {
    let crates_dir = repo_root().join("core/crates");
    let mut out = Vec::new();
    let mut stack = vec![crates_dir];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn no_rust_source_cites_a_forbidden_upstream_path() {
    let root = repo_root();
    let offenders: Vec<String> = rust_sources()
        .into_iter()
        .filter_map(|path| {
            let Ok(source) = fs::read_to_string(&path) else {
                return Some(format!("{} (unreadable)", path.display()));
            };
            // Any citation of a forbidden upstream path contains its
            // directory name; match case-insensitively so a `Maps to:`
            // header cannot sneak one back in under different casing.
            if source.to_ascii_lowercase().contains(FORBIDDEN_DIR_NAME) {
                Some(
                    path.strip_prefix(&root)
                        .map_or_else(|_| path.display().to_string(), |p| p.display().to_string()),
                )
            } else {
                None
            }
        })
        .collect();

    assert!(
        offenders.is_empty(),
        "files citing a forbidden Dokploy upstream path (see D-12 and P00.S05):\n{}",
        offenders.join("\n")
    );
}

/// Files that implement a feature Dokploy keeps in its source-available
/// (non-open-source) directories. Every one needs a written verdict in the
/// evidence file.
const REVIEWED_FILES: &[&str] = &[
    "core/crates/oxploy-api/src/routers/sso.rs",
    "core/crates/oxploy-api/src/routers/scim.rs",
    "core/crates/oxploy-api/src/routers/custom_role.rs",
    "core/crates/oxploy-api/src/routers/audit_log.rs",
    "core/crates/oxploy-api/src/routers/whitelabel.rs",
    "core/crates/oxploy-api/src/routers/license.rs",
    "core/crates/oxploy-api/src/middleware/audit.rs",
    "core/crates/oxploy-auth/src/sso_state.rs",
    "core/crates/oxploy-domain/src/sso.rs",
    "core/crates/oxploy-domain/src/scim.rs",
    "core/crates/oxploy-infra/src/db/entities/sso_provider.rs",
    "core/crates/oxploy-infra/src/db/entities/scim_provider.rs",
    "core/crates/oxploy-infra/src/db/entities/custom_role.rs",
    "core/crates/oxploy-infra/src/db/entities/audit_log.rs",
    "core/crates/oxploy-infra/src/db/entities/forward_auth_settings.rs",
];

#[test]
fn cleanroom_review_verdicts_exist_for_every_derived_file() {
    let evidence = fs::read_to_string(repo_root().join("docs/status/evidence.md"))
        .expect("evidence.md readable");

    assert!(
        evidence.contains("Clean-room review"),
        "docs/status/evidence.md has no clean-room review section"
    );

    let missing: Vec<&str> = REVIEWED_FILES
        .iter()
        .filter(|f| {
            let rel = f.trim_start_matches("core/crates/");
            // Either the full path or the crate-relative tail must appear
            // in the verdict table.
            !evidence.contains(rel) && !evidence.contains(*f)
        })
        .copied()
        .collect();

    assert!(missing.is_empty(), "no clean-room verdict recorded for:\n{}", missing.join("\n"));
}
