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
//! 5. The plan row stays honest about going stale: a feature row under
//!    `docs/plans/` whose own evidence discloses a stable release newer than
//!    the pin may not claim ✅ (the 2026-11-19 final audit found REP-008
//!    green while its honesty re-audit recorded stable 1.100.0 against the
//!    1.99.1 pin — a claim carried by the next quarterly bump is 🟡 with a
//!    step, P00.S13, not ✅).
//!
//! Written without a single `unwrap`/`expect` on purpose: the file that
//! guards the "no new allows" rule would be the wrong place for one.
//!
//! Next bump (quarterly, see docs/README.md): update `EXPECTED_TOOLCHAIN`
//! together with the three files it is checked against.

use std::fs;
use std::path::PathBuf;

/// The current stable release (2026-11-23; `rustup check` offers nothing
/// newer). Update this constant, `core/rust-toolchain.toml`, `core/Cargo.toml`
/// and the pins in `.github/workflows/ci.yml` together, then `cargo update`.
const EXPECTED_TOOLCHAIN: &str = "1.100.0";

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
///
/// 241 -> 242 (audit 1): +2 for the two test modules that prove a database
/// test goes unrun where there is no database (oxploy-test-support), less the
/// dead file-level `expect_used` allowance of its `db.rs` (the crate root has it).
const ALLOW_ATTRIBUTE_BASELINE: usize = 242;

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

#[test]
fn a_done_feature_row_may_not_disclose_a_stable_newer_than_the_pin() {
    let pin_text = read_repo_file("core/rust-toolchain.toml");
    let channel = quoted_value(&pin_text, "channel");
    // Parsing the channel through the marker keeps one version parser; the
    // first `toolchain_toml_pins_the_expected_stable` test pins the channel
    // shape separately.
    let pin = channel.as_deref().and_then(|c| version_after_marker(&format!("{DRIFT_MARKER}{c}")));
    assert!(pin.is_some(), "core/rust-toolchain.toml channel is not a dotted version: {pin_text}");
    let pin = pin.unwrap_or_default();
    let offenders: Vec<String> = drift_disclosures()
        .into_iter()
        .filter(|(_, _, status, stable)| status == "✅" && *stable > pin)
        .map(|(file, line, _, stable)| {
            format!(
                "docs/plans/{file}:{line}: ✅ while its own disclosure says stable is {} and the pin is {}",
                dotted(&stable),
                dotted(&pin)
            )
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "feature rows claim ✅ while their own honesty re-audit records a stable newer than the \
         pinned toolchain (a claim carried by the next quarterly bump is 🟡 with a step, not ✅ — \
         P00.S13):\n  {}\nEither re-pin the toolchain (P00.S13) or move the row to 🟡",
        offenders.join("\n  ")
    );
}

/// The other test is only meaningful if the scanner finds a drift disclosure
/// at all: a rewording that orphans it would make the guard vacuously green.
#[test]
fn the_plans_do_disclose_toolchain_drift_for_the_scanner_to_check() {
    assert!(
        !drift_disclosures().is_empty(),
        "no feature row under docs/plans carries a drift disclosure any more; if the pin caught up \
         and the disclosure was honestly retired with the row's rewrite, delete this guard pair \
         with the last disclosure — otherwise the scanner lost the marker wording and the check \
         above went vacuous"
    );
}

/// The wording a feature row's honesty re-audit uses to disclose that stable
/// moved past the pin after the pin was set. The phrase is part of the
/// contract this guard pins; the vacuity test above fails if a reword
/// orphans it.
const DRIFT_MARKER: &str = "stable has since moved to ";

/// Every `(file, line, status, disclosed stable)` for feature rows under
/// `docs/plans` whose evidence cell carries a version-bearing drift
/// disclosure.
fn drift_disclosures() -> Vec<(String, usize, String, Vec<u32>)> {
    let mut out = Vec::new();
    let plans = repo_root().join("docs/plans");
    let Ok(entries) = fs::read_dir(plans) else { return out };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    files.sort();
    for path in files {
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let file =
            path.file_name().map_or_else(|| "?".to_string(), |n| n.to_string_lossy().to_string());
        for (index, line) in text.lines().enumerate() {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            if cells.len() < 6 || !is_feature_id(cells[1]) {
                continue;
            }
            if let Some(stable) = version_after_marker(cells[5]) {
                out.push((file.clone(), index + 1, cells[4].to_string(), stable));
            }
        }
    }
    out
}

/// `REP-008`-shaped feature ids: two to four uppercase letters, a dash,
/// three digits.
fn is_feature_id(cell: &str) -> bool {
    let Some((prefix, suffix)) = cell.split_once('-') else {
        return false;
    };
    (2..=4).contains(&prefix.len())
        && prefix.bytes().all(|b| b.is_ascii_uppercase())
        && suffix.len() == 3
        && suffix.bytes().all(|b| b.is_ascii_digit())
}

/// The dotted version after the first version-bearing drift marker in
/// `text`, as numeric components (`1.100.0` -> `[1, 100, 0]`). Occurrences
/// that quote the marker in prose, without a numeric version behind them,
/// disclose nothing and are skipped.
fn version_after_marker(text: &str) -> Option<Vec<u32>> {
    let mut rest = text;
    while let Some(start) = rest.find(DRIFT_MARKER) {
        let tail = &rest[start + DRIFT_MARKER.len()..];
        let run: String = tail.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        let run = run.trim_end_matches('.');
        let mut parts: Vec<u32> = Vec::new();
        let mut parsed = true;
        for part in run.split('.') {
            match part.parse::<u32>() {
                Ok(number) => parts.push(number),
                Err(_) => parsed = false,
            }
        }
        if parsed && !parts.is_empty() {
            return Some(parts);
        }
        rest = tail;
    }
    None
}

/// `[1, 100, 0]` -> `1.100.0`, for failure messages people can read.
fn dotted(version: &[u32]) -> String {
    version.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(".")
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
