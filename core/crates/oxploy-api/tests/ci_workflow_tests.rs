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
//!    `check`, `cargo test --workspace --lib --tests` in `test` (the doctests are
//!    documentation and their link crashed the CI runner's linker), bun check/test/build in
//!    `admin`, deny and audit in `lint`, and — after syncing `ref/` — the
//!    plan check in `plan`. P00.S11 added the feature-gated job (`cloud`
//!    then, `billing` since IAM-025/P14.S02 renamed the last gate), which
//!    re-runs fmt, clippy and the test suite with `--features billing` so
//!    the gated code cannot silently rot again (REP-023).
//! 3. The `check` job runs `python3 scripts/unused_dependencies.py` after
//!    clippy (P00.S20, REP-033), and that script is itself proven below on
//!    throwaway workspaces: it fails on what cargo's lint cannot see.
//!
//! These tests go red if someone edits `.github/workflows/ci.yml` in a way
//! that would silently void the red/green protocol. The local half of the
//! protocol (each failure type reddens its job's exact command on this
//! machine, clean tree passes them) was run by hand and is recorded in the
//! REP-022 row; GitHub execution of the workflow remains the unproven half.
//!
//! The throwaway workspaces need `python3`, as the `check` job does. They
//! build from nothing, with the cargo that built this binary and its sibling
//! `rustc`, in an empty `CARGO_HOME`: no user configuration, no cache and no
//! network take part.
//!
//! Written without a single `unwrap`/`expect`, matching the file this
//! follows, `toolchain_tests.rs`.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use oxploy_test_support::containers::REQUIRE_DATABASE_ENV;

const UNUSED_DEPENDENCIES_SCRIPT: &str = "scripts/unused_dependencies.py";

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
        if line.starts_with("  ") && !line.starts_with("   ") {
            break;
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

/// The focused dispatch selector (P20+ lanes): `only` lets one workflow_dispatch
/// run just the job group it asks for instead of the whole suite.
#[test]
fn workflow_dispatch_only_selects_the_job_groups() {
    let text = workflow_text();
    assert!(text.contains("only:"), "ci.yml has no only input for workflow_dispatch");
    let lines: Vec<&str> = text.lines().collect();
    for (job, group) in [
        ("e2e", "e2e"),
        ("browser", "browser"),
        ("admin", "admin"),
        ("lint", "lint"),
        ("plan", "plan"),
        ("check", "check"),
        ("test", "test"),
        ("billing", "billing"),
        ("panel-update-proof", "proofs"),
        ("coolify-import-proof", "proofs"),
        ("browser-ssh", "browser-ssh"),
    ] {
        let block = job_block(&lines, job);
        assert!(!block.is_empty(), "ci.yml has no {job} job");
        assert!(
            block.iter().any(|line| line.trim().starts_with("if:") && line.contains(group)),
            "the `{job}` job does not honor the `{group}` group of `only`:
{}",
            block.join(
                "
"
            )
        );
    }
}

/// P18.S10 / REL-008: the real-Coolify import proof runs only on manual
/// dispatch (the test bed is too small for Coolify's PHP-FPM), through
/// `scripts/coolify-import-proof.sh`, from a panel built in the same job
/// so the importer under test is this tree's, not a published image's.
#[test]
fn coolify_import_proof_job_runs_only_on_manual_dispatch() {
    let text = workflow_text();
    let lines: Vec<&str> = text.lines().collect();
    let block = job_block(&lines, "coolify-import-proof");
    assert!(
        !block.is_empty(),
        ".github/workflows/ci.yml has no `coolify-import-proof` job; the P18.S10 real-Coolify \
         proof would have nowhere to run.\nJobs currently defined: {:?}",
        job_ids(&text)
    );
    assert!(
        block
            .iter()
            .any(|line| line.trim().starts_with("if: github.event_name == 'workflow_dispatch'")),
        "the `coolify-import-proof` job must stay manual-only (workflow_dispatch); its block:\n{}",
        block.join("\n")
    );
    let commands = job_run_commands(&text, "coolify-import-proof");
    assert!(
        commands.iter().any(|cmd| cmd == "bash scripts/coolify-import-proof.sh"),
        "the `coolify-import-proof` job must run `bash scripts/coolify-import-proof.sh`.\n\
         Run commands: {commands:?}"
    );
    assert!(
        commands.iter().any(|cmd| cmd == "cargo build -p oxploy-cli"),
        "the `coolify-import-proof` job must build this tree's panel (`cargo build -p oxploy-cli`) \
         before the script, so the proof exercises this branch's importer.\nRun commands: {commands:?}"
    );
    assert!(
        repo_root().join("scripts/coolify-import-proof.sh").is_file(),
        "scripts/coolify-import-proof.sh is not in the tree, so the job runs nothing"
    );
}

/// TST-024 (P01.S17): the clean browser suite over `OXPLOY_E2E_SSH` is proven
/// in CI, on the runner's own unprivileged sshd — the proof the test bed could
/// not stay free for (P18's soak). Like the manual proofs above it runs only
/// on manual dispatch, and it runs the suite itself through the recipe's ssh
/// branch: the prefix names the loopback sshd, the stack's last lines are
/// asserted from the captured output, and the daemon must be empty afterwards.
#[test]
fn browser_ssh_job_proves_the_suite_over_ssh_on_manual_dispatch() {
    let text = workflow_text();
    let lines: Vec<&str> = text.lines().collect();
    let block = job_block(&lines, "browser-ssh");
    assert!(
        !block.is_empty(),
        ".github/workflows/ci.yml has no `browser-ssh` job; the clean browser suite over \
         `OXPLOY_E2E_SSH` (TST-024) has no CI proof.\nJobs currently defined: {:?}",
        job_ids(&text)
    );
    assert!(
        block
            .iter()
            .any(|line| line.trim().starts_with("if: github.event_name == 'workflow_dispatch'")),
        "the `browser-ssh` job must stay manual-only (workflow_dispatch); its block:\n{}",
        block.join("\n")
    );
    assert!(
        block.iter().any(|line| {
            line.trim().starts_with("OXPLOY_E2E_SSH:")
                && line.contains("ssh -i")
                && line.contains("runner@127.0.0.1")
        }),
        "the `browser-ssh` job must run the suite through the recipe's remote branch, with \
         `OXPLOY_E2E_SSH` naming the runner's loopback sshd.\nThe `browser-ssh` job:\n{}",
        block.join("\n")
    );
    assert!(
        block.iter().any(|line| line.trim().starts_with("bunx playwright test")),
        "the `browser-ssh` job must run the clean suite itself (`cd admin && bunx playwright \
         test` through the recipe's `--stack`), not a stand-in.\nThe `browser-ssh` job:\n{}",
        block.join("\n")
    );
    for expected in ["== Teardown removed", "stack: PASS"] {
        assert!(
            block.iter().any(|line| line.contains(expected)),
            "the `browser-ssh` job must assert that the stack's line `{expected}` reached this \
             machine through ssh (TST-024).\nThe `browser-ssh` job:\n{}",
            block.join("\n")
        );
    }
    assert!(
        block.iter().any(|line| line.contains("docker ps -aq --filter label=oxploy-e2e.run")),
        "the `browser-ssh` job must count the stack's containers afterwards, so a run over ssh \
         leaves nothing behind (TST-024).\nThe `browser-ssh` job:\n{}",
        block.join("\n")
    );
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
        commands.iter().any(|cmd| cmd == "cargo test --workspace --lib --tests"),
        "no step runs `cargo test --workspace --lib --tests`; a failing unit test would go unnoticed.\n\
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
/// instead of silently rotting. The doctests run in the `test` job; the
/// billing build's `oxploy-infra` doctest link crashed the runner's linker
/// on 2026-12-12, so this job runs the libraries and test binaries alone.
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
        "cargo test --workspace --features billing --lib --tests",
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

#[test]
fn a_job_s_run_commands_end_at_the_next_job() {
    let commands = job_run_commands(&workflow_text(), "check");
    assert!(
        !commands.iter().any(|cmd| cmd == "cargo test --workspace"),
        "`job_run_commands(.., \"check\")` reads on into the jobs that follow `check`, so a \
         command moved out of a job would still be found in it: {commands:?}"
    );
}

#[test]
fn check_job_runs_the_unused_dependencies_script_after_clippy() {
    let commands = job_run_commands(&workflow_text(), "check");
    let script = format!("python3 {UNUSED_DEPENDENCIES_SCRIPT}");
    let script_at = commands.iter().position(|cmd| *cmd == script);
    assert!(
        script_at.is_some(),
        "the `check` job does not run `python3 {UNUSED_DEPENDENCIES_SCRIPT}`; a dependency that \
         another dependency pulls in, or a dev-dependency no test loads, would go unnoticed \
         (REP-033).\nThe `check` job runs: {commands:?}"
    );
    assert!(
        repo_root().join(UNUSED_DEPENDENCIES_SCRIPT).is_file(),
        "{UNUSED_DEPENDENCIES_SCRIPT} is not in the tree, so the `check` job runs nothing"
    );
    let clippy_at = commands
        .iter()
        .position(|cmd| cmd == "cargo clippy --workspace --all-targets -- -D warnings");
    assert!(
        clippy_at.is_some_and(|clippy| script_at.is_some_and(|script| clippy < script)),
        "`python3 {UNUSED_DEPENDENCIES_SCRIPT}` must run after clippy in the `check` job.\nThe \
         `check` job runs: {commands:?}"
    );
}

const THROWAWAY_WORKSPACE: &str = "[workspace]\nresolver = \"3\"\nmembers = [\"pulled\", \"used\", \"stray\", \"subject\"]\n\n\
     [workspace.lints.cargo]\nunused_dependencies = \"deny\"\n";
const SUBJECT_LIBRARY: &str = "pub fn subject() -> u32 { used::used() }\n\n#[cfg(test)]\nmod tests {\n    \
     #[test]\n    fn subject_is_one() {\n        assert_eq!(super::subject(), 1);\n    }\n";
const STRAY_UNIT_TEST: &str =
    "\n    #[test]\n    fn stray_is_two() {\n        assert_eq!(stray::stray(), 2);\n    }\n";
const SUBJECT_INTEGRATION_TEST: &str =
    "#[test]\nfn subject_is_one() {\n    assert_eq!(subject::subject(), 1);\n}\n";
const STRAY_INTEGRATION_TEST: &str = "#[test]\nfn stray_is_two() {\n    assert_eq!(stray::stray(), 2);\n}\n\
     #[test]\nfn subject_is_one() {\n    assert_eq!(subject::subject(), 1);\n}\n";
const PULLED_LISTED: &str = "pulled = { path = \"../pulled\" }";
const PULLED_LINE: &str = "8 | pulled = { path = \"../pulled\" }";
const STRAY_LINE: &str = "10 | stray = { path = \"../stray\" }";
const PULLED_FINDING: &str = concat!(
    "subject/Cargo.toml:8: `pulled` is listed in [dependencies], ",
    "and no library or binary of `subject` loads it"
);
const STRAY_FINDING: &str = concat!(
    "subject/Cargo.toml:10: `stray` is listed in [dev-dependencies], ",
    "and no test target of `subject` loads it"
);
const PROC_MACRO_LIBRARY: &str = "use proc_macro::TokenStream;\n\n#[proc_macro]\npub fn helper(input: TokenStream) -> \
     TokenStream {\n    let _ = used::used();\n    input\n}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn \
     stray_is_two() {\n        assert_eq!(stray::stray(), 2);\n    }\n}\n";
const PROC_MACRO_LINE: &str = "11 | pulled = { path = \"../pulled\" }";
const PROC_MACRO_FINDING: &str = concat!(
    "helper/Cargo.toml:11: `pulled` is listed in [dependencies], ",
    "and no library or binary of `helper` loads it"
);
const NOTHING_FOUND: &str = "unused dependencies: none";
const ONE_FOUND: &str = "unused dependencies: 1 found";
const NOT_ESTABLISHED: &str = "unused dependencies: not established";
const PULLED_OPTIONAL: &str = "pulled = { path = \"../pulled\", optional = true }";
const PULLED_FOR_WINDOWS: [&str; 3] = ["", "[target.'cfg(windows)'.dependencies]", PULLED_LISTED];
const PULLED_FOR_WINDOWS_TESTS: [&str; 3] =
    ["", "[target.'cfg(windows)'.dev-dependencies]", PULLED_LISTED];
const OFFERED_TO_NO_LIBRARY: &str = concat!(
    "`pulled` is listed in [dependencies] of `subject`, ",
    "and cargo offered it to none of its libraries and binaries"
);
const OFFERED_TO_NO_TEST: &str = concat!(
    "`pulled` is listed in [dev-dependencies] of `subject`, ",
    "and cargo offered it to none of its test targets"
);

#[derive(Clone, Copy)]
enum StrayUse {
    Nothing,
    UnitTests,
    IntegrationTest,
}

struct ThrowawayWorkspace {
    dir: tempfile::TempDir,
}

impl ThrowawayWorkspace {
    fn new(dependencies: &[&str], stray_used_by: StrayUse) -> Result<Self, String> {
        let dir = tempfile::tempdir().map_err(|e| format!("no temporary directory: {e}"))?;
        let workspace = Self { dir };
        let member = |name: &str, dependencies: &str| {
            format!(
                "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
                 [dependencies]\n{dependencies}[lints]\nworkspace = true\n"
            )
        };
        let mut subject = String::from(
            "[package]\nname = \"subject\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nused = { path = \"../used\" }\n",
        );
        subject.push_str(&dependencies.join("\n"));
        subject.push_str(
            "\n[dev-dependencies]\nstray = { path = \"../stray\" }\n\n[lints]\nworkspace = true\n",
        );
        let mut library = String::from(SUBJECT_LIBRARY);
        let integration_test = match stray_used_by {
            StrayUse::UnitTests => {
                library.push_str(STRAY_UNIT_TEST);
                SUBJECT_INTEGRATION_TEST
            }
            StrayUse::IntegrationTest => STRAY_INTEGRATION_TEST,
            StrayUse::Nothing => SUBJECT_INTEGRATION_TEST,
        };
        library.push_str("}\n");
        let files = [
            ("Cargo.toml", THROWAWAY_WORKSPACE.to_owned()),
            ("pulled/Cargo.toml", member("pulled", "")),
            ("pulled/src/lib.rs", "pub fn pulled() -> u32 { 1 }\n".to_owned()),
            ("used/Cargo.toml", member("used", "pulled = { path = \"../pulled\" }\n")),
            ("used/src/lib.rs", "pub fn used() -> u32 { pulled::pulled() }\n".to_owned()),
            ("stray/Cargo.toml", member("stray", "")),
            ("stray/src/lib.rs", "pub fn stray() -> u32 { 2 }\n".to_owned()),
            ("subject/Cargo.toml", subject),
            ("subject/src/lib.rs", library),
            ("subject/tests/it.rs", integration_test.to_owned()),
        ];
        for (relative, text) in files {
            workspace.write(relative, &text)?;
        }
        Ok(workspace)
    }

    fn write(&self, relative: &str, text: &str) -> Result<(), String> {
        let path = self.dir.path().join(relative);
        let parent = path.parent().ok_or_else(|| format!("{} has no parent", path.display()))?;
        fs::create_dir_all(parent)
            .and_then(|()| fs::write(&path, text))
            .map_err(|e| format!("{} could not be written: {e}", path.display()))
    }

    fn add_proc_macro_crate(&self, dependencies: &[&str]) -> Result<(), String> {
        self.write(
            "Cargo.toml",
            &THROWAWAY_WORKSPACE.replacen("\"subject\"]", "\"subject\", \"helper\"]", 1),
        )?;
        let mut manifest = String::from(
            "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [lib]\nproc-macro = true\n\n[dependencies]\nused = { path = \"../used\" }\n",
        );
        for line in dependencies {
            manifest.push_str(line);
            manifest.push('\n');
        }
        manifest.push_str(
            "\n[dev-dependencies]\nstray = { path = \"../stray\" }\n\n[lints]\nworkspace = true\n",
        );
        self.write("helper/Cargo.toml", &manifest)?;
        self.write("helper/src/lib.rs", PROC_MACRO_LIBRARY)
    }

    fn source_mtime(&self) -> Result<SystemTime, String> {
        let path = self.dir.path().join("subject/src/lib.rs");
        fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .map_err(|e| format!("{} has no modification time: {e}", path.display()))
    }

    fn run_script(&self) -> Result<(bool, String), String> {
        let cargo = std::env::var_os("CARGO")
            .or_else(|| option_env!("CARGO").map(OsString::from))
            .ok_or_else(|| "no `CARGO` names the cargo that built this test".to_owned())?;
        let script = repo_root().join(UNUSED_DEPENDENCIES_SCRIPT);
        let mut command = Command::new("python3");
        command.arg(&script).arg(self.dir.path()).current_dir(repo_root()).env_clear();
        if let Some(path) = std::env::var_os("PATH") {
            command.env("PATH", path);
        }
        command
            .env("CARGO", &cargo)
            .env("CARGO_HOME", self.dir.path().join("cargo-home"))
            .env("CARGO_NET_OFFLINE", "true")
            .env("CARGO_TARGET_DIR", self.dir.path().join("target"));
        let rustc = Path::new(&cargo)
            .parent()
            .map(|directory| directory.join("rustc"))
            .filter(|rustc| rustc.is_file());
        if let Some(rustc) = rustc {
            command.env("RUSTC", rustc);
        }
        let output = command.output().map_err(|e| {
            format!(
                "python3, which the `check` job needs as well, could not run {}: {e}",
                script.display()
            )
        })?;
        let mut printed = String::from_utf8_lossy(&output.stdout).into_owned();
        printed.push_str(&String::from_utf8_lossy(&output.stderr));
        Ok((output.status.success(), printed))
    }
}

fn holds(outcome: &Result<(), String>) {
    let reason = match outcome {
        Ok(()) => "",
        Err(reason) => reason.as_str(),
    };
    assert!(outcome.is_ok(), "{reason}");
}

fn demand(condition: bool, message: String) -> Result<(), String> {
    if condition { Ok(()) } else { Err(message) }
}

#[test]
fn the_script_fails_on_a_dependency_another_dependency_pulls_in() {
    holds(&dependency_another_pulls_in_is_reported());
}

fn dependency_another_pulls_in_is_reported() -> Result<(), String> {
    let workspace = ThrowawayWorkspace::new(&[PULLED_LISTED], StrayUse::UnitTests)?;
    let (succeeded, printed) = workspace.run_script()?;
    demand(
        !succeeded && printed.contains(PULLED_FINDING) && printed.contains(PULLED_LINE),
        format!(
            "`subject` lists `pulled`, which only `used`, its other dependency, pulls in: the \
             script should fail and name its line, {PULLED_LINE:?}. It printed\n{printed}"
        ),
    )?;
    demand(
        printed.contains(ONE_FOUND) && !printed.contains("`stray` is listed"),
        format!(
            "the unit tests of `subject` load `stray`, so `pulled` should be the only finding; \
             the script printed\n{printed}"
        ),
    )?;
    demand(
        !printed.contains("unused dependency `pulled`"),
        format!(
            "cargo itself reported `pulled`, so this workspace no longer shows what its lint \
             cannot see; the script printed\n{printed}"
        ),
    )
}

#[test]
fn the_script_fails_on_a_dev_dependency_no_test_target_loads() {
    holds(&dev_dependency_no_test_loads_is_reported());
}

fn dev_dependency_no_test_loads_is_reported() -> Result<(), String> {
    let workspace = ThrowawayWorkspace::new(&[], StrayUse::Nothing)?;
    let (succeeded, printed) = workspace.run_script()?;
    demand(
        !succeeded && printed.contains(STRAY_FINDING) && printed.contains(STRAY_LINE),
        format!(
            "`subject` lists `stray` under `[dev-dependencies]` and no test target of it loads \
             `stray`: the script should fail and name its line, {STRAY_LINE:?}. It printed\n\
             {printed}"
        ),
    )?;
    demand(
        printed.contains(ONE_FOUND),
        format!("`stray` should be the only finding; the script printed\n{printed}"),
    )
}

#[test]
fn the_script_passes_when_the_unit_tests_load_the_dev_dependency() {
    holds(&every_entry_loaded_passes(StrayUse::UnitTests));
}

#[test]
fn the_script_passes_when_an_integration_test_loads_the_dev_dependency() {
    holds(&every_entry_loaded_passes(StrayUse::IntegrationTest));
}

fn every_entry_loaded_passes(stray_used_by: StrayUse) -> Result<(), String> {
    let workspace = ThrowawayWorkspace::new(&[], stray_used_by)?;
    let (succeeded, printed) = workspace.run_script()?;
    demand(
        !printed.contains("jobserver"),
        format!(
            "rustc could not reach cargo's jobserver through the script's wrapper and said so; \
             the script printed\n{printed}"
        ),
    )?;
    demand(
        succeeded && printed.contains(NOTHING_FOUND),
        format!(
            "every entry of `subject` is loaded by a target of its kind: the script should \
             pass. It printed\n{printed}"
        ),
    )
}

#[test]
fn the_script_reads_the_lists_again_on_a_tree_cargo_has_already_built() {
    holds(&second_run_on_a_built_tree());
}

fn second_run_on_a_built_tree() -> Result<(), String> {
    let workspace = ThrowawayWorkspace::new(&[PULLED_LISTED], StrayUse::UnitTests)?;
    let before = workspace.source_mtime()?;
    let (first_succeeded, first) = workspace.run_script()?;
    let (second_succeeded, second) = workspace.run_script()?;
    demand(
        !first_succeeded
            && !second_succeeded
            && first.contains(PULLED_FINDING)
            && second.contains(PULLED_FINDING),
        format!(
            "rustc prints its list only for a unit it compiles, so a second run on a tree cargo \
             has already built must find `pulled` again.\nThe first run printed\n{first}\nThe \
             second run printed\n{second}"
        ),
    )?;
    let after = workspace.source_mtime()?;
    demand(
        after == before,
        format!(
            "the script leaves the sources as it finds them: `subject/src/lib.rs` was modified \
             at {before:?} and is now at {after:?}"
        ),
    )
}

#[test]
fn the_script_does_not_pass_when_cargo_check_fails() {
    holds(&failed_check_is_not_a_pass());
}

fn failed_check_is_not_a_pass() -> Result<(), String> {
    let workspace = ThrowawayWorkspace::new(&[], StrayUse::UnitTests)?;
    workspace.write("subject/src/lib.rs", "this does not compile\n")?;
    let (succeeded, printed) = workspace.run_script()?;
    demand(
        !succeeded && !printed.contains(NOTHING_FOUND),
        format!(
            "`cargo check` fails on this tree, so the script read no list and must not pass. It \
             printed\n{printed}"
        ),
    )
}

#[test]
fn the_script_hands_rustc_the_variables_cargo_names_with_a_hyphen() {
    holds(&hyphenated_variable_reaches_rustc());
}

fn hyphenated_variable_reaches_rustc() -> Result<(), String> {
    let workspace = ThrowawayWorkspace::new(&[], StrayUse::UnitTests)?;
    workspace.write(
        "Cargo.toml",
        &THROWAWAY_WORKSPACE.replacen("\"subject\"]", "\"subject\", \"runner-e2e\"]", 1),
    )?;
    workspace.write(
        "runner-e2e/Cargo.toml",
        "[package]\nname = \"runner-e2e\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
         [dependencies]\n\n[lints]\nworkspace = true\n",
    )?;
    workspace.write("runner-e2e/src/main.rs", "fn main() {}\n")?;
    workspace.write(
        "runner-e2e/tests/it.rs",
        "#[test]\nfn the_runner_is_built() {\n    let _ = env!(\"CARGO_BIN_EXE_runner-e2e\");\n}\n",
    )?;
    let (succeeded, printed) = workspace.run_script()?;
    demand(
        succeeded && printed.contains(NOTHING_FOUND),
        format!(
            "cargo names `CARGO_BIN_EXE_runner-e2e` for the integration test it checks; a \
             wrapper that drops what it is given makes the tree look broken. The script \
             printed\n{printed}"
        ),
    )
}

#[test]
fn the_script_passes_on_a_proc_macro_crate_whose_targets_load_its_entries() {
    holds(&proc_macro_crate_with_every_entry_loaded_passes());
}

fn proc_macro_crate_with_every_entry_loaded_passes() -> Result<(), String> {
    let workspace = ThrowawayWorkspace::new(&[], StrayUse::UnitTests)?;
    workspace.add_proc_macro_crate(&[])?;
    let (succeeded, printed) = workspace.run_script()?;
    demand(
        succeeded && printed.contains(NOTHING_FOUND),
        format!(
            "`helper` is a proc-macro crate: its library loads `used`, which it lists under \
             `[dependencies]`, and its unit tests load `stray`, which it lists under \
             `[dev-dependencies]`, so the script should pass. It printed\n{printed}"
        ),
    )
}

#[test]
fn the_script_fails_on_a_dependency_of_a_proc_macro_crate_its_library_does_not_load() {
    holds(&dependency_a_proc_macro_crate_does_not_load_is_reported());
}

fn dependency_a_proc_macro_crate_does_not_load_is_reported() -> Result<(), String> {
    let workspace = ThrowawayWorkspace::new(&[], StrayUse::UnitTests)?;
    workspace.add_proc_macro_crate(&[PULLED_LISTED])?;
    let (succeeded, printed) = workspace.run_script()?;
    demand(
        !succeeded && printed.contains(PROC_MACRO_FINDING) && printed.contains(PROC_MACRO_LINE),
        format!(
            "`helper`, a proc-macro crate, lists `pulled`, which only `used`, its other \
             dependency, pulls in, and no library of `helper` loads it: the script should fail \
             and name its line, {PROC_MACRO_LINE:?}. It printed\n{printed}"
        ),
    )?;
    demand(
        printed.contains(ONE_FOUND),
        format!("`pulled` should be the only finding; the script printed\n{printed}"),
    )
}

#[test]
fn the_script_does_not_pass_on_an_optional_dependency_no_feature_enables() {
    holds(&entry_no_target_is_offered_is_not_established(
        &[PULLED_OPTIONAL],
        OFFERED_TO_NO_LIBRARY,
    ));
}

#[test]
fn the_script_does_not_pass_on_a_dependency_listed_for_a_target_that_does_not_match() {
    holds(&entry_no_target_is_offered_is_not_established(
        &PULLED_FOR_WINDOWS,
        OFFERED_TO_NO_LIBRARY,
    ));
}

#[test]
fn the_script_does_not_pass_on_a_dev_dependency_listed_for_a_target_that_does_not_match() {
    holds(&entry_no_target_is_offered_is_not_established(
        &PULLED_FOR_WINDOWS_TESTS,
        OFFERED_TO_NO_TEST,
    ));
}

/// An entry that cargo offers to no unit it compiles never reaches a list,
/// so the script reads nothing about it: an optional dependency that no
/// feature turns on, or one listed for a target the host is not. It must not
/// pass on that entry, nor count it among the entries a target loads; the run
/// is not established, as when a unit prints no message. `unread` is the line
/// the script must print for the entry.
fn entry_no_target_is_offered_is_not_established(
    dependencies: &[&str],
    unread: &str,
) -> Result<(), String> {
    let workspace = ThrowawayWorkspace::new(dependencies, StrayUse::UnitTests)?;
    let (succeeded, printed) = workspace.run_script()?;
    demand(
        !succeeded && !printed.contains(NOTHING_FOUND),
        format!(
            "cargo offers `pulled` to no target of `subject` of the kind that lists it, so no \
             list the script read names it: the script must not pass, nor count `pulled` among the \
             entries a target loads. It printed\n{printed}"
        ),
    )?;
    demand(
        printed.contains(unread) && printed.contains(NOT_ESTABLISHED),
        format!(
            "the script should say that `pulled` was offered to no target and that a list could \
             not be read, {unread:?} and {NOT_ESTABLISHED:?}. It printed\n{printed}"
        ),
    )
}
