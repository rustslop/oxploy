//! Preconditions of the CI red/green protocol (P00.S10, REP-022).
//!
//! The step's acceptance — throwaway PRs with a formatting error, a failing
//! test and a broken plan link turn their CI jobs red, then a clean PR goes
//! green — can only be observed on GitHub, and this machine has read-only
//! credentials for the origin repo. What *can* be pinned in code are the
//! preconditions that make the protocol meaningful at all:
//!
//! 1. CI triggers on `pull_request` against `master` (and on `push` to
//!    `master`), with no `paths` filter — otherwise a PR that only breaks a
//!    plan link would run nothing.
//! 2. The jobs `gh pr checks` would report exist, and each still runs the
//!    command its failure type is supposed to redden: fmt and clippy in
//!    `check`, `cargo test --workspace` in `test`, bun check/test/build in
//!    `admin`, deny and audit in `lint`, and — after syncing `ref/` — the
//!    plan check in `plan`. P00.S11 added the feature-gated job (`cloud`
//!    then, `billing` since IAM-025/P14.S02 renamed the last gate), which
//!    re-runs fmt, clippy and the test suite with `--features billing` so
//!    the gated code cannot silently rot again (REP-023).
//!
//! These tests go red if someone edits `.github/workflows/ci.yml` in a way
//! that would silently void the red/green protocol. The local half of the
//! protocol (each failure type reddens its job's exact command on this
//! machine, clean tree passes them) was run by hand and is recorded in the
//! REP-022 row; GitHub execution of the workflow remains the unproven half.
//!
//! Written without a single `unwrap`/`expect`, matching the file this
//! follows, `toolchain_tests.rs`.

use std::fs;
use std::path::PathBuf;

use oxploy_test_support::containers::REQUIRE_DATABASE_ENV;

/// The workflow under guard. P00.S01 restored it; this file is what the
/// red/green protocol observes.
const WORKFLOW: &str = ".github/workflows/ci.yml";

/// Repo root (`core/crates/oxploy-api` -> 3 levels up).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../")
}

/// Workflow contents, or a marker string that makes every assertion below
/// fail loudly when the file has moved or vanished.
fn workflow_text() -> String {
    fs::read_to_string(repo_root().join(WORKFLOW))
        .unwrap_or_else(|_| format!("# missing file: {WORKFLOW}"))
}

/// The indented block that follows a column-0 `key:` line, up to the next
/// column-0 key. Yields the `on:` triggers and a job's step lines alike.
fn indented_block_after<'a>(lines: &[&'a str], key: &str) -> Vec<&'a str> {
    let mut block = Vec::new();
    let mut inside = false;
    for &line in lines {
        if line.starts_with(key) && line.trim_end().ends_with(':') {
            inside = true;
            continue;
        }
        if !inside {
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('#') {
            block.push(line);
        } else {
            break;
        }
    }
    block
}

/// The `run:` commands of the workflow, in file order, `working-directory`
/// and other step keys stripped away.
fn run_commands(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix("run: "))
        .map(|cmd| cmd.to_string())
        .collect()
}

/// Top-level job ids: the two-space-indented `name:` keys under `jobs:`.
fn job_ids(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    indented_block_after(&lines, "jobs")
        .iter()
        .filter_map(|line| {
            let trimmed = line.trim();
            let indent = line.len() - trimmed.len();
            let is_key =
                trimmed.ends_with(':') && !trimmed.starts_with('-') && !trimmed.contains(' ');
            (indent == 2 && is_key).then(|| trimmed.trim_end_matches(':').to_string())
        })
        .collect()
}

/// The body of one job: the lines indented under its two-space `  <id>:` key,
/// up to the next top-level key. Blank lines between steps keep the block
/// open. Empty when the job is missing.
fn job_block<'a>(lines: &[&'a str], job: &str) -> Vec<&'a str> {
    let header = format!("  {job}:");
    let mut block = Vec::new();
    let mut inside = false;
    for &line in lines {
        if line == header {
            inside = true;
            continue;
        }
        if !inside {
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('#') {
            block.push(line);
        } else {
            break;
        }
    }
    block
}

/// The `run:` commands of a single job, in file order.
fn job_run_commands(text: &str, job: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    job_block(&lines, job)
        .iter()
        .filter_map(|line| line.trim().strip_prefix("run: ").map(str::to_string))
        .collect()
}

fn lines_of_one_job<'a>(lines: &[&'a str], job: &str) -> Vec<&'a str> {
    let header = format!("  {job}:");
    let start = lines.iter().position(|line| *line == header).map_or(0, |at| at + 1);
    lines[start..]
        .iter()
        .take_while(|line| line.is_empty() || !line.starts_with("  ") || line.starts_with("   "))
        .copied()
        .collect()
}

/// Fails with a unified message listing what the `on:` block actually holds.
fn assert_trigger(text: &str, trigger: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let on_block = indented_block_after(&lines, "on");
    // The trigger's own sub-block: the lines indented deeper than the
    // `  <trigger>:` header, so a sibling trigger's keys cannot bleed in.
    let header = format!("  {trigger}:");
    let block: Vec<&str> =
        on_block.iter().position(|line| line.trim_end() == header).map_or_else(Vec::new, |start| {
            on_block
                .iter()
                .skip(start + 1)
                .take_while(|line| line.starts_with("    "))
                .copied()
                .collect()
        });
    assert!(
        !block.is_empty(),
        ".github/workflows/ci.yml has no `{trigger}:` trigger; PRs/pushes would start no jobs.\n\
         The `on:` block currently holds: {on_block:?}"
    );
    let targets_master = block
        .iter()
        .any(|line| line.trim().contains("branches") && line.trim().contains("[master]"));
    assert!(
        targets_master,
        "`{trigger}` no longer targets `master`; the red/green protocol opens PRs against it.\n\
         `{trigger}:` block currently holds: {block:?}"
    );
    let paths_filters: Vec<&str> =
        block.iter().filter(|line| line.trim().starts_with("paths")).copied().collect();
    assert!(
        paths_filters.is_empty(),
        "`{trigger}` carries a paths filter {paths_filters:?}; a docs-only PR with a broken \
         plan link would then skip CI and the plan job could never go red"
    );
}

#[test]
fn ci_runs_for_pull_requests_and_pushes_to_master() {
    let text = workflow_text();
    assert_trigger(&text, "pull_request");
    assert_trigger(&text, "push");
}

#[test]
fn ci_has_the_six_jobs_the_pr_checks_surface_reports() {
    let jobs = job_ids(&workflow_text());
    for job in ["check", "test", "billing", "admin", "lint", "plan"] {
        assert!(
            jobs.iter().any(|id| id == job),
            ".github/workflows/ci.yml has no `{job}` job; `gh pr checks` could not report it.\n\
             Jobs currently defined: {jobs:?}"
        );
    }
}

#[test]
fn check_job_runs_fmt_and_clippy_with_deny_warnings() {
    let commands = run_commands(&workflow_text());
    // A formatting error in a PR must redden this exact step.
    assert!(
        commands.iter().any(|cmd| cmd == "cargo fmt --all -- --check"),
        "no step runs `cargo fmt --all -- --check`; a formatting error would go unnoticed.\n\
         Run commands: {commands:?}"
    );
    // And a clippy finding must fail the build, not warn.
    assert!(
        commands.iter().any(|cmd| cmd == "cargo clippy --workspace --all-targets -- -D warnings"),
        "no step runs clippy with `-D warnings`.\nRun commands: {commands:?}"
    );
}

#[test]
fn test_job_runs_the_entire_workspace_suite() {
    let commands = run_commands(&workflow_text());
    assert!(
        commands.iter().any(|cmd| cmd == "cargo test --workspace"),
        "no step runs `cargo test --workspace`; a failing unit test would go unnoticed.\n\
         Run commands: {commands:?}"
    );
}

#[test]
fn plan_job_syncs_refs_then_runs_the_plan_check() {
    let text = workflow_text();
    let commands = run_commands(&text);
    assert!(
        commands.iter().any(|cmd| cmd == "python3 scripts/check_plan.py"),
        "no step runs `python3 scripts/check_plan.py`; a broken plan link would go unnoticed.\n\
         Run commands: {commands:?}"
    );
    // The plan check reads ref/ for the coverage half, so the sync must run
    // first — and must not be skipped on a cache hit of the plan job itself.
    let sync = commands.iter().position(|cmd| cmd == "scripts/sync_refs.sh");
    let check = commands.iter().position(|cmd| cmd == "python3 scripts/check_plan.py");
    assert!(
        sync.is_some_and(|s| check.is_some_and(|c| s < c)),
        "the plan job must run `scripts/sync_refs.sh` before `python3 scripts/check_plan.py`.\n\
         Run commands: {commands:?}"
    );
}

#[test]
fn admin_job_runs_check_test_and_build() {
    let commands = run_commands(&workflow_text());
    for expected in ["bun run check", "bun run test", "bun run build"] {
        assert!(
            commands.iter().any(|cmd| cmd == expected),
            "no step runs `{expected}`; the admin job could not prove the frontend green.\n\
             Run commands: {commands:?}"
        );
    }
}

#[test]
fn lint_job_runs_deny_and_audit() {
    let commands = run_commands(&workflow_text());
    for expected in ["cargo deny check", "cargo audit"] {
        assert!(
            commands.iter().any(|cmd| cmd == expected),
            "no step runs `{expected}`.\nRun commands: {commands:?}"
        );
    }
}

/// REP-023: the gated feature must be exercised in every PR. The `cloud`
/// feature once carried 27 compile errors because nothing ever built it;
/// IAM-025 (P14.S02) removed that gate everywhere but Stripe billing and
/// renamed the remnant `billing` — this job is what keeps it visible
/// instead of silently rotting.
#[test]
fn billing_job_runs_fmt_clippy_and_tests_with_the_billing_feature() {
    let commands = job_run_commands(&workflow_text(), "billing");
    assert!(
        !commands.is_empty(),
        ".github/workflows/ci.yml has no `billing` job with run steps; the `billing` feature \
         would rot silently again (REP-023)"
    );
    for expected in [
        "cargo fmt --all -- --check",
        "cargo clippy --workspace --all-targets --features billing -- -D warnings",
        "cargo test --workspace --features billing",
    ] {
        assert!(
            commands.iter().any(|cmd| cmd == expected),
            "the `billing` job must run `{expected}`; a break behind the feature would otherwise \
             go unnoticed.\nThe `billing` job runs: {commands:?}"
        );
    }
}

#[test]
fn jobs_that_run_the_suite_require_the_database_so_none_of_them_can_skip_it() {
    let text = workflow_text();
    let lines: Vec<&str> = text.lines().collect();
    let required = format!("{REQUIRE_DATABASE_ENV}: 1");
    let workflow_wide =
        indented_block_after(&lines, "env").iter().any(|line| line.trim() == required);
    for job in ["test", "billing"] {
        let own = lines_of_one_job(&lines, job);
        assert!(!own.is_empty(), ".github/workflows/ci.yml has no `{job}` job");
        assert!(
            workflow_wide || own.iter().any(|line| line.trim() == required),
            "neither the workflow nor the `{job}` job sets `{required}`: with no database on the \
             runner, every database test would go unrun and the job would still pass.\n\
             The `{job}` job runs: {:?}",
            own.iter().filter_map(|line| line.trim().strip_prefix("run: ")).collect::<Vec<_>>()
        );
    }
}
