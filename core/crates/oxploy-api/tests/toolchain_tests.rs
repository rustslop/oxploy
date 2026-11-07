//! Toolchain guardrails (P00.S08, REP-008).
//!
//! Decision D-18 says the Rust toolchain is updated every quarter. These
//! tests keep that bump honest and in one place:
//!
//! 1. `core/rust-toolchain.toml` pins the expected stable release.
//! 2. The workspace `rust-version` agrees with that pin.
//! 3. Every toolchain pin in `.github/workflows/ci.yml` agrees with it, so
//!    CI can never quietly test a different compiler than the repo pins.
//! 4. New clippy findings from a bump are fixed, not silenced: the count of
//!    `allow`/`expect` lint-suppression attributes under `core/crates` is
//!    pinned here, so a bump may not buy silence by adding attributes.
//!
//! Written without a single `unwrap`/`expect` on purpose: the file that
//! guards the "no new allows" rule would be the wrong place for one.
//!
//! Next bump (quarterly, see docs/README.md): update `EXPECTED_TOOLCHAIN`
//! together with the three files it is checked against.

use std::fs;
use std::path::PathBuf;

/// The stable release P00.S08 pinned (2026-11-06). Update this constant,
/// `core/rust-toolchain.toml`, `core/Cargo.toml` and the pins in
/// `.github/workflows/ci.yml` together, then `cargo update`.
const EXPECTED_TOOLCHAIN: &str = "1.99.1";

/// How many `allow`/`expect` suppression attributes `core/crates` carried
/// when P00.S08 bumped to 1.99.1. Every new attribute must displace an old
/// one or change this baseline in the same commit, with a reason.
///
/// 237 -> 236 (P01.S01): the SQLite test-support rewrite dropped one of the
/// two dead_code allowances the old `PostgresContainer` carried (the
/// struct-level one; the field that keeps the shared container alive still
/// has its own, now with a justification comment).
///
/// 236 -> 240 (P16.S03): +2 for the new test modules (oxploy-jobs
/// `timezone`, oxploy-cli `config_reference`) carrying the repo-standard
/// unwrap/expect test allowance — both test real behaviour, no production
/// lint is silenced. The other +2 landed after P01.S01 without a baseline
/// bump (the `per_second + burst_size` expect_used allowance in the rate
/// limiter and one test-module allowance from audit 1) and are folded in
/// here so the guard counts reality again.
///
/// 240 -> 241 (final audit): +1 for the oxploy-jobs `tz_refresh_tests`
/// module (DST re-registration sweep, real Postgres) — same repo-standard
/// unwrap/expect test allowance, testing real behaviour only.
const ALLOW_ATTRIBUTE_BASELINE: usize = 241;

/// The two attribute openings the scan counts. Assembled with `concat!` so
/// this guard file does not count its own scanning code.
const ALLOW_NEEDLE: &str = concat!("#[allo", "w(");
const EXPECT_NEEDLE: &str = concat!("#[expec", "t(");

/// Repo root (`core/crates/oxploy-api` -> 3 levels up).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../")
}

/// File contents, or a marker line that makes the assertions below fail
/// loudly when a required repo file has moved or vanished.
fn read_repo_file(relative: &str) -> String {
    fs::read_to_string(repo_root().join(relative))
        .unwrap_or_else(|_| format!("# missing file: {relative}"))
}

/// The value of `key = "value"` for the first line starting with `key`.
fn quoted_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let rest = line.trim().strip_prefix(key)?.strip_prefix(" = ")?;
        let value = rest.strip_prefix('"')?.split('"').next()?;
        Some(value.to_string())
    })
}

#[test]
fn toolchain_toml_pins_the_expected_stable() {
    let text = read_repo_file("core/rust-toolchain.toml");
    let channel = quoted_value(&text, "channel");
    assert!(
        channel.as_deref().is_some_and(|c| !c.is_empty()),
        "core/rust-toolchain.toml has no `channel = \"...\"` entry: {text}"
    );
    assert_eq!(
        channel.as_deref(),
        Some(EXPECTED_TOOLCHAIN),
        "core/rust-toolchain.toml pins {channel:?}; this quarter's stable is {EXPECTED_TOOLCHAIN}"
    );
}

#[test]
fn workspace_rust_version_matches_the_toolchain_pin() {
    let text = read_repo_file("core/Cargo.toml");
    // `rust-version` keeps major.minor; the pin may carry a patch release.
    let expected: String = EXPECTED_TOOLCHAIN.split('.').take(2).collect::<Vec<_>>().join(".");
    let rust_version = quoted_value(&text, "rust-version");
    assert_eq!(
        rust_version.as_deref(),
        Some(expected.as_str()),
        "workspace rust-version is {rust_version:?}; it must agree with core/rust-toolchain.toml ({EXPECTED_TOOLCHAIN})"
    );
}

#[test]
fn ci_pins_the_same_toolchain_as_the_repo() {
    let text = read_repo_file(".github/workflows/ci.yml");
    let pins: Vec<String> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("toolchain: "))
        .map(|value| value.trim().trim_matches('"').to_string())
        .collect();
    assert!(
        !pins.is_empty(),
        ".github/workflows/ci.yml no longer pins a toolchain; update this guard for how CI installs Rust now"
    );
    let strays: Vec<String> =
        pins.iter().filter(|pin| pin.as_str() != EXPECTED_TOOLCHAIN).cloned().collect();
    assert!(
        strays.is_empty(),
        ".github/workflows/ci.yml pins {strays:?}; every job must install {EXPECTED_TOOLCHAIN}, matching core/rust-toolchain.toml"
    );
}

#[test]
fn no_allow_attributes_were_added_by_the_toolchain_bump() {
    let mut count = 0usize;
    for path in rust_sources() {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines() {
            if line.contains(ALLOW_NEEDLE) || line.contains(EXPECT_NEEDLE) {
                count += 1;
            }
        }
    }
    assert_eq!(
        count, ALLOW_ATTRIBUTE_BASELINE,
        "core/crates now carries {count} `allow`/`expect` suppression attributes \
         (baseline {ALLOW_ATTRIBUTE_BASELINE} from P00.S08). Fix the finding, remove \
         an old allowance, or change this baseline in the same commit with a written \
         reason"
    );
}

/// Every `.rs` file under `core/crates`, sources and tests alike.
fn rust_sources() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![repo_root().join("core/crates")];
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
    out
}
