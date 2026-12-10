//! P16.S08: a feature marked Stable has a scenario in the E2E suite.
//!
//! The registry (`oxploy_api::routers::feature_maturity`) is one table of features, each with
//! its label and its reason. A feature marked Stable names the scenarios of the suite
//! (`oxploy_e2e::scenarios`) that cover it. This holds every Stable feature to at least one
//! scenario that exists and that must pass: a scenario registered as waiting for a plan step
//! is, by the suite's own definition, for a feature that is not built yet.

use oxploy_api::routers::feature_maturity::{FEATURE_MATURITY, Maturity};
use oxploy_e2e::scenarios;

#[test]
fn feature_maturity_every_stable_feature_names_a_scenario_that_must_pass() {
    let suite = scenarios::all();
    let mut problems = Vec::new();
    for entry in FEATURE_MATURITY {
        if entry.maturity == Maturity::Stable && entry.scenarios.is_empty() {
            problems.push(format!(
                "`{}` is marked Stable and names no scenario of the E2E suite",
                entry.key
            ));
        }
        for name in entry.scenarios {
            let Some(scenario) = suite.iter().find(|scenario| scenario.name == *name) else {
                problems.push(format!(
                    "`{}` names `{name}`, which is not a scenario of the E2E suite",
                    entry.key
                ));
                continue;
            };
            if let Some(step) = scenario.waits_for {
                problems.push(format!(
                    "`{}` names `{name}`, which is registered as waiting for {step} and so \
                     does not have to pass",
                    entry.key
                ));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "the Stable features of the registry are not each covered by a scenario:\n{}",
        problems.join("\n")
    );
}
