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
//!    `allow`/`expect` lint-suppression attributes under `core/crates`, the
//!    inner ones since P00.S15, is pinned here, so a bump may not buy silence
//!    by adding attributes.
//! 5. The plan row stays honest about going stale: a feature row under
//!    `docs/plans/` whose own evidence discloses a stable release newer than
//!    the pin may not claim ✅ (the 2026-11-19 final audit found REP-008
//!    green while its honesty re-audit recorded stable 1.100.0 against the
//!    1.99.1 pin — a claim carried by the next quarterly bump is 🟡 with a
//!    step, P00.S13, not ✅).
//! 6. The plan states that baseline as it is: every value `docs/plans/`
//!    gives the allowance baseline is the one pinned here. Audit 1 found
//!    the pin at 242 and REP-008, JOB-016 and REP-026 still saying 241,
//!    because the commit that moved the constant corrected one row (TST-013)
//!    and no other.
//!
//! Written without a single `unwrap`/`expect` on purpose: the file that
//! guards the "no new allows" rule would be the wrong place for one.
//!
//! Next bump (quarterly, see docs/README.md): update `EXPECTED_TOOLCHAIN`
//! together with the three files it is checked against.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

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
///
/// 242 -> 454 (P00.S15, REP-026): the scan counts the inner openings beside
/// the outer ones, and the inner allowances that were dead went first. At
/// `430430c` the tree held 251 lines opening an inner allowance and 4 more
/// written as a `cfg_attr`. 39 of those attributes were dead whole and 161
/// more carried dead lints: 296 of their 620 lint allowances silenced
/// nothing and went. What is left is 213 lines the scan counts: 56 dead lint
/// allowances stay inside the 24 migrations the sha256 ledger freezes, where
/// rule 10 forbids the edit (REP-032), and the rest are live. The outer count
/// fell by one in the same step, an `expect` rustc reported unfulfilled
/// (`setup_traefik_sync`, REP-029): 241 + 213. Three inner allowances written
/// as a `cfg_attr` are not counted yet (REP-030).
///
/// `docs/plans/` states this value in rows of its own, and
/// `the_plan_states_the_allowance_baseline_the_guard_holds` holds the two
/// together: a commit that moves this constant updates the plan's statements
/// of it in the same commit, or fails that test.
const ALLOW_ATTRIBUTE_BASELINE: usize = 454;

/// The attribute openings the scan counts: an outer `#[allow(` or
/// `#[expect(` and the inner `#![allow(` or `#![expect(` beside it (P00.S15:
/// an inner allowance counts like an outer one). Assembled with `concat!` so
/// this guard file does not count its own scanning code.
const ALLOWANCE_OPENINGS: [&str; 4] = [
    concat!("#[allo", "w("),
    concat!("#[expec", "t("),
    concat!("#![allo", "w("),
    concat!("#![expec", "t("),
];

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
        count += allowance_lines(&text);
    }
    assert_eq!(
        count, ALLOW_ATTRIBUTE_BASELINE,
        "core/crates now carries {count} `allow`/`expect` suppression attributes \
         (baseline {ALLOW_ATTRIBUTE_BASELINE}, outer and inner). Fix the finding, remove \
         an old allowance, or change this baseline in the same commit with a written \
         reason"
    );
}

/// The openings as the tests below write them, each assembled the way the
/// scan's own needles are: this file is among the sources the scan reads, so
/// a test fixture spelled out in one piece would count itself.
const OUTER_ALLOW_ATTRIBUTE: &str = concat!("#[all", "ow(clippy::unwrap_used)]");
const OUTER_EXPECT_ATTRIBUTE: &str = concat!("#[exp", "ect(clippy::unwrap_used)]");
const INNER_ALLOW_ATTRIBUTE: &str = concat!("#![all", "ow(clippy::unwrap_used)]");
const INNER_EXPECT_ATTRIBUTE: &str = concat!("#![exp", "ect(clippy::unwrap_used)]");

/// An attribute written where the code under `core/crates` writes its inner
/// allowances: at the top of a file, indented inside a test module, and with
/// its lint list on the lines below the opening. Each comes as `(where, the
/// text with it, the same text without it)`.
fn placements(attribute: &str) -> Vec<(&'static str, String, String)> {
    vec![
        (
            "at the top of a file",
            format!("{attribute}\nfn main() {{}}\n"),
            "fn main() {}\n".to_string(),
        ),
        (
            "indented inside a test module",
            format!("mod tests {{\n    {attribute}\n    use super::*;\n}}\n"),
            "mod tests {\n    use super::*;\n}\n".to_string(),
        ),
        (
            "with its lint list on the lines below",
            format!(
                "{}\nfn main() {{}}\n",
                attribute.replace("clippy::unwrap_used)]", "\n    clippy::unwrap_used,\n)]")
            ),
            "fn main() {}\n".to_string(),
        ),
    ]
}

/// P00.S15 (REP-026). An inner allowance is an allowance. The Acceptance of
/// that step, in both of its halves, for each inner opening and for each place
/// the code writes one.
#[test]
fn an_inner_allowance_counts_like_an_outer_one() {
    let pairs = [
        (INNER_ALLOW_ATTRIBUTE, OUTER_ALLOW_ATTRIBUTE),
        (INNER_EXPECT_ATTRIBUTE, OUTER_EXPECT_ATTRIBUTE),
    ];
    for (inner, outer) in pairs {
        let outer_placements = placements(outer);
        for (place, (where_, with, without)) in placements(inner).into_iter().enumerate() {
            assert_eq!(
                allowance_lines(&with),
                allowance_lines(&without) + 1,
                "adding an inner attribute {inner} {where_} must raise the count the guard sees"
            );
            assert_eq!(
                allowance_lines(&without),
                allowance_lines(&with) - 1,
                "deleting an inner attribute {inner} {where_} must lower the count the guard sees"
            );
            assert_eq!(
                allowance_lines(&with),
                allowance_lines(&outer_placements[place].1),
                "an inner attribute {inner} {where_} must count like its outer form {outer}"
            );
        }
    }
}

/// A comment that quotes an opening is not an allowance. The doc comment of
/// `core/crates/oxploy-auth/src/password.rs` describes the file-level
/// allowance it replaced, and names it as it was written.
#[test]
fn a_comment_quoting_an_opening_is_not_an_allowance() {
    let plain = "fn main() {}\n";
    for opening in [
        OUTER_ALLOW_ATTRIBUTE,
        OUTER_EXPECT_ATTRIBUTE,
        INNER_ALLOW_ATTRIBUTE,
        INNER_EXPECT_ATTRIBUTE,
    ] {
        let quoted = format!(
            "//! The former file-level `{opening}` is scoped down to one function.\n{plain}"
        );
        assert_eq!(
            allowance_lines(&quoted),
            allowance_lines(plain),
            "a doc comment quoting {opening} is not an allowance"
        );
    }
}

/// The dead inner allowances that stay (P00.S15, REP-032). Each is inside a
/// migration the ledger `core/crates/oxploy-infra/tests/migrations-append-only.txt`
/// freezes, and a frozen migration is not edited: rule 10 of
/// `docs/engineering.md`. File by file, the lints its inner allowance carries
/// that silence nothing.
const DEAD_INNER_ALLOWANCES_OF_FROZEN_MIGRATIONS: [(&str, &[&str]); 24] = [
    (
        "m20250511_000001_create_enums.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    ("m20250511_000002_create_auth_tables.rs", &["clippy::doc_markdown", "clippy::too_many_lines"]),
    ("m20250511_000003_create_org_tables.rs", &["clippy::doc_markdown", "clippy::too_many_lines"]),
    (
        "m20250511_000004_create_project_tables.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines"],
    ),
    (
        "m20250511_000005_create_service_tables.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    (
        "m20250511_000006_create_database_service_tables.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    (
        "m20250511_000007_create_git_provider_tables.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    (
        "m20250511_000008_create_infra_tables.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    (
        "m20250511_000009_create_networking_tables.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    (
        "m20250511_000010_create_notification_tables.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    (
        "m20250511_000011_create_misc_tables.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    ("m20250514_000001_add_session_fields.rs", &["clippy::doc_markdown"]),
    (
        "m20250514_000002_add_updated_at_columns.rs",
        &["clippy::doc_markdown", "clippy::wildcard_imports"],
    ),
    (
        "m20250907_000001_add_network_tables.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    (
        "m20250907_000002_add_provider_tables.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    (
        "m20250907_000003_add_drift_columns.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    (
        "m20250907_000004_add_cloud_gated_tables.rs",
        &["clippy::doc_markdown", "clippy::too_many_lines", "clippy::wildcard_imports"],
    ),
    (
        "m20250907_000005_create_custom_role.rs",
        &["clippy::doc_markdown", "clippy::wildcard_imports"],
    ),
    (
        "m20250907_000006_add_traefik_dashboard.rs",
        &["clippy::doc_markdown", "clippy::wildcard_imports"],
    ),
    (
        "m20250912_000001_two_factor_unique_user.rs",
        &["clippy::doc_markdown", "clippy::wildcard_imports"],
    ),
    ("m20250912_000002_rollback_version_nullable.rs", &["clippy::doc_markdown"]),
    ("m20261105_000001_normalize_stored_env.rs", &["clippy::doc_markdown"]),
    (
        "m20261107_000001_add_instance_timezone.rs",
        &["clippy::doc_markdown", "clippy::wildcard_imports"],
    ),
    ("m20261107_000002_rename_dokploy_schema_names.rs", &["clippy::doc_markdown"]),
];

/// The migrations the ledger freezes, by file name.
fn frozen_migrations() -> Vec<String> {
    read_repo_file("core/crates/oxploy-infra/tests/migrations-append-only.txt")
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split_once("  ").map(|(_, name)| name.trim().to_string()))
        .collect()
}

/// P00.S15 (REP-032). The exception is the list above and nothing beside it.
/// A migration that comes to hold an inner allowance, a recorded lint that is
/// gone, or a recorded file the ledger does not freeze fails here until the
/// list is changed with it.
#[test]
fn the_dead_inner_allowances_that_stay_are_the_recorded_frozen_migrations() {
    let frozen = frozen_migrations();
    let mut wrong = Vec::new();
    let mut found: BTreeSet<(&str, &str)> = BTreeSet::new();
    let dir = repo_root().join("core/crates/oxploy-infra/src/db/migrations");
    for path in rust_files_in(&dir) {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let name =
            path.file_name().map_or_else(|| "?".to_string(), |n| n.to_string_lossy().to_string());
        let openings: Vec<&str> = text.lines().filter(|line| holds_inner_opening(line)).collect();
        if openings.is_empty() {
            continue;
        }
        let Some((file, dead)) =
            DEAD_INNER_ALLOWANCES_OF_FROZEN_MIGRATIONS.iter().find(|(file, _)| *file == name)
        else {
            wrong.push(format!("{name} holds an inner allowance, and the list does not record it"));
            continue;
        };
        for lint in *dead {
            if openings.iter().any(|line| line.contains(lint)) {
                found.insert((file, lint));
            }
        }
    }
    for (name, dead) in DEAD_INNER_ALLOWANCES_OF_FROZEN_MIGRATIONS {
        if !frozen.iter().any(|frozen| frozen == name) {
            wrong
                .push(format!("{name} is recorded in the list, and the ledger does not freeze it"));
        }
        for lint in dead {
            if !found.contains(&(name, lint)) {
                wrong.push(format!(
                    "{name} is recorded for {lint}, which its inner allowance no longer carries"
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "the inner allowances that may stay dead are the recorded lints of the migrations the ledger \
         freezes, and only those:\n  {}",
        wrong.join("\n  ")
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

/// Audit 1 (2026-11-27). 0110b66 moved `ALLOW_ATTRIBUTE_BASELINE` from 241 to
/// 242 and appended the correction to one row, TST-013. Three other rows kept
/// the old value as if it were the present one: REP-008 said "the `allow`/
/// `expect` baseline is still 241" and "the baseline stayed 241", JOB-016
/// said "with the allowance baseline still 241", and REP-026 said "the
/// baseline of 241" — all in rows a reader takes as a statement of HEAD.
///
/// The constant and the plan are edited by different steps, so the next bump
/// that forgets the plan has to redden a test run and not wait for an audit.
/// A statement of a past value is still free, anywhere but right after the
/// word: "the count was 241 then" is how the plan writes it.
#[test]
fn the_plan_states_the_allowance_baseline_the_guard_holds() {
    let stale: Vec<String> = stated_allowance_baselines()
        .into_iter()
        .filter(|(_, _, value)| *value != ALLOW_ATTRIBUTE_BASELINE)
        .map(|(file, line, value)| format!("docs/plans/{file}:{line}: gives it as {value}"))
        .collect();
    assert!(
        stale.is_empty(),
        "docs/plans gives the lint-allowance baseline a value other than the one this guard holds, \
         {ALLOW_ATTRIBUTE_BASELINE}. Either the constant moved and the plan did not follow, or a \
         past value stands after the word `baseline`, where only the held value may; write a past \
         one after something else, as in \"the count was 241 then\":\n  {}",
        stale.join("\n  ")
    );
}

/// The other test is only meaningful if the scanner finds a statement of the
/// baseline at all: a rewording that orphans its three conditions would make
/// it vacuously green.
#[test]
fn the_plans_do_state_the_allowance_baseline_for_the_scanner_to_check() {
    let stated = stated_allowance_baselines();
    assert!(
        !stated.is_empty(),
        "no line under docs/plans gives the allowance baseline a value any more; if the plans \
         genuinely stopped stating it, delete this guard pair with the last statement — otherwise \
         the scanner lost the wording and the check above went vacuous"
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
    for path in plan_files() {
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

/// The word every statement of the allowance baseline is built around.
const BASELINE_WORD: &str = "baseline";

/// What tells a sentence that speaks of a baseline which one it means: the
/// allowances by name (`allow`, `expect`: so `allowance` and the constant's
/// name count) or this file, which holds exactly one baseline. A sentence
/// that names neither speaks of another baseline and is not read.
const ALLOWANCE_MARKERS: [&str; 3] = ["allow", "expect", "toolchain_tests"];

/// Every `(file, line, value)` where `docs/plans/*.md` gives the
/// lint-allowance baseline a value.
/// Around each whole-word `baseline`, three conditions make a statement:
///
/// 1. Its sentence, from where it begins to where it ends, carries a marker
///    of `ALLOWANCE_MARKERS`, before the word or after it. A semicolon ends
///    no sentence, because "…; the baseline stayed 241" is one; the end of a
///    sentence is a `.` that a space or the line's end follows, so the dots
///    of `1.100.0`, `P01.S02` and `toolchain_tests.rs` end nothing.
/// 2. An integer comes before the clause ends, at a `;`, at the end of the
///    table cell (`|`) or at the end of the sentence.
/// 3. That integer is a number on its own and not part of an id, a version
///    or a date: `TST-013`, `P01.S02`, `76bdf88` and `2026-11-23` hold none,
///    where `241.`, `242,` and `242)` are numbers.
///
/// The first such integer is the value, so a clause may put no other number
/// after the word.
fn stated_allowance_baselines() -> Vec<(String, usize, usize)> {
    let mut out = Vec::new();
    for path in plan_files() {
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let file =
            path.file_name().map_or_else(|| "?".to_string(), |n| n.to_string_lossy().to_string());
        for (index, line) in text.lines().enumerate() {
            let lower = line.to_lowercase();
            for at in word_offsets(&lower, BASELINE_WORD) {
                let sentence = &lower[sentence_start(&lower, at)..sentence_end(&lower, at)];
                if !ALLOWANCE_MARKERS.iter().any(|marker| sentence.contains(marker)) {
                    continue;
                }
                let clause = &lower[at..clause_end(&lower, at)];
                if let Some(value) = first_integer(clause) {
                    out.push((file.clone(), index + 1, value));
                }
            }
        }
    }
    out
}

/// Byte offsets of the whole-word occurrences of the ASCII `word` in `line`,
/// compared without regard to ASCII case. A letter, a digit or an `_` on
/// either side makes the hit another word, so `ALLOW_ATTRIBUTE_BASELINE` is
/// not `baseline`.
fn word_offsets(line: &str, word: &str) -> Vec<usize> {
    let bytes = line.as_bytes();
    let needle = word.as_bytes();
    let mut out = Vec::new();
    let Some(last) = bytes.len().checked_sub(needle.len()) else {
        return out;
    };
    for at in 0..=last {
        let end = at + needle.len();
        let joined = (at > 0 && is_word_byte(bytes[at - 1]))
            || (end < bytes.len() && is_word_byte(bytes[end]));
        if !joined && bytes[at..end].eq_ignore_ascii_case(needle) {
            out.push(at);
        }
    }
    out
}

/// A byte that continues a word: a letter, a digit or `_`.
fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Where the sentence holding the word at byte `at` begins: the start of the
/// line, the start of its table cell, or just after the last end of a
/// sentence before `at`.
fn sentence_start(line: &str, at: usize) -> usize {
    let bytes = line.as_bytes();
    let mut start = 0;
    for before in 0..at {
        match bytes[before] {
            b'|' => start = before + 1,
            b'.' if ends_sentence(bytes, before) => start = before + 1,
            _ => {}
        }
    }
    start
}

/// Where the sentence holding the word at byte `at` ends, as an offset the
/// caller can slice to: at the end of the table cell, at the end of the
/// sentence, or at the line's end.
fn sentence_end(line: &str, at: usize) -> usize {
    let bytes = line.as_bytes();
    for after in at..bytes.len() {
        match bytes[after] {
            b'|' => return after,
            b'.' if ends_sentence(bytes, after) => return after,
            _ => {}
        }
    }
    bytes.len()
}

/// Where the clause holding the word at byte `at` ends, as an offset the
/// caller can slice to: where its sentence ends, or at the first `;` before
/// that.
fn clause_end(line: &str, at: usize) -> usize {
    let end = sentence_end(line, at);
    let semicolon = line.as_bytes()[at..end].iter().position(|&byte| byte == b';');
    semicolon.map_or(end, |offset| at + offset)
}

/// Whether the `.` at `at` ends a sentence: a space or the line's end
/// follows it.
fn ends_sentence(bytes: &[u8], at: usize) -> bool {
    at + 1 == bytes.len() || bytes[at + 1] == b' '
}

/// The first number in `text`: a run of digits with no letter, digit, `_`,
/// `.` or `-` right before it and no letter, digit or `_` right after, and not
/// running on through a `.` or a `-` into more digits, as a version and a
/// date do.
fn first_integer(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if !bytes[at].is_ascii_digit() {
            at += 1;
            continue;
        }
        let start = at;
        while at < bytes.len() && bytes[at].is_ascii_digit() {
            at += 1;
        }
        let glued_before = start > 0 && is_id_byte(bytes[start - 1]);
        let glued_after = at < bytes.len() && is_word_byte(bytes[at]);
        let runs_on = at + 1 < bytes.len()
            && matches!(bytes[at], b'.' | b'-')
            && bytes[at + 1].is_ascii_digit();
        if glued_before || glued_after || runs_on {
            continue;
        }
        if let Ok(value) = text[start..at].parse() {
            return Some(value);
        }
    }
    None
}

/// A byte that glues digits into an id, a version or a date.
fn is_id_byte(byte: u8) -> bool {
    is_word_byte(byte) || matches!(byte, b'.' | b'-')
}

/// Every `.md` file under `docs/plans`, sorted by name: the feature tables
/// and the steps. None if the directory cannot be read, which the vacuity
/// guards of the scanners over it report.
fn plan_files() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(repo_root().join("docs/plans")) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// How many lines of `text` hold an `allow`/`expect` suppression attribute,
/// outer or inner.
///
/// A line counts when its code holds an opening: the part before any `//`
/// comment. An attribute always opens before any comment of its line, and a
/// comment that quotes an opening describes an allowance and is none.
fn allowance_lines(text: &str) -> usize {
    text.lines()
        .filter(|line| ALLOWANCE_OPENINGS.iter().any(|opening| code_of(line).contains(opening)))
        .count()
}

/// The part of `line` that is code: what stands before any `//` comment.
fn code_of(line: &str) -> &str {
    line.split_once("//").map_or(line, |(code, _)| code)
}

/// Whether `line` opens an inner allowance, of the form that starts `#![`.
fn holds_inner_opening(line: &str) -> bool {
    ALLOWANCE_OPENINGS
        .iter()
        .filter(|opening| opening.starts_with("#!["))
        .any(|opening| code_of(line).contains(opening))
}

/// Every `.rs` file under `dir`, at any depth.
fn rust_files_in(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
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

/// Every `.rs` file under `core/crates`, sources and tests alike.
fn rust_sources() -> Vec<PathBuf> {
    rust_files_in(&repo_root().join("core/crates"))
}
