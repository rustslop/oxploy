//! Every scenario the runner knows.
//!
//! After `doctor` and `smoke` come the twelve scenarios of P01.S03, each
//! with its own file, in the order its table lists them, and then the
//! scenarios of the plans after it. A scenario for a feature that is not
//! built yet is registered with [`Scenario::waiting`], which names the plan
//! step that enables it.

pub mod app_git_dockerfile;
pub mod app_git_nixpacks;
pub mod app_image_deploy;
pub mod app_limits_applied;
pub mod app_redeploy_zero_downtime;
pub mod app_stop_start_delete;
pub mod backup_restore_postgres;
pub mod compose_raw_with_domain;
pub mod crash_recovery;
pub mod db_postgres_persistence;
pub mod doctor;
pub mod notification_on_deploy;
pub mod rbac_denied;
pub mod smoke;
pub mod steps;
pub mod two_node_smoke;

use crate::runner::Scenario;

/// Every scenario, in the order `just e2e` runs them.
#[must_use]
pub fn all() -> Vec<Scenario> {
    vec![
        Scenario::runnable(
            "doctor",
            "Bring a clean environment up, install the product in it, create its admin, and tear it down",
            doctor::run,
        ),
        Scenario::runnable(
            "smoke",
            "Every check of the old smoke script, in one clean environment",
            smoke::run,
        ),
        Scenario::runnable(
            "app_image_deploy",
            "Docker image app deploys, gets a domain, and answers through the proxy",
            app_image_deploy::run,
        ),
        Scenario::runnable(
            "app_git_dockerfile",
            "Public Git repo with a Dockerfile builds and serves",
            app_git_dockerfile::run,
        ),
        Scenario::waiting(
            "app_git_nixpacks",
            "Same repo without a Dockerfile, using Nixpacks",
            "P05.S01",
            app_git_nixpacks::run,
        ),
        Scenario::runnable(
            "app_redeploy_zero_downtime",
            "A request loop sees no failures during a redeploy",
            app_redeploy_zero_downtime::run,
        ),
        Scenario::waiting(
            "app_limits_applied",
            "CPU and memory limits appear on the running task",
            "P04.S01",
            app_limits_applied::run,
        ),
        Scenario::runnable(
            "app_stop_start_delete",
            "Lifecycle works and delete leaves no Docker objects",
            app_stop_start_delete::run,
        ),
        Scenario::runnable(
            "compose_raw_with_domain",
            "Raw compose deploys and routes",
            compose_raw_with_domain::run,
        ),
        Scenario::runnable(
            "db_postgres_persistence",
            "Data survives a redeploy",
            db_postgres_persistence::run,
        ),
        Scenario::runnable(
            "backup_restore_postgres",
            "Backup to MinIO, drop data, restore, data is back",
            backup_restore_postgres::run,
        ),
        Scenario::runnable(
            "notification_on_deploy",
            "A deploy reaches the webhook sink",
            notification_on_deploy::run,
        ),
        Scenario::waiting(
            "crash_recovery",
            "Killing the server mid-deploy leaves no stuck state and the queue resumes",
            "P02.S06",
            crash_recovery::run,
        ),
        Scenario::waiting(
            "rbac_denied",
            "A restricted member gets 403 on another project",
            "P14.S01",
            rbac_denied::run,
        ),
        Scenario::two_nodes(
            "two_node_smoke",
            "The two-node topology: a remote node on the test network, registered over the API, and which node holds a service",
            two_node_smoke::run,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::Topology;
    use std::path::PathBuf;

    /// The scenario table of P01.S03, in its order.
    const CORE: [&str; 12] = [
        "app_image_deploy",
        "app_git_dockerfile",
        "app_git_nixpacks",
        "app_redeploy_zero_downtime",
        "app_limits_applied",
        "app_stop_start_delete",
        "compose_raw_with_domain",
        "db_postgres_persistence",
        "backup_restore_postgres",
        "notification_on_deploy",
        "crash_recovery",
        "rbac_denied",
    ];

    /// The step each scenario waits for. Every other one must pass today.
    const WAITS_FOR: [(&str, &str); 4] = [
        ("app_limits_applied", "P04.S01"),
        ("app_git_nixpacks", "P05.S01"),
        ("crash_recovery", "P02.S06"),
        ("rbac_denied", "P14.S01"),
    ];

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    fn plans() -> Vec<PathBuf> {
        let dir = repo_root().join("docs/plans");
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
            .collect()
    }

    /// The text of a step's section: from its heading to the next heading.
    fn step_section(step: &str) -> Option<String> {
        let heading = format!("### {step} ");
        plans().into_iter().find_map(|path| {
            let text = std::fs::read_to_string(path).ok()?;
            let start = text.lines().position(|line| line.starts_with(&heading))?;
            let end = text
                .lines()
                .skip(start + 1)
                .position(|line| line.starts_with('#'))
                .map_or_else(|| text.lines().count(), |offset| start + 1 + offset);
            Some(text.lines().skip(start).take(end - start).collect::<Vec<_>>().join("\n"))
        })
    }

    #[test]
    fn scenario_names_are_unique_and_good_as_command_arguments() {
        let all = all();
        let names: Vec<&str> = all.iter().map(|scenario| scenario.name).collect();
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(names.len(), unique.len(), "a name is used twice: {names:?}");
        let mut expected = vec!["doctor", "smoke"];
        expected.extend(CORE);
        expected.push("two_node_smoke");
        assert_eq!(names, expected);
        for scenario in &all {
            assert!(
                scenario.name.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{} is not a plain word",
                scenario.name
            );
            assert!(!scenario.about.is_empty(), "{} has no description", scenario.name);
        }
    }

    /// The acceptance line of P01.S03: "The rest exist and are marked ignored,
    /// each naming the step that enables it."
    #[test]
    fn a_scenario_that_waits_names_the_step_whose_verify_runs_it() {
        for scenario in all() {
            let expected =
                WAITS_FOR.iter().find(|(name, _)| *name == scenario.name).map(|(_, step)| *step);
            assert_eq!(scenario.waits_for, expected, "{}", scenario.name);
            let Some(step) = expected else { continue };
            let section =
                step_section(step).unwrap_or_else(|| panic!("docs/plans has no step {step}"));
            assert!(
                section.contains(scenario.name),
                "{step} does not name the scenario `{}` that waits for it:\n{section}",
                scenario.name
            );
        }
    }

    /// The scenario table of P01.S03 and the runner say the same thing: the
    /// same scenarios, in the same order, each proving what the table says.
    #[test]
    fn the_runner_has_exactly_the_scenarios_of_the_step_table() {
        let section = step_section("P01.S03").expect("docs/plans has the step P01.S03");
        let rows: Vec<(&str, &str)> = section
            .lines()
            .filter_map(|line| {
                let (name, proves) = line.strip_prefix("| `")?.split_once("` | ")?;
                Some((name, proves.strip_suffix(" |")?))
            })
            .collect();
        assert_eq!(rows.iter().map(|(name, _)| *name).collect::<Vec<_>>(), CORE);

        let core: Vec<Scenario> = all()
            .into_iter()
            .filter(|scenario| !matches!(scenario.name, "doctor" | "smoke" | "two_node_smoke"))
            .collect();
        assert_eq!(core.len(), rows.len(), "every row of the table is a scenario");
        for (scenario, (name, proves)) in core.iter().zip(rows) {
            assert_eq!(scenario.name, name);
            assert_eq!(
                scenario.about, proves,
                "what `{name}` proves in the plan and in the runner"
            );
        }
    }

    /// P01.S04 names its scenario in its Verify line, and the runner has it:
    /// one that must pass, on both nodes.
    #[test]
    fn the_two_node_scenario_is_the_verify_command_of_its_step() {
        let section = step_section("P01.S04").expect("docs/plans has the step P01.S04");
        assert!(section.contains("- **Verify:** `just e2e two_node_smoke`"), "{section}");
        let scenario = all()
            .into_iter()
            .find(|scenario| scenario.name == "two_node_smoke")
            .expect("the runner has no scenario two_node_smoke");
        assert_eq!(scenario.waits_for, None, "it has to pass today");
        assert_eq!(scenario.topology, Topology::TwoNodes);
    }

    /// The smoke script the runner replaced, and the test of its database helpers. P01.S07
    /// deleted both. Each is spelled in two parts, so that this file does not carry the names
    /// it forbids in every file that is not Markdown.
    const GONE: [&str; 2] =
        [concat!("scripts/smoke", ".sh"), concat!("scripts/test_smoke_db_", "helpers.sh")];

    /// Every file of the repository. Left out is what holds none of its content: its history and
    /// every other dot-directory but `.github`, the reference projects, and what a build, an
    /// install or a test run leaves behind.
    fn repository_files() -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![repo_root()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if kind.is_dir() {
                    if is_repository_dir(&name) {
                        stack.push(path);
                    }
                } else if kind.is_file() {
                    out.push(path);
                }
            }
        }
        out.sort();
        out
    }

    fn is_repository_dir(name: &str) -> bool {
        match name {
            ".github" => true,
            "ref" | "target" | "node_modules" | "dist" | "playwright-report" | "test-results"
            | "__pycache__" => false,
            _ => !name.starts_with('.') && !name.starts_with('_'),
        }
    }

    /// The first of `GONE` a line cites. Markdown has prose, which may name what a file was:
    /// there a citation is the name between backticks, or anywhere in a fenced code block. No
    /// other file has prose: in code the name would be a path a program uses, and in a comment
    /// it has no purpose. There the name itself is the citation.
    fn citation(line: &str, markdown: bool, fenced: &mut bool) -> Option<&'static str> {
        if !markdown {
            return GONE.iter().copied().find(|name| line.contains(name));
        }
        if line.trim_start().starts_with("```") {
            *fenced = !*fenced;
            return None;
        }
        let mut open = false;
        for (at, character) in line.char_indices() {
            if character == '`' {
                open = !open;
            } else if *fenced || open {
                for name in GONE {
                    if line[at..].starts_with(name) {
                        return Some(name);
                    }
                }
            }
        }
        None
    }

    /// P01.S07, the last of its Do text: the script and the test of its helpers are deleted, and
    /// no file of the repository cites either again.
    #[test]
    fn the_smoke_script_is_gone_and_nothing_cites_it_as_a_file_or_a_command() {
        let root = repo_root();
        let mut offenders: Vec<String> = GONE
            .iter()
            .filter(|name| root.join(name).exists())
            .map(|name| format!("{name}: still in the tree"))
            .collect();
        for path in repository_files() {
            let Ok(bytes) = std::fs::read(&path) else {
                offenders.push(format!("{} (unreadable)", path.display()));
                continue;
            };
            let Ok(text) = std::str::from_utf8(&bytes) else {
                continue;
            };
            let markdown = path.extension().is_some_and(|extension| extension == "md");
            let mut fenced = false;
            for (number, line) in text.lines().enumerate() {
                if let Some(name) = citation(line, markdown, &mut fenced) {
                    let where_ = if markdown { " in a code span or a code block" } else { "" };
                    offenders.push(format!("{}:{} {name}{where_}", path.display(), number + 1));
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "P01.S07 deleted the smoke script and the test of its helpers. A dated row of a \
             Markdown file may name either in prose; no other file may name either. For a file \
             to open or a command to run, point at `just e2e smoke`:\n{}",
            offenders.join("\n")
        );
    }

    /// P01.S07 moved every reference that named the smoke script as the check to run to the
    /// runner. These four documents are where it told people to run it.
    #[test]
    fn the_documents_that_sent_people_to_the_smoke_script_send_them_to_the_runner() {
        let without: Vec<&str> =
            ["CLAUDE.md", "README.md", "docs/engineering.md", "docs/README.md"]
                .into_iter()
                .filter(|document| {
                    let text = std::fs::read_to_string(repo_root().join(document))
                        .unwrap_or_else(|error| panic!("{document} cannot be read: {error}"));
                    !text.contains("just e2e smoke")
                })
                .collect();
        assert!(
            without.is_empty(),
            "these do not name `just e2e smoke`, the end-to-end check to run: {without:?}"
        );
    }
}
