//! Salvage-review guard (P00.S07, REP-007).
//!
//! Decision D-01 keeps `master` and sends the four commits on
//! `implementation` through a reviewed salvage list. A list is only a list
//! when nothing can fall off it, and the first review showed how that goes
//! wrong: it decided the 17 rows it had been handed and did not notice that
//! the branch had changed 440 files, so about nine tenths of what the branch
//! added was never looked at. This guard pins the three properties that made
//! the second review complete:
//!
//! 1. Every row of the P00.S07 table carries a recorded decision: take,
//!    rewrite, drop, or a split of those. "Evaluate", "compare" and
//!    "deferred" are first guesses, not decisions.
//! 2. Every path the branch changed is inventoried in
//!    `salvage-implementation-files.txt` under a row that has a decision.
//!    CI has no `implementation` ref to diff against (the workflow checks
//!    out one commit), so the test checks the inventory against the table
//!    and leaves the branch itself to whoever still has a clone; the ledger
//!    header carries the command that regenerates it.
//! 3. A row that hands work to a later step names that step, and the step's
//!    Do text points back at P00.S07. Without this a "take" lives only in a
//!    table under P00, which nobody re-reads while implementing P12, and it
//!    is lost the day the branch is deleted.
//!
//! Written without `unwrap`, `expect` or a lint allowance, matching
//! `plan_evidence_tests.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

const SALVAGE_PLAN: &str = "docs/plans/00-repo-reset.md";
const INVENTORY: &str = "core/crates/oxploy-api/tests/salvage-implementation-files.txt";
const SALVAGE_STEP: &str = "P00.S07";
const TABLE_HEADER: &str = "| Key | Item on `implementation` |";
const STEP_ID_LEN: usize = 7;

/// Files in `git diff --name-only 185ae6d origin/implementation` at the
/// reviewed tip `f57aaa0`. The count is pinned so the inventory cannot shrink
/// quietly; a different branch tip is a new review, not an edit.
const INVENTORY_FILES: usize = 440;
/// Far below the reviewed table's size and far above zero, so a parser that
/// stops reading rows cannot pass as an empty problem.
const MINIMUM_ROWS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decision {
    /// Names work for a later step (take, rewrite, split) or took it now.
    HandOff,
    /// Drops the whole row.
    Drop,
    /// Anything else: still a first guess.
    None,
}

#[derive(Debug)]
struct SalvageRow {
    key: String,
    line: usize,
    decision_cell: String,
    decision: Decision,
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../")
}

/// Contents, or a marker line that makes the assertions below fail loudly
/// when a required repo file has moved or vanished.
fn read_repo_file(relative: &str) -> String {
    fs::read_to_string(repo_root().join(relative))
        .unwrap_or_else(|_| format!("# missing file: {relative}"))
}

/// The trimmed cells of one markdown table line, without the edge pipes.
fn cells(line: &str) -> Vec<String> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let mut split: Vec<String> = inner.split('|').map(str::trim).map(str::to_owned).collect();
    if split.last().is_some_and(String::is_empty) {
        split.pop();
    }
    split
}

fn decision_of(cell: &str) -> Decision {
    const HAND_OFF_MARKERS: [&str; 4] = ["**Take", "**Rewrite", "**Split", "**Taken"];
    if HAND_OFF_MARKERS.iter().any(|marker| cell.contains(marker)) {
        Decision::HandOff
    } else if cell.starts_with("**Drop") {
        Decision::Drop
    } else {
        Decision::None
    }
}

/// `true` when `bytes[i..i + 7]` is a whole `Pnn.Snn` step id.
fn is_step_id(bytes: &[u8], i: usize) -> bool {
    let Some(window) = bytes.get(i..i + STEP_ID_LEN) else {
        return false;
    };
    let glued_to_word = i > 0 && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
    let digits = |range: std::ops::Range<usize>| window[range].iter().all(u8::is_ascii_digit);
    !glued_to_word
        && window[0] == b'P'
        && digits(1..3)
        && window[3] == b'.'
        && window[4] == b'S'
        && digits(5..7)
}

/// Every distinct `Pnn.Snn` step id in `text`, in order of appearance.
fn step_ids(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut found: Vec<String> = Vec::new();
    for i in 0..bytes.len() {
        if !is_step_id(bytes, i) {
            continue;
        }
        let id = String::from_utf8_lossy(&bytes[i..i + STEP_ID_LEN]).to_string();
        if !found.contains(&id) {
            found.push(id);
        }
    }
    found
}

/// `(line number, cells)` of every data row of the salvage table, in file
/// order. Empty when the keyed table is not where this guard expects it.
fn salvage_table(plan: &str) -> Vec<(usize, Vec<String>)> {
    let lines: Vec<&str> = plan.lines().collect();
    let Some(header) = lines.iter().position(|line| line.starts_with(TABLE_HEADER)) else {
        return Vec::new();
    };
    if !lines.get(header + 1).copied().unwrap_or_default().starts_with("|---") {
        return Vec::new();
    }
    let mut table = Vec::new();
    for (offset, line) in lines.iter().enumerate().skip(header + 2) {
        if !line.starts_with('|') {
            break;
        }
        table.push((offset + 1, cells(line)));
    }
    table
}

/// The salvage rows, or the reason the table cannot be read as one.
fn salvage_rows(plan: &str) -> Result<Vec<SalvageRow>, String> {
    let table = salvage_table(plan);
    if table.is_empty() {
        return Err(format!("{SALVAGE_PLAN} has no table starting `{TABLE_HEADER}`"));
    }
    let mut rows = Vec::new();
    for (line, cells) in table {
        if cells.len() != 6 {
            return Err(format!(
                "{SALVAGE_PLAN}:{line}: a salvage row needs 6 cells (Key, Item, Lines, Used by, First guess, Decision), found {}",
                cells.len()
            ));
        }
        let decision_cell = cells[5].clone();
        rows.push(SalvageRow {
            key: cells[0].trim_matches('`').to_owned(),
            line,
            decision: decision_of(&decision_cell),
            decision_cell,
        });
    }
    Ok(rows)
}

/// Step id -> `Do` text, for every step under `docs/plans`.
fn step_do_text() -> BTreeMap<String, String> {
    let mut steps = BTreeMap::new();
    let Ok(entries) = fs::read_dir(repo_root().join("docs/plans")) else {
        return steps;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    files.sort();
    for path in files {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let mut current: Option<String> = None;
        for line in text.lines() {
            if let Some(title) = line.strip_prefix("### ") {
                current = if is_step_id(title.as_bytes(), 0) {
                    let id = title[..STEP_ID_LEN].to_owned();
                    steps.entry(id.clone()).or_default();
                    Some(id)
                } else {
                    None
                };
            } else if line.starts_with("## ") {
                current = None;
            }
            if let Some(do_text) = line.strip_prefix("- **Do:** ")
                && let Some(id) = &current
            {
                steps.insert(id.clone(), do_text.to_owned());
            }
        }
    }
    steps
}

impl SalvageRow {
    /// The steps this row hands work to: every step id in its decision
    /// except the salvage step's own.
    fn owning_steps(&self) -> Vec<String> {
        step_ids(&self.decision_cell).into_iter().filter(|step| step != SALVAGE_STEP).collect()
    }
}

/// Offenders, or the reason the table cannot be read.
fn undecided_rows(plan: &str) -> Result<Vec<String>, String> {
    Ok(salvage_rows(plan)?
        .iter()
        .filter(|row| row.decision == Decision::None)
        .map(|row| {
            format!("{SALVAGE_PLAN}:{} `{}` is still: {}", row.line, row.key, row.decision_cell)
        })
        .collect())
}

/// `(path, row key)` for every inventory line, or the first malformed one.
fn inventory() -> Result<Vec<(String, String)>, String> {
    let mut entries = Vec::new();
    for (index, line) in read_repo_file(INVENTORY).lines().enumerate() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let Some((path, key)) = line.split_once('\t') else {
            return Err(format!("{INVENTORY}:{} is not `<path>\\t<row key>`: {line}", index + 1));
        };
        if path.is_empty() || key.is_empty() || key.contains(char::is_whitespace) {
            return Err(format!("{INVENTORY}:{} has an empty path or key: {line}", index + 1));
        }
        entries.push((path.to_owned(), key.to_owned()));
    }
    Ok(entries)
}

/// Offenders among the inventory lines, or the reason neither file can be read.
fn orphaned_inventory(plan: &str) -> Result<Vec<String>, String> {
    let rows = salvage_rows(plan)?;
    let inventory = inventory()?;
    let decided: BTreeSet<&str> = rows
        .iter()
        .filter(|row| row.decision != Decision::None)
        .map(|row| row.key.as_str())
        .collect();
    let mut offenders = Vec::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for (path, key) in &inventory {
        if !decided.contains(key.as_str()) {
            offenders.push(format!(
                "{INVENTORY}: `{path}` is filed under `{key}`, which is no decided row"
            ));
        }
        if !seen.insert(path) {
            offenders.push(format!("{INVENTORY}: `{path}` is listed twice"));
        }
    }
    for row in &rows {
        if !inventory.iter().any(|(_, key)| *key == row.key) {
            offenders.push(format!(
                "{SALVAGE_PLAN}:{} `{}` has no file in {INVENTORY}",
                row.line, row.key
            ));
        }
    }
    Ok(offenders)
}

/// Offenders among the rows that hand work to a later step.
fn dangling_hand_offs(plan: &str) -> Result<Vec<String>, String> {
    let rows = salvage_rows(plan)?;
    let steps = step_do_text();
    let mut offenders = Vec::new();
    for row in rows.iter().filter(|row| row.decision == Decision::HandOff) {
        let owners = row.owning_steps();
        if owners.is_empty() && !row.decision_cell.contains("**Taken") {
            offenders.push(format!(
                "{SALVAGE_PLAN}:{} `{}` hands work on but names no step",
                row.line, row.key
            ));
        }
        for step in owners {
            match steps.get(&step) {
                None => offenders.push(format!(
                    "{SALVAGE_PLAN}:{} `{}` hands off to {step}, which is not a step in docs/plans",
                    row.line, row.key
                )),
                Some(do_text) if !do_text.contains(SALVAGE_STEP) => offenders.push(format!(
                    "{SALVAGE_PLAN}:{} `{}` hands off to {step}, whose Do text does not point back at {SALVAGE_STEP}",
                    row.line, row.key
                )),
                Some(_) => {}
            }
        }
    }
    Ok(offenders)
}

fn report(result: &Result<Vec<String>, String>) -> String {
    match result {
        Ok(offenders) => offenders.join("\n  "),
        Err(reason) => reason.clone(),
    }
}

#[test]
fn every_salvage_row_has_a_recorded_decision() {
    let result = undecided_rows(&read_repo_file(SALVAGE_PLAN));
    assert!(
        result.as_ref().is_ok_and(Vec::is_empty),
        "P00.S07 salvage rows carry no recorded decision (take, rewrite, drop, or a split of \
         those — an evaluation or a deferral is still a first guess):\n  {}",
        report(&result)
    );
}

#[test]
fn every_file_on_implementation_is_under_a_decided_row() {
    let result = orphaned_inventory(&read_repo_file(SALVAGE_PLAN));
    assert!(
        result.as_ref().is_ok_and(Vec::is_empty),
        "the implementation inventory and the P00.S07 table disagree (a file filed under an \
         undecided or missing row, a row with no file, or a malformed ledger line):\n  {}",
        report(&result)
    );
}

#[test]
fn every_salvage_hand_off_names_a_step_that_points_back() {
    let result = dangling_hand_offs(&read_repo_file(SALVAGE_PLAN));
    assert!(
        result.as_ref().is_ok_and(Vec::is_empty),
        "a P00.S07 row hands work to a step that does not exist or whose Do text never mentions \
         P00.S07 (the take would be lost when the branch is deleted):\n  {}",
        report(&result)
    );
}

/// The three checks above pass vacuously on a table or ledger that is not
/// read at all, so this one pins that both are there and of the reviewed size.
#[test]
fn the_guard_read_the_whole_table_and_inventory() {
    let plan = read_repo_file(SALVAGE_PLAN);
    let rows = salvage_rows(&plan).unwrap_or_default();
    let inventory = inventory().unwrap_or_default();
    let hand_offs = rows.iter().filter(|row| row.decision == Decision::HandOff).count();
    let drops = rows.iter().filter(|row| row.decision == Decision::Drop).count();
    let keys: BTreeSet<&str> = rows.iter().map(|row| row.key.as_str()).collect();
    assert!(
        rows.len() >= MINIMUM_ROWS && keys.len() == rows.len(),
        "read {} salvage rows ({} distinct keys) from {SALVAGE_PLAN}; expected at least {MINIMUM_ROWS} with \
         distinct keys, so the table moved or the parser lost it",
        rows.len(),
        keys.len()
    );
    assert!(
        hand_offs >= 10 && drops >= 10,
        "read {hand_offs} hand-off rows and {drops} drop rows; both kinds were reviewed in numbers, so \
         the decision parser lost one of them"
    );
    assert!(
        inventory.len() == INVENTORY_FILES,
        "the inventory lists {} files; the reviewed diff (`git diff --name-only 185ae6d \
         origin/implementation` at f57aaa0) changed {INVENTORY_FILES}",
        inventory.len()
    );
}
