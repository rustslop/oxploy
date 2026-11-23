//! Every scenario the runner knows.

pub mod doctor;
pub mod smoke;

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
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenario_names_are_unique_and_good_as_command_arguments() {
        let all = all();
        let names: Vec<&str> = all.iter().map(|scenario| scenario.name).collect();
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(names, unique);
        assert_eq!(names, ["doctor", "smoke"]);
        for scenario in &all {
            assert!(
                scenario.name.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{} is not a plain word",
                scenario.name
            );
            assert!(!scenario.about.is_empty(), "{} has no description", scenario.name);
        }
    }
}
