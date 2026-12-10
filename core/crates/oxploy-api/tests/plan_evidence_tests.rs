//! Plan-evidence guard (P00.S12, REP-024).
//!
//! A feature row's evidence is the contract behind its ✅: a reader must be
//! able to re-run what the row cites. Commit 0e6b270 (P14.S02) renamed the
//! last feature gate from `cloud` to `billing` and updated the code, the CI
//! workflow and the pinning tests — but not the plan: REP-006's closing
//! re-verification and REP-023's whole row kept citing cargo commands with
//! the removed flag, which fails on HEAD with `error: the package
//! 'oxploy-api' does not contain this feature: cloud`. A ✅ row whose proof
//! command cannot run is indistinguishable from a ✅ row with no proof.
//!
//! What can be pinned in code is the mechanical half of that contract:
//! every feature flag cited anywhere under `docs/plans/` must name a
//! feature some crate under `core/` still declares, so the next rename
//! that forgets the plan reddens an ordinary test run instead of
//! surviving until an audit. Dated history logs under `docs/status/` are
//! not scanned: they record what was run on a past date, not what a
//! reader can run today.
//!
//! Written without a single `unwrap`/`expect`, matching
//! `toolchain_tests.rs`.

use std::fs;
use std::path::PathBuf;

/// Repo root (`core/crates/oxploy-api` -> 3 levels up).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../")
}

/// Every feature name declared in a `[features]` table of the workspace
/// manifests: `core/Cargo.toml` plus one manifest per crate. Cargo also
/// accepts optional-dependency names as feature flags; no plan cites one,
/// so the guard stays strict — a citation must name a declared feature,
/// and a future optional-dep citation widens `declared_features` in the
/// same commit that introduces it.
fn declared_features() -> Vec<String> {
    let mut manifests = vec![repo_root().join("core/Cargo.toml")];
    if let Ok(entries) = fs::read_dir(repo_root().join("core/crates")) {
        for entry in entries.flatten() {
            let manifest = entry.path().join("Cargo.toml");
            if manifest.is_file() {
                manifests.push(manifest);
            }
        }
    }
    let mut names: Vec<String> = Vec::new();
    for manifest in manifests {
        let Ok(text) = fs::read_to_string(&manifest) else { continue };
        let mut in_features = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                in_features = trimmed == "[features]";
                continue;
            }
            if !in_features || trimmed.starts_with('#') {
                continue;
            }
            let Some((name, _)) = trimmed.split_once('=') else { continue };
            let name = name.trim();
            if !name.is_empty() && !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
        }
    }
    names.sort();
    names
}

/// Every feature-flag citation in `docs/plans/*.md`, as
/// `(file, line, feature)` triples. A citation is the literal `--features`
/// followed (after an optional `=`) by comma-separated names; a flag with
/// no name after it (line end, prose punctuation) cites nothing.
fn feature_citations() -> Vec<(String, usize, String)> {
    let mut citations = Vec::new();
    let plans = repo_root().join("docs/plans");
    let Ok(entries) = fs::read_dir(plans) else { return citations };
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
            let mut rest = line;
            while let Some(start) = rest.find("--features") {
                let tail = &rest[start + "--features".len()..];
                let after = tail.strip_prefix('=').unwrap_or(tail);
                let names: String = after
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                    .collect();
                for name in names.split(',') {
                    if !name.is_empty() {
                        citations.push((file.clone(), index + 1, name.to_string()));
                    }
                }
                rest = after;
            }
        }
    }
    citations
}

#[test]
fn plan_feature_citations_name_features_the_workspace_declares() {
    let declared = declared_features();
    assert!(
        declared.iter().any(|feature| feature == "billing"),
        "the workspace declares no feature named `billing`; either the gate was renamed again or \
         this guard's manifest scan broke. Declared: {declared:?}"
    );
    let dead: Vec<String> = feature_citations()
        .into_iter()
        .filter(|(_, _, feature)| !declared.iter().any(|d| d == feature))
        .map(|(file, line, feature)| format!("docs/plans/{file}:{line}: `--features {feature}`"))
        .collect();
    assert!(
        dead.is_empty(),
        "docs/plans cites cargo features no crate under core/ declares (a rename or deletion that \
         did not update the plan — the cited evidence command errors on HEAD exactly as REP-006's \
         did):\n  {}\nThe workspace declares: {declared:?}",
        dead.join("\n  ")
    );
}

/// The other test is only meaningful if the scanner finds citations at
/// all: a parser regression that matches zero lines would make it
/// vacuously green.
#[test]
fn the_plans_do_cite_feature_flags_for_the_scanner_to_check() {
    let citations = feature_citations();
    assert!(
        !citations.is_empty(),
        "docs/plans cites no `--features` flag at all; if the plans genuinely stopped citing any, \
         delete this guard with the last citation — otherwise the scanner above is broken"
    );
}
