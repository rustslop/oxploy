//! The audit of sensitive columns (P15.S03, SEC-003).
//!
//! The security rule of `docs/engineering.md` says a new secret column is
//! encrypted, or the exception is written down. These tests keep that rule
//! from quietly rotting: every column of every entity whose name looks
//! sensitive must have a line in `sensitive-columns.txt` that says what
//! becomes of it. A column that is added without a line fails the first
//! test, a line that is stale fails the second, and a line that says the
//! column was not yet read fails the third, so the audit cannot be left
//! half done without saying so.
//!
//! A name is read from the entity as SeaORM reads it: the `column_name`
//! attribute when the field has one, and otherwise the field name in snake
//! case. What the test cannot see is whether a column that the ledger calls
//! `encrypted` really is: that was read by hand, column by column, and the
//! line of each says where.

#![allow(clippy::expect_used)]

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

/// The kinds of line the ledger holds. `unconfirmed` is one of them so the
/// table can name a column before its audit is done; [`no_column_is_unconfirmed`]
/// refuses it.
const KINDS: [&str; 6] = ["encrypted", "hashed", "public", "reference", "plain", "unconfirmed"];

/// The words in a column's name that make it look sensitive.
const WORDS: [&str; 9] = [
    "password",
    "passwd",
    "secret",
    "token",
    "privatekey",
    "apikey",
    "accesskey",
    "credential",
    "cookie",
];

/// Whether a column's name looks sensitive: by one of these words in it, or
/// by being `env`, `value` or `key`, or ending in `_env` or `_key`.
fn looks_sensitive(column: &str) -> bool {
    let flat: String = column.chars().filter(|c| *c != '_' && *c != '-').collect();
    let name = flat.to_lowercase();
    let words = column.to_lowercase().replace('-', "_");
    WORDS.iter().any(|word| name.contains(word))
        || matches!(words.as_str(), "env" | "value" | "key")
        || words.ends_with("_env")
        || words.ends_with("_key")
}

/// Every column of every entity on disk, as `(table, column)`.
fn columns_on_disk() -> BTreeSet<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/db/entities");
    let mut columns = BTreeSet::new();
    for entry in std::fs::read_dir(&dir).expect("entity directory must be readable") {
        let path = entry.expect("directory entry").path();
        if path.extension().is_none_or(|ext| ext != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("entity file must be readable");
        let mut table = String::new();
        let mut in_model = false;
        let mut pending_column_name = None;
        for line in text.lines() {
            let line = line.trim_start();
            if let Some(name) = attribute_value(line, "table_name") {
                table = name;
            }
            if line.starts_with("pub struct Model {") {
                in_model = true;
            }
            if !in_model {
                continue;
            }
            if line == "}" {
                in_model = false;
                continue;
            }
            if let Some(name) = attribute_value(line, "column_name") {
                pending_column_name = Some(name);
            }
            if let Some(field) = model_field(line) {
                let column = pending_column_name.take().unwrap_or_else(|| snake_case(field));
                columns.insert((table.clone(), column));
            }
        }
    }
    columns
}

/// The value of `key = "..."` on an attribute line, if the line has it.
fn attribute_value(line: &str, key: &str) -> Option<String> {
    let marker = format!("{key} = \"");
    let start = line.find(&marker)? + marker.len();
    let end = line[start..].find('"')? + start;
    Some(line[start..end].to_owned())
}

/// The name of the field a line of a model declares, when it declares one.
fn model_field(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("pub ")?;
    let (name, _) = rest.split_once(':')?;
    let name = name.trim();
    let mut chars = name.chars();
    let first = chars.next()?;
    if !first.is_ascii_lowercase() && first != '_' {
        return None;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_').then_some(name)
}

/// A field name as SeaORM names its column by default: in snake case.
fn snake_case(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (at, c) in name.char_indices() {
        if c.is_ascii_uppercase() {
            let previous = name[..at].chars().next_back();
            let next = name[at + 1..].chars().next();
            let boundary = previous.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
                || (previous.is_some_and(|p| p.is_ascii_uppercase())
                    && next.is_some_and(|n| n.is_ascii_lowercase()));
            if boundary {
                out.push('_');
            }
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// Every line of the ledger: `(table.column, kind, note)`.
fn ledger() -> Vec<(String, String, String)> {
    include_str!("sensitive-columns.txt")
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let [column, kind, note]: [&str; 3] = line
                .split('\t')
                .collect::<Vec<_>>()
                .try_into()
                .expect("ledger lines are '<table>.<column>\\t<kind>\\t<note>'");
            (column.trim().to_owned(), kind.trim().to_owned(), note.trim().to_owned())
        })
        .collect()
}

/// The sensitive-looking columns on disk that the ledger has no line for,
/// and the lines whose column is gone.
fn unaccounted() -> (Vec<String>, Vec<String>) {
    let sensitive: BTreeSet<String> = columns_on_disk()
        .into_iter()
        .filter(|(_, column)| looks_sensitive(column))
        .map(|(table, column)| format!("{table}.{column}"))
        .collect();
    let decided: BTreeSet<String> = ledger().into_iter().map(|(column, _, _)| column).collect();
    let missing = sensitive.difference(&decided).cloned().collect();
    let stale = decided.difference(&sensitive).cloned().collect();
    (missing, stale)
}

#[test]
fn every_sensitive_looking_column_has_a_line() {
    let (missing, _) = unaccounted();
    let mut message = String::new();
    for column in &missing {
        let _ = writeln!(
            message,
            "{column} looks sensitive by name and has no line in sensitive-columns.txt. Say \
             what becomes of it: encrypted, hashed, public, reference, or plain with the \
             exception written down (docs/engineering.md, Security)."
        );
    }
    assert!(missing.is_empty(), "{message}");
}

#[test]
fn every_line_names_a_column_that_exists() {
    let (_, stale) = unaccounted();
    let mut message = String::new();
    for column in &stale {
        let _ = writeln!(
            message,
            "{column} has a line in sensitive-columns.txt and is no column that looks sensitive. \
             Remove the line, or fix the name."
        );
    }
    assert!(stale.is_empty(), "{message}");
}

#[test]
fn every_line_says_what_becomes_of_the_column() {
    let mut message = String::new();
    for (column, kind, note) in ledger() {
        if !KINDS.contains(&kind.as_str()) {
            let _ = writeln!(message, "{column}: '{kind}' is not one of {KINDS:?}");
        }
        if kind == "plain" && note.is_empty() {
            let _ = writeln!(message, "{column} is plain: the exception must be written down.");
        }
    }
    assert!(message.is_empty(), "{message}");
}

#[test]
fn no_column_is_unconfirmed() {
    let mut message = String::new();
    for (column, kind, note) in ledger() {
        if kind == "unconfirmed" {
            let _ = writeln!(message, "{column} was not read yet: {note}");
        }
    }
    assert!(message.is_empty(), "the audit is not done:\n{message}");
}
