#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Runtime rebrand guardrail (P00.S04 / REP-004).
//!
//! The step's original verify gate
//! (`grep -rni dokploy core/crates --include='*.rs' | grep -v '//'`) was
//! self-defeating: every URL contains `//`, so runtime string literals
//! carrying the upstream name — the default template registry URL and the
//! notification-email logo image — were filtered out as if they were
//! comments, and the gate printed nothing while both literals shipped.
//!
//! This guard does what that grep claimed to do: it strips comments from
//! every product source file (string-aware, so `//` inside a string is not
//! a comment and string *content* is kept, because a string literal is
//! runtime behaviour) and fails if the upstream name survives in code.
//! Unit tests inside `src/` that need to spell the forbidden word assemble
//! it with `concat!` (same trick as `cleanroom_tests.rs`), which this
//! scanner intentionally still flags when written out in full.
//!
//! Sanctioned exceptions, and only these:
//!
//! * `oxploy-infra/src/db/migrations.rs` and `oxploy-infra/src/db/`
//!   `migrations/` — the pre-branch migrations are restored byte-for-byte
//!   to their upstream-era content and the forward rename migration must
//!   spell the identifiers it renames (see REP-004; their sha256s are
//!   frozen by `migration_append_only_tests`).
//!
//! Tests under `tests/` are not scanned: test binaries are not runtime,
//! and the schema-upgrade tests must assert the old names.

use std::fs;
use std::path::{Path, PathBuf};

/// The upstream name no product source may carry into runtime, spelled
/// via `concat!` so this guard file itself is never a hit.
const FORBIDDEN_NAME: &str = concat!("dok", "ploy");

/// Paths (relative to the repo root) allowed to keep the name in code:
/// the migration chain that upgrades upstream-era databases.
const SANCTIONED: &[&str] = &[
    "core/crates/oxploy-infra/src/db/migrations.rs",
    "core/crates/oxploy-infra/src/db/migrations",
];

/// Repo root (`core/crates/oxploy-api` -> 3 levels up).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../")
}

/// Every `.rs` file under some crate's `src/` directory (product code
/// only: nothing from `tests/`, `benches/` or `examples/`, and no
/// crate-root `build.rs`).
fn product_sources() -> Vec<PathBuf> {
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
            } else if path.extension().is_some_and(|e| e == "rs") && in_product_tree(&path) {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// True when the path runs through a `src` component and never through a
/// `tests`, `benches` or `examples` component.
fn in_product_tree(path: &Path) -> bool {
    let mut saw_src = false;
    for component in path.components() {
        match component.as_os_str().to_str() {
            Some("src") => saw_src = true,
            Some("tests" | "benches" | "examples") => return false,
            _ => {}
        }
    }
    saw_src
}

/// Strip comments from Rust source, string-aware:
///
/// * `//...` and (nested) `/* ... */` are removed — but never when the
///   delimiters sit inside a string or char literal.
/// * String and char literal *content* is kept: a name inside a literal is
///   a runtime value, exactly what this guard exists to catch.
/// * Raw strings (`r"..."`, `r#"..."#, ...) terminate on `"#` repeated,
///   with no escape handling, per the language.
/// * Newlines are preserved (comment text becomes blanks) so hit line
///   numbers match the original file.
///
/// A lifetime `'a` is distinguished from a char literal `'x'` by lookahead:
/// only `'\x'`-shaped and escape-shaped quotes consume a char literal.
fn strip_comments(source: &str) -> String {
    #[derive(PartialEq)]
    enum State {
        Code,
        Str,
        Char,
        RawStr(usize),
    }
    let bytes = source.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut state = State::Code;
    while i < bytes.len() {
        match state {
            State::Code => {
                if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    while i < bytes.len() && bytes[i] != b'\n' {
                        out.push(b' ');
                        i += 1;
                    }
                } else if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    let mut depth = 1usize;
                    out.push(b' ');
                    out.push(b' ');
                    i += 2;
                    while i < bytes.len() && depth > 0 {
                        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                            depth += 1;
                            out.extend_from_slice(b"  ");
                            i += 2;
                        } else if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                            depth -= 1;
                            out.extend_from_slice(b"  ");
                            i += 2;
                        } else {
                            out.push(if bytes[i] == b'\n' { b'\n' } else { b' ' });
                            i += 1;
                        }
                    }
                } else if bytes[i] == b'"' {
                    out.push(bytes[i]);
                    state = State::Str;
                    i += 1;
                } else if bytes[i] == b'\'' && is_char_literal(bytes, i) {
                    out.push(bytes[i]);
                    state = State::Char;
                    i += 1;
                } else if is_raw_string_start(bytes, i) {
                    let mut hashes = 0;
                    let mut j = i + 1;
                    while j < bytes.len() && bytes[j] == b'#' {
                        hashes += 1;
                        j += 1;
                    }
                    // keep the r##" opener, then enter raw-string state
                    out.extend_from_slice(&bytes[i..=j]);
                    state = State::RawStr(hashes);
                    i = j + 1;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            State::Str => {
                out.push(bytes[i]);
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    out.push(bytes[i + 1]);
                    i += 2;
                } else if bytes[i] == b'"' {
                    state = State::Code;
                    i += 1;
                } else {
                    i += 1;
                }
            }
            State::Char => {
                out.push(bytes[i]);
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    out.push(bytes[i + 1]);
                    i += 2;
                } else if bytes[i] == b'\'' {
                    state = State::Code;
                    i += 1;
                } else {
                    i += 1;
                }
            }
            State::RawStr(hashes) => {
                out.push(bytes[i]);
                if bytes[i] == b'"' {
                    let mut matched = 0;
                    while matched < hashes
                        && i + 1 + matched < bytes.len()
                        && bytes[i + 1 + matched] == b'#'
                    {
                        matched += 1;
                    }
                    if matched == hashes {
                        out.extend_from_slice(&bytes[i + 1..i + 1 + matched]);
                        i += 1 + matched;
                        state = State::Code;
                    } else {
                        i += 1;
                    }
                } else {
                    i += 1;
                }
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `'\n'`, `'\''`, `'a'` are char literals; `'a` (lifetime) is not.
fn is_char_literal(bytes: &[u8], i: usize) -> bool {
    let rest = &bytes[i + 1..];
    match rest.first() {
        Some(b'\\') => true,
        Some(_) => rest.get(1) == Some(&b'\''),
        None => false,
    }
}

/// `r"..."` / `r#"..."#` openers — but not an identifier tail followed by
/// a string (`bar"..."`) and not `br"..."` (the `b` is consumed as code
/// first, so at `i` the previous byte is alphanumeric).
fn is_raw_string_start(bytes: &[u8], i: usize) -> bool {
    if bytes[i] != b'r' {
        return false;
    }
    if i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_') {
        return false;
    }
    let mut j = i + 1;
    while j < bytes.len() && bytes[j] == b'#' {
        j += 1;
    }
    j < bytes.len() && bytes[j] == b'"'
}

fn sanctioned(path: &Path, root: &Path) -> bool {
    let Ok(rel) = path.strip_prefix(root) else {
        return false;
    };
    let rel = rel.display().to_string();
    SANCTIONED.iter().any(|s| rel == *s || rel.starts_with(&format!("{s}/")))
}

#[test]
fn no_upstream_name_survives_in_product_code() {
    let root = repo_root();
    let mut offenders: Vec<String> = Vec::new();
    for path in product_sources() {
        if sanctioned(&path, &root) {
            continue;
        }
        let Ok(source) = fs::read_to_string(&path) else {
            offenders.push(format!("{} (unreadable)", path.display()));
            continue;
        };
        let stripped = strip_comments(&source);
        let lowered = stripped.to_lowercase();
        if let Some(byte_pos) = lowered.find(FORBIDDEN_NAME) {
            let line = lowered[..byte_pos].matches('\n').count() + 1;
            let rel = path
                .strip_prefix(&root)
                .map_or_else(|_| path.display().to_string(), |p| p.display().to_string());
            offenders.push(format!("{rel}:{line}"));
        }
    }
    assert!(
        offenders.is_empty(),
        "upstream name found in non-comment product code (comments are stripped; string \
         literals count — a literal is runtime). Sanctioned: the migration chain only:\n{}",
        offenders.join("\n")
    );
}

#[cfg(test)]
mod strip_tests {
    use super::*;

    #[test]
    fn keeps_string_literals_and_drops_comments() {
        let src = r##"// dokploy comment
/* dokploy block
   still comment */
let url = "https://templates.dokploy.com"; // dokploy trailing
let raw = r#"img https://x/dokploy.png"#;
/* nested /* dokploy */ still comment */
let c = 'd';
let lifetime: &'static str = "dokploy";
"##;
        let stripped = strip_comments(src);
        assert_eq!(stripped.lines().count(), src.lines().count());
        // comment occurrences gone
        assert!(!stripped.lines().any(|l| l.contains("comment")));
        // string content kept (three literals carry the name)
        assert_eq!(stripped.matches(FORBIDDEN_NAME).count(), 3);
        // lifetime did not swallow the following string
        assert!(stripped.contains("&'static str"));
    }

    #[test]
    fn comment_marker_inside_string_is_not_a_comment() {
        let src = r#"let s = "https://templates.dokploy.com"; // real comment with name
let t = "no name here";"document // dokploy";"next";
"#;
        let stripped = strip_comments(src);
        // first literal kept, the doc-comment-like string kept, trailing comment gone
        assert!(stripped.contains("templates"));
        assert_eq!(stripped.matches(FORBIDDEN_NAME).count(), 2);
        assert!(stripped.contains("next"));
    }
}
