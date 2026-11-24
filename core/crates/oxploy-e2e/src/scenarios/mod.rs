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
            "Every check of scripts/smoke.sh, in one clean environment",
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

    fn plans() -> Vec<PathBuf> {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../docs/plans");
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
}
