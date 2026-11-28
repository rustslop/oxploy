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
//!    inner ones since P00.S15 and those written as a `cfg_attr` since
//!    P00.S17, is pinned here, so a bump may not buy silence by adding
//!    attributes.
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
//! 7. No file-level allowance silences a lint that reports code nothing
//!    uses, an unused import, an unread binding or a redundant clone
//!    (P00.S18): such an allowance covers every item of its file, the code
//!    outside any test module included.
//!
//! Written without a single `unwrap`/`expect` on purpose: the file that
//! guards the "no new allows" rule would be the wrong place for one.
//!
//! Next bump (quarterly, see docs/README.md): update `EXPECTED_TOOLCHAIN`
//! together with the three files it is checked against.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::fs;
use std::iter::Peekable;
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
/// as a `cfg_attr` were not counted yet (REP-030).
///
/// 454 -> 458 (P00.S17, REP-030): the scan counts an allowance written as a
/// `cfg_attr` as well, inner or outer, for what the attribute carries.
/// `cfg_attr(test, ` stood between `#![` and `allow(`, and the scan passed
/// the attribute by. Three are inner, the crate roots of `oxploy-api`,
/// `oxploy-infra` and `oxploy-e2e`, live when P00.S15 removed every inner
/// allowance. One is outer, on the module of `oxploy-api`'s routers that
/// nothing outside the `billing` feature uses, and the Do of that step had
/// not seen it: live, since without it `cargo clippy -p oxploy-api --lib`
/// reports four items of the module as never used. None was added or
/// removed: 241 + 213 + 4.
///
/// 458 -> 455 (P00.S18, REP-031): no file-level allowance silences a lint
/// that reports code nothing uses, an unused import, a binding nothing
/// reads or a redundant clone. `no_file_level_allowance_silences_a_lint_that_reports_unused_code`
/// reads the root of every file for one. Six carried one, and each is gone
/// with the code that needed it. Four are the files that step names: the
/// unused `sea_orm::QueryResult` of `oxploy-infra`'s `services/infra.rs`,
/// the four bindings the `infra_auth_tests` of `oxploy-test-support` never
/// read, and the three clones in the unit tests of `oxploy-auth`'s `rbac.rs`
/// and `session.rs`. Two the Do of that step had not seen, and the
/// Acceptance's "no file-level allowance of `core/crates`" covers them too:
/// a clone outside any test module in `oxploy-providers`'s `github.rs` and
/// in `oxploy-traefik`'s `labels.rs`. Three attributes went whole, the
/// single-lint ones of `rbac.rs`, `session.rs` and `labels.rs`; the other
/// three lost one lint of a list and stand: 241 + 213 + 4 - 3.
///
/// `docs/plans/` states this value in rows of its own, and
/// `the_plan_states_the_allowance_baseline_the_guard_holds` holds the two
/// together: a commit that moves this constant updates the plan's statements
/// of it in the same commit, or fails that test.
const ALLOW_ATTRIBUTE_BASELINE: usize = 455;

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

/// The opening of a `cfg_attr`, inner and outer (P00.S17: an allowance under
/// a condition counts like the others). An opening alone makes the line
/// count for nothing: the line is one when the attribute carries an
/// allowance of `CARRIED_ALLOWANCES`, read from the attribute up to the `)`
/// that closes it. Assembled as the needles above are.
const CONDITIONAL_OPENINGS: [&str; 2] = [concat!("#![cfg_at", "tr("), concat!("#[cfg_at", "tr(")];

/// What a `cfg_attr` carries that makes it an allowance: `allow` or
/// `expect`, a word of its own and followed by `(`.
const CARRIED_ALLOWANCES: [&str; 2] = ["allow", "expect"];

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
         (baseline {ALLOW_ATTRIBUTE_BASELINE}, outer and inner, plain or under a `cfg_attr`). Fix \
         the finding, remove an old allowance, or change this baseline in the same commit with a \
         written reason"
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
/// allowances: at the top of a file and indented inside a test module. Each
/// comes as `(where, the text with it, the same text without it)`.
fn sites(attribute: &str) -> Vec<(&'static str, String, String)> {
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
    ]
}

/// `sites`, and the attribute at the top of a file with its lint list on the
/// lines below the opening.
fn placements(attribute: &str) -> Vec<(&'static str, String, String)> {
    let mut out = sites(attribute);
    out.push((
        "with its lint list on the lines below",
        format!(
            "{}\nfn main() {{}}\n",
            attribute.replace("clippy::unwrap_used)]", "\n    clippy::unwrap_used,\n)]")
        ),
        "fn main() {}\n".to_string(),
    ));
    out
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

/// The openings of a `cfg_attr`, inner and outer (P00.S17), apart from the
/// attribute as the needles above are: the scan reads this file too.
const INNER_CFG_ATTR_OPENING: &str = concat!("#![cfg_at", "tr(");
const OUTER_CFG_ATTR_OPENING: &str = concat!("#[cfg_at", "tr(");

/// What the code under `core/crates` writes under the condition, and the
/// lint list it carries: line 9 of `oxploy-api/src/lib.rs` and line 1338 of
/// `oxploy-api/src/routers/mod.rs`.
const UNDER_TEST: &str = "test";
const WITHOUT_BILLING: &str = "not(feature = \"billing\")";
const CRATE_ROOT_LINTS: &str = "allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)";
const STRIPE_MODULE_LINTS: &str = "allow(dead_code)";

/// An allowance under a condition, in the two shapes the scan has to tell
/// apart: as the code writes it, and with its condition and its lint list on
/// separate lines. Each comes as `(shape, the attribute)`.
fn conditional_allowances(
    opening: &str,
    condition: &str,
    lints: &str,
) -> Vec<(&'static str, String)> {
    vec![
        ("as the code writes it", format!("{opening}{condition}, {lints})]")),
        (
            "with its condition and its lint list on separate lines",
            format!("{opening}\n    {condition},\n    {lints},\n)]"),
        ),
    ]
}

/// P00.S17 (REP-030). An allowance under a condition is an allowance. The
/// Acceptance of that step, in both of its halves, for an inner `cfg_attr`
/// and an outer one, for `allow(` and for `expect(`, in each shape and in
/// each place the code writes one.
#[test]
fn an_allowance_under_a_condition_counts_like_the_others() {
    let forms = [
        (INNER_CFG_ATTR_OPENING, UNDER_TEST, CRATE_ROOT_LINTS, INNER_ALLOW_ATTRIBUTE),
        (INNER_CFG_ATTR_OPENING, UNDER_TEST, "expect(clippy::unwrap_used)", INNER_EXPECT_ATTRIBUTE),
        (OUTER_CFG_ATTR_OPENING, WITHOUT_BILLING, STRIPE_MODULE_LINTS, OUTER_ALLOW_ATTRIBUTE),
        (OUTER_CFG_ATTR_OPENING, WITHOUT_BILLING, "expect(dead_code)", OUTER_EXPECT_ATTRIBUTE),
    ];
    for (opening, condition, lints, unconditional) in forms {
        let plain = sites(unconditional);
        for (shape, conditional) in conditional_allowances(opening, condition, lints) {
            for (place, (where_, with, without)) in sites(&conditional).into_iter().enumerate() {
                assert_eq!(
                    allowance_lines(&with),
                    allowance_lines(&without) + 1,
                    "adding {conditional} {where_}, {shape}, must raise the count the guard sees"
                );
                assert_eq!(
                    allowance_lines(&without),
                    allowance_lines(&with) - 1,
                    "deleting {conditional} {where_}, {shape}, must lower the count the guard sees"
                );
                assert_eq!(
                    allowance_lines(&with),
                    allowance_lines(&plain[place].1),
                    "{conditional} {where_}, {shape}, must count like {unconditional}"
                );
            }
        }
    }
}

/// P00.S17 (REP-030). What a `cfg_attr` carries is read from the attribute
/// alone, as Rust reads it: an `allow(` in a string or a comment of the
/// attribute is none, a `)` in one does not close it, and what stands after
/// the attribute is not its own. Each case is `(what it pins, the text, how
/// many lines the guard must see)`. The cases that end in 1 are read past a
/// literal or a comment to the allowance behind it.
#[test]
fn a_cfg_attr_is_an_allowance_for_what_it_carries_in_code_alone() {
    let plain = INNER_ALLOW_ATTRIBUTE;
    let inner = INNER_CFG_ATTR_OPENING;
    let cases = vec![
        (
            "another attribute, and no allowance",
            format!("{inner}docsrs, feature(doc_auto_cfg))]"),
            0,
        ),
        ("a lint level that is no allowance", format!("{inner}test, warn(unused))]"), 0),
        ("a word that ends in allow", format!("{inner}test, disallow(unused))]"), 0),
        ("an allow( quoted in a string", format!("{inner}docsrs, doc = \"allow(unused)\")]"), 0),
        (
            "an allow( quoted in a raw string",
            format!("{inner}docsrs, doc = r#\"see \"allow(unused)\" in prose\"#, feature(y))]"),
            0,
        ),
        (
            "an allow( quoted in a line comment inside the attribute",
            format!("{inner}\n    test,\n    // allow(unused) was here\n    feature(y),\n)]"),
            0,
        ),
        (
            "an allow( quoted in a block comment nested in another",
            format!(
                "{inner}\n    test, /* outer /* nested */ allow(unused) */\n    feature(y),\n)]"
            ),
            0,
        ),
        (
            "a string of the attribute",
            format!("{inner}docsrs, doc = \"see allow(unused) in prose\", allow(unused))]"),
            1,
        ),
        ("a ) quoted in a string", format!("{inner}docsrs, doc = \":-)\", allow(unused))]"), 1),
        (
            "a ) quoted in a raw string",
            format!("{inner}docsrs, doc = r##\"a )\"# and a quote\"##, allow(unused))]"),
            1,
        ),
        ("a character literal", format!("{inner}docsrs, doc = ')', allow(unused))]"), 1),
        ("a raw identifier", format!("{inner}docsrs, doc(r#Try), allow(unused))]"), 1),
        (
            "a line comment inside the attribute",
            format!("{inner}\n    test, // under test only\n    allow(unused),\n)]"),
            1,
        ),
        (
            "a block comment inside the attribute",
            format!("{inner}\n    test, /* ( */\n    allow(unused),\n)]"),
            1,
        ),
        (
            "an inner allowance on the line after the attribute",
            format!("{inner}docsrs, doc = \":-)\")]\n{plain}"),
            1,
        ),
        (
            "an inner allowance after an attribute of several lines",
            format!("{inner}\n    docsrs,\n    feature(doc_auto_cfg),\n)]\n{plain}"),
            1,
        ),
        (
            "a doc comment quoting the whole conditional allowance",
            format!("//! The crate root says `{inner}test, allow(unused))`.\nfn main() {{}}\n"),
            0,
        ),
    ];
    for (what, text, expected) in cases {
        assert_eq!(allowance_lines(&text), expected, "{what}:\n{text}");
    }
}

/// P00.S18 (REP-031). The lints that report code nothing uses: an import, a
/// binding and a clone.
const UNUSED_CODE_LINTS: [&str; 3] =
    ["unused_imports", "unused_variables", "clippy::redundant_clone"];

/// The groups that hold a lint of `UNUSED_CODE_LINTS` in the pinned
/// toolchain, probed on rustc and clippy 1.100.0: rustc's `unused` holds the
/// first two, clippy keeps `clippy::redundant_clone` in its nursery, and
/// `warnings` holds every lint.
const UNUSED_CODE_LINT_GROUPS: [&str; 3] = ["unused", "warnings", "clippy::nursery"];

/// Whether a lint an `allow` names silences one of `UNUSED_CODE_LINTS`:
/// itself, with or without its `rustc::` tool, or a group that holds it.
fn silences_an_unused_code_lint(lint: &str) -> bool {
    let lint = lint.strip_prefix("rustc::").unwrap_or(lint);
    UNUSED_CODE_LINTS.contains(&lint) || UNUSED_CODE_LINT_GROUPS.contains(&lint)
}

/// P00.S18 (REP-031). Which lints an `allow` may name for the guard to read
/// it: the three by name, with or without the `rustc::` tool, and the groups
/// that hold them. A lint that reports something else, and a group that holds
/// none of the three, is not read; `clippy::perf` and `clippy::all` are among
/// those, since clippy 1.100.0 keeps `clippy::redundant_clone` in its nursery.
#[test]
fn a_lint_silences_an_unused_code_lint_by_its_name_or_by_a_group_holding_it() {
    let silencing = [
        "unused_imports",
        "rustc::unused_imports",
        "unused_variables",
        "rustc::unused_variables",
        "clippy::redundant_clone",
        "unused",
        "warnings",
        "clippy::nursery",
    ];
    for lint in silencing {
        assert!(
            silences_an_unused_code_lint(lint),
            "{lint} silences a lint that reports unused code"
        );
    }
    let other = [
        "clippy::unwrap_used",
        "missing_docs",
        "dead_code",
        "unused_mut",
        "clippy::perf",
        "clippy::all",
        "clippy::map_unwrap_or",
        "rustc::dead_code",
    ];
    for lint in other {
        assert!(!silences_an_unused_code_lint(lint), "{lint} silences none of the three");
    }
}

/// P00.S18 (REP-031). The Acceptance of that step, in its first clause: no
/// file-level allowance under `core/crates` silences `unused_imports`,
/// `unused_variables` or `clippy::redundant_clone` for code outside a test
/// module. A file-level allowance is an inner attribute at the root of a
/// file, and it covers every item of the file, so it covers that code by
/// standing where it does. The alternative the Do of that step leaves, an
/// allowance that covers only the test module needing it, stands inside the
/// module or on its declaration, where the scan does not read it.
#[test]
fn no_file_level_allowance_silences_a_lint_that_reports_unused_code() {
    let root = repo_root();
    let mut found = Vec::new();
    for path in rust_sources() {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for (line, lints) in file_level_allowances(&text) {
            let silenced: Vec<&str> = lints
                .iter()
                .filter(|lint| silences_an_unused_code_lint(lint))
                .map(String::as_str)
                .collect();
            if silenced.is_empty() {
                continue;
            }
            let file = path.strip_prefix(&root).unwrap_or(&path).display();
            found.push(format!("{}:{line}: {}", file, silenced.join(", ")));
        }
    }
    assert!(
        found.is_empty(),
        "core/crates carries a file-level allowance that silences a lint reporting code nothing \
         uses, an unused import, a binding nothing reads or a redundant clone. It covers every item \
         of its file, the code outside any test module included. Fix the code so that the allowance \
         goes, or let it cover the test module alone that needs it (P00.S18, REP-031):\n  {}",
        found.join("\n  ")
    );
}

/// The scan is only good for the tree if it reads real files as it reads the
/// fixtures. `core/crates/oxploy-api/src/lib.rs` carries the two forms a
/// file-level allowance takes in the tree: one under a condition, and a list
/// on several lines with a comment inside. A change to what that file allows
/// at its root changes this pin with it.
#[test]
fn the_scan_reads_the_file_level_allowances_the_tree_carries() {
    let text = read_repo_file("core/crates/oxploy-api/src/lib.rs");
    let read: Vec<Vec<String>> =
        file_level_allowances(&text).into_iter().map(|(_, lints)| lints).collect();
    let expected = vec![
        ["clippy::unwrap_used", "clippy::expect_used", "clippy::panic"]
            .map(str::to_string)
            .to_vec(),
        [
            "clippy::cast_possible_truncation",
            "clippy::items_after_statements",
            "clippy::similar_names",
            "clippy::option_if_let_else",
            "clippy::manual_let_else",
        ]
        .map(str::to_string)
        .to_vec(),
    ];
    assert_eq!(
        read, expected,
        "the scan no longer reads the file-level allowances of core/crates/oxploy-api/src/lib.rs as it \
         did; if that file's root changed, change this pin with it, and if not, the scan lost a form"
    );
}

/// The opening of a plain inner allowance, for a fixture whose lint list
/// stands on the lines below it. Assembled as the needles of the count are,
/// since the count reads this file too.
const INNER_ALLOW_OPENING: &str = concat!("#![all", "ow(");

/// An inner allowance of `lints` on one line, as the code writes it.
fn inner_allowance(lints: &str) -> String {
    INNER_ALLOW_ATTRIBUTE.replace("clippy::unwrap_used", lints)
}

/// One file-level allowance as the cases below expect it: the line of its
/// opening and the lints it allows.
fn allowance_at(line: usize, lints: &[&str]) -> FileLevelAllowance {
    (line, lints.iter().map(|lint| (*lint).to_string()).collect())
}

/// P00.S18 (REP-031). What the scan reads of a file: the inner attributes at
/// its root, as the code under `core/crates` writes them, and nothing else.
/// Each case is `(what it pins, the text, the file-level allowances it
/// holds)`. The cases that hold none are the forms the Acceptance leaves
/// alone, and the text that is no allowance at all.
#[test]
fn file_level_allowances_are_read_from_the_root_of_a_file_alone() {
    let plain = "fn main() {}\n";
    let opening = INNER_ALLOW_OPENING;
    let conditional = INNER_CFG_ATTR_OPENING;
    let cases: Vec<(&str, String, Vec<FileLevelAllowance>)> = vec![
        (
            "one lint, as the code writes it",
            format!("{}\n{plain}", inner_allowance("unused_imports")),
            vec![allowance_at(1, &["unused_imports"])],
        ),
        (
            "a list with the lint last, as the services of `oxploy-infra` wrote it",
            format!(
                "{}\n{plain}",
                inner_allowance(
                    "missing_docs, clippy::too_many_arguments, clippy::wildcard_imports, unused_imports"
                )
            ),
            vec![allowance_at(
                1,
                &[
                    "missing_docs",
                    "clippy::too_many_arguments",
                    "clippy::wildcard_imports",
                    "unused_imports",
                ],
            )],
        ),
        (
            "after the doc comments of the file",
            format!(
                "//! Infrastructure CRUD services.\n//!\n//! Each function wraps an operation.\n\n{}\n{plain}",
                inner_allowance("unused_variables")
            ),
            vec![allowance_at(5, &["unused_variables"])],
        ),
        (
            "after a block doc comment",
            format!("/*! Services,\n * wrapped. */\n{}\n{plain}", inner_allowance("unused_variables")),
            vec![allowance_at(3, &["unused_variables"])],
        ),
        (
            "with its lint list on the lines below",
            format!("{opening}\n    clippy::unwrap_used,\n    unused_imports,\n)]\n{plain}"),
            vec![allowance_at(1, &["clippy::unwrap_used", "unused_imports"])],
        ),
        (
            "with a comment inside its list",
            format!(
                "{opening}\n    // conversions against the DB layer;\n    unused_imports,\n)]\n{plain}"
            ),
            vec![allowance_at(1, &["unused_imports"])],
        ),
        (
            "under a condition, as the code writes it",
            format!("{conditional}test, allow(unused_variables))]\n{plain}"),
            vec![allowance_at(1, &["unused_variables"])],
        ),
        (
            "under a condition, with its lint list on the lines below",
            format!(
                "{conditional}\n    test,\n    allow(\n        clippy::unwrap_used,\n        unused_variables,\n    ),\n)]\n{plain}"
            ),
            vec![allowance_at(1, &["clippy::unwrap_used", "unused_variables"])],
        ),
        (
            "named with its tool",
            format!("{}\n{plain}", inner_allowance("rustc::unused_imports")),
            vec![allowance_at(1, &["rustc::unused_imports"])],
        ),
        (
            "a group of rustc",
            format!("{}\n{plain}", inner_allowance("unused")),
            vec![allowance_at(1, &["unused"])],
        ),
        (
            "the nursery of clippy",
            format!("{}\n{plain}", inner_allowance("clippy::nursery")),
            vec![allowance_at(1, &["clippy::nursery"])],
        ),
        (
            "every warning",
            format!("{}\n{plain}", inner_allowance("warnings")),
            vec![allowance_at(1, &["warnings"])],
        ),
        (
            "a lint with a reason",
            format!(
                "{}\n{plain}",
                inner_allowance("unused_imports, reason = \"an import nothing uses\"")
            ),
            vec![allowance_at(1, &["unused_imports"])],
        ),
        (
            "two allowances, each on its own line",
            format!(
                "{}\n{}\n{plain}",
                inner_allowance("unused_imports"),
                inner_allowance("missing_docs")
            ),
            vec![allowance_at(1, &["unused_imports"]), allowance_at(2, &["missing_docs"])],
        ),
        (
            "after an inner attribute that is no allowance",
            format!("#![warn(missing_docs)]\n{}\n{plain}", inner_allowance("unused_variables")),
            vec![allowance_at(2, &["unused_variables"])],
        ),
        (
            "past a string of the head naming the lint",
            format!(
                "#![doc = \"unused_imports is named here\"]\n{}\n{plain}",
                inner_allowance("unused_variables")
            ),
            vec![allowance_at(2, &["unused_variables"])],
        ),
        (
            "past a string of the head quoting a whole allowance",
            format!(
                "#![doc = \"the file said {}\"]\n{}\n{plain}",
                inner_allowance("unused_imports"),
                inner_allowance("unused_variables")
            ),
            vec![allowance_at(2, &["unused_variables"])],
        ),
        (
            "inside a test module",
            format!(
                "#[cfg(test)]\nmod tests {{\n    use super::*;\n    {}\n}}\n",
                inner_allowance("unused_variables")
            ),
            vec![],
        ),
        (
            "on the declaration of a test module",
            format!("#[cfg(test)]\n{opening}\n    clippy::unwrap_used,\n    unused_imports,\n)]\nmod tests {{\n}}\n"),
            vec![],
        ),
        (
            "on an item",
            format!(
                "{}\nfn main() {{}}\n",
                OUTER_ALLOW_ATTRIBUTE.replace("clippy::unwrap_used", "unused_variables")
            ),
            vec![],
        ),
        (
            "a level that is no allowance",
            "#![warn(unused_imports)]\n#![deny(unused_variables)]\n#![forbid(unused_imports)]\nfn main() {}\n"
                .to_string(),
            vec![],
        ),
        (
            "an expectation, which asks for the lint instead of silencing it",
            format!(
                "{}\n{plain}",
                INNER_EXPECT_ATTRIBUTE.replace("clippy::unwrap_used", "unused_imports")
            ),
            vec![],
        ),
        (
            "a condition that carries no allowance",
            format!("{conditional}docsrs, doc = \"allow(unused_imports)\")]\n{plain}"),
            vec![],
        ),
        ("a word that ends in allow", format!("{conditional}test, disallow(unused))]\n{plain}"), vec![]),
        (
            "a doc comment quoting one",
            format!("//! The former file-level `{}` is gone.\n{plain}", inner_allowance("unused_imports")),
            vec![],
        ),
        (
            "a block doc comment quoting one",
            format!("/*! {} */\n{plain}", inner_allowance("unused_imports")),
            vec![],
        ),
        (
            "a comment of the head quoting one",
            format!("// {}\n{plain}", inner_allowance("unused_imports")),
            vec![],
        ),
        (
            "a comment inside an attribute",
            format!(
                "{conditional}\n    // {}\n    feature(y),\n)]\n{plain}",
                inner_allowance("unused_imports")
            ),
            vec![],
        ),
        (
            "a raw string inside an attribute",
            format!(
                "{conditional}docsrs, doc = r#\"{}\"#, feature(y))]\n{plain}",
                inner_allowance("unused_imports")
            ),
            vec![],
        ),
        (
            "an allowance of a lint the Acceptance does not name, which the scan still reads",
            format!(
                "#![warn(missing_docs)]\n{}\n{plain}",
                inner_allowance("clippy::cast_possible_wrap")
            ),
            vec![allowance_at(2, &["clippy::cast_possible_wrap"])],
        ),
    ];
    for (what, text, expected) in cases {
        assert_eq!(file_level_allowances(&text), expected, "{what}:\n{text}");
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
/// outer or inner, written plain or as a `cfg_attr` that carries one.
///
/// A line counts when its code holds an opening: the part before any `//`
/// comment. An attribute always opens before any comment of its line, and a
/// comment that quotes an opening describes an allowance and is none. A
/// `cfg_attr` counts for what it carries, on the line of its opening or on a
/// line below it: the attribute is read as far as the `)` that closes it.
fn allowance_lines(text: &str) -> usize {
    let mut held = BTreeSet::new();
    let mut start = 0;
    for (index, line) in text.split_inclusive('\n').enumerate() {
        let code = code_of(line);
        if ALLOWANCE_OPENINGS.iter().any(|opening| code.contains(opening))
            || opens_conditional_allowance(code, &text[start..])
        {
            held.insert(index);
        }
        start += line.len();
    }
    held.len()
}

/// One file-level allowance as `file_level_allowances` reads it: the line of
/// its opening and the lints the `allow` names.
type FileLevelAllowance = (usize, Vec<String>);

/// The file-level allowances of `text`: for each inner attribute at the root
/// of the file that carries an `allow`, itself or as a `cfg_attr` carries
/// it, the line of its opening and the lints the `allow` names.
///
/// The inner attributes of a file all stand before its first item, so the
/// file is read as far as that item and no further: an allowance inside a
/// module after it, in a test module for one, covers that module alone. The
/// doc comments of the file are comments to the scan, like any other.
fn file_level_allowances(text: &str) -> Vec<FileLevelAllowance> {
    let line = Cell::new(1usize);
    let mut chars = text
        .chars()
        .inspect(|c| {
            if *c == '\n' {
                line.set(line.get() + 1);
            }
        })
        .peekable();
    let mut allowances = Vec::new();
    // The end of the file ends the read by itself: a change to the arm that
    // ends it at the first item can then only misread a file, which a test
    // reports, and never read past the end, which nothing would report.
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            '/' if chars.peek() == Some(&'/') => skip_line_comment(&mut chars),
            '/' if chars.peek() == Some(&'*') => skip_block_comment(&mut chars),
            '#' if chars.peek() == Some(&'!') => {
                let opening = line.get();
                let _ = chars.next();
                if chars.peek() != Some(&'[') {
                    break;
                }
                let _ = chars.next();
                let lints: Vec<String> = carried_lists_until(&mut chars, '[', ']')
                    .into_iter()
                    .filter(|(kind, _)| *kind == "allow")
                    .flat_map(|(_, lints)| lints)
                    .collect();
                if !lints.is_empty() {
                    allowances.push((opening, lints));
                }
            }
            _ => break,
        }
    }
    allowances
}

/// Whether the code of a line opens a `cfg_attr` that carries an allowance.
/// `tail` is the text from the start of that line, so that an attribute
/// opened in the code is read on into the lines below it.
fn opens_conditional_allowance(code: &str, tail: &str) -> bool {
    let mut from = 0;
    while let Some(at) = conditional_opening_at(code, from) {
        if carries_allowance(&tail[at..]) {
            return true;
        }
        from = at + 1;
    }
    false
}

/// Where the first opening of a `cfg_attr` stands in `code`, from `from` on.
fn conditional_opening_at(code: &str, from: usize) -> Option<usize> {
    CONDITIONAL_OPENINGS
        .iter()
        .filter_map(|opening| code[from..].find(opening))
        .map(|at| from + at)
        .min()
}

/// Whether the `cfg_attr` attribute that opens where `tail` begins carries
/// an allowance: `allow(` or `expect(` as a word of its own, in code, from
/// the `(` that opens the attribute to the one that closes it.
fn carries_allowance(tail: &str) -> bool {
    tail.split_once('(').is_some_and(|(_, arguments)| {
        !carried_lists_until(&mut arguments.chars().peekable(), '(', ')').is_empty()
    })
}

/// A token of Rust source as the scans read an attribute: a word, or one of
/// the signs an attribute is built from.
#[derive(Debug, PartialEq, Eq)]
enum Token {
    /// An identifier: a lint, a tool, or the `allow` or the `expect` a
    /// `cfg_attr` carries.
    Word(String),
    /// `(`, `)`, `[`, `]`, `,`, `=` or `:`.
    Sign(char),
}

/// The next token of the source `chars` reads that an attribute is built
/// from: a word, or one of `(`, `)`, `[`, `]`, `,`, `=` and `:`. A string
/// literal, a character literal and a comment are read past as Rust reads
/// them, whichever sign or word they show, and every other character is
/// passed over. `None` at the end of the text.
///
/// The text is read as Rust reads it, so that an attribute ends where it
/// ends: a parenthesis inside a string or a character literal closes nothing,
/// and neither a literal nor a comment carries an allowance.
fn next_token<I>(chars: &mut Peekable<I>) -> Option<Token>
where
    I: Iterator<Item = char> + Clone,
{
    loop {
        let c = chars.next()?;
        match c {
            '"' => skip_string(chars),
            '/' if chars.peek() == Some(&'/') => skip_line_comment(chars),
            '/' if chars.peek() == Some(&'*') => skip_block_comment(chars),
            '\'' => skip_char_literal(chars),
            _ if is_word_char(c) => {
                let (read, after) = (word(chars, c), chars.peek().copied());
                match (read.as_str(), after) {
                    ("r" | "br" | "cr", Some('"')) => skip_raw_string(chars),
                    ("r" | "br" | "cr", Some('#')) if raw_string_opens(chars) => {
                        skip_raw_string(chars);
                    }
                    ("b" | "c", Some('"')) => skip_string(chars),
                    ("b", Some('\'')) => skip_char_literal(chars),
                    _ => return Some(Token::Word(read)),
                }
            }
            '(' | ')' | '[' | ']' | ',' | '=' | ':' => return Some(Token::Sign(c)),
            _ => {}
        }
    }
}

/// The allowance lists among the tokens `chars` reads, up to the `closing`
/// sign that ends them, `opening` being the one a nested pair starts with:
/// for each `allow` or `expect` of `CARRIED_ALLOWANCES`, as a word of its own
/// and followed by `(`, that word and the lints it names.
fn carried_lists_until<I>(
    chars: &mut Peekable<I>,
    opening: char,
    closing: char,
) -> Vec<(&'static str, Vec<String>)>
where
    I: Iterator<Item = char> + Clone,
{
    let mut lists = Vec::new();
    let mut carried: Option<&'static str> = None;
    let mut depth = 1usize;
    while depth > 0 {
        match next_token(chars) {
            None => break,
            Some(Token::Sign('(')) => {
                if let Some(kind) = carried.take() {
                    lists.push((kind, lint_list(chars)));
                } else if opening == '(' {
                    depth += 1;
                }
            }
            Some(Token::Sign(c)) if c == opening => depth += 1,
            Some(Token::Sign(c)) if c == closing => depth -= 1,
            Some(Token::Word(read)) => {
                carried = CARRIED_ALLOWANCES.iter().find(|kind| **kind == read).copied();
            }
            Some(_) => carried = None,
        }
    }
    lists
}

/// The lints an `allow` or an `expect` names: `chars` reads from after its
/// `(` to the `)` that closes it. The items of the list are lints, paths
/// such as `clippy::redundant_clone`, each one followed by a comma; a
/// `reason = "..."` names none.
fn lint_list<I>(chars: &mut Peekable<I>) -> Vec<String>
where
    I: Iterator<Item = char> + Clone,
{
    let mut lints = Vec::new();
    let mut item = String::new();
    let mut depth = 1usize;
    while depth > 0 {
        match next_token(chars) {
            None => break,
            Some(Token::Sign('(')) => depth += 1,
            Some(Token::Sign(')')) => {
                depth -= 1;
                if depth == 0 {
                    end_item(&mut item, &mut lints);
                }
            }
            Some(Token::Sign(',')) if depth == 1 => end_item(&mut item, &mut lints),
            Some(Token::Sign(c)) if depth == 1 => item.push(c),
            Some(Token::Word(read)) if depth == 1 => item.push_str(&read),
            Some(_) => {}
        }
    }
    lints
}

/// The end of an item of a lint list: a lint is kept, and an empty item or a
/// `reason = "..."` is dropped.
fn end_item(item: &mut String, lints: &mut Vec<String>) {
    if item.is_empty() || item.contains('=') {
        item.clear();
    } else {
        lints.push(std::mem::take(item));
    }
}

/// Whether a raw string literal opens at the `#` that stands to be read: as
/// many `#`s and then a `"`, where a raw identifier has a letter.
///
/// The readers from here to `skip_char_literal` take the characters of Rust
/// source as any iterator yields them: `str::chars` for the arguments of one
/// attribute, and a line-counting one for the root of a file.
fn raw_string_opens<I>(chars: &Peekable<I>) -> bool
where
    I: Iterator<Item = char> + Clone,
{
    let mut look = chars.clone();
    while look.next_if(|c| *c == '#').is_some() {}
    look.peek() == Some(&'"')
}

/// A word of the text: `first` and each character after it that continues an
/// identifier. The character that ends it stays to be read.
fn word<I>(chars: &mut Peekable<I>, first: char) -> String
where
    I: Iterator<Item = char>,
{
    let mut word = String::from(first);
    while let Some(c) = chars.next_if(|c| is_word_char(*c)) {
        word.push(c);
    }
    word
}

/// Whether `c` continues an identifier: a letter, a digit or `_`.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The rest of a string literal, from after its opening `"`: `\` takes the
/// character after it, and an unescaped `"` ends it.
fn skip_string<I>(chars: &mut Peekable<I>)
where
    I: Iterator<Item = char>,
{
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let _ = chars.next();
            }
            '"' => break,
            _ => {}
        }
    }
}

/// The rest of a raw string literal, from before the `#`s that open it: up
/// to the `"` that as many `#`s follow.
fn skip_raw_string<I>(chars: &mut Peekable<I>)
where
    I: Iterator<Item = char>,
{
    let opening = hashes(chars);
    let _ = chars.next();
    while let Some(c) = chars.next() {
        if c == '"' && hashes(chars) == opening {
            break;
        }
    }
}

/// The `#`s that stand to be read, and past them.
fn hashes<I>(chars: &mut Peekable<I>) -> usize
where
    I: Iterator<Item = char>,
{
    let mut count = 0;
    while chars.next_if(|c| *c == '#').is_some() {
        count += 1;
    }
    count
}

/// The rest of a `//` comment, from its second `/`: to the end of its line.
fn skip_line_comment<I>(chars: &mut Peekable<I>)
where
    I: Iterator<Item = char>,
{
    let _ = chars.find(|c| *c == '\n');
}

/// The rest of a `/* */` comment, from its `*`, with a comment nested in it
/// counted as one.
fn skip_block_comment<I>(chars: &mut Peekable<I>)
where
    I: Iterator<Item = char>,
{
    let mut depth = 1usize;
    while depth > 0 {
        match chars.next() {
            Some('*') if chars.peek() == Some(&'/') => {
                let _ = chars.next();
                depth -= 1;
            }
            Some('/') if chars.peek() == Some(&'*') => {
                let _ = chars.next();
                depth += 1;
            }
            Some(_) => {}
            None => break,
        }
    }
}

/// The rest of a character literal, from after its opening `'`: its one
/// character, an escape included, and the `'` that ends it. A lifetime opens
/// no literal: its first letter is read here and nothing after it.
fn skip_char_literal<I>(chars: &mut Peekable<I>)
where
    I: Iterator<Item = char>,
{
    let escaped = chars.peek() == Some(&'\\');
    let _ = chars.next();
    if escaped {
        let unicode = chars.peek() == Some(&'u');
        let _ = chars.next();
        if unicode {
            let _ = chars.find(|c| *c == '}');
        }
    }
    if chars.peek() == Some(&'\'') {
        let _ = chars.next();
    }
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
