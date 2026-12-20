//! The runner: which scenarios exist, which ones to run, and what came out.
//!
//! A scenario gets a clean environment for itself, and the environment is
//! removed again on every path: pass, failure, panic and interrupt.

use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures_util::future::{BoxFuture, FutureExt};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::Failure;
use crate::env::{Env, Options};
use crate::nodes::Topology;
use crate::report::Out;

/// What one scenario does with its clean environment.
pub type ScenarioFn = for<'a> fn(&'a mut Env) -> BoxFuture<'a, Result<(), Failure>>;

/// One scenario.
#[derive(Debug, Clone, Copy)]
pub struct Scenario {
    /// Its name, as `just e2e` takes it.
    pub name: &'static str,
    /// What it proves, in one line.
    pub about: &'static str,
    /// The plan step that makes it pass, when that step is not done yet.
    pub waits_for: Option<&'static str>,
    /// How many nodes its environment has.
    pub topology: Topology,
    /// Its checks.
    pub run: ScenarioFn,
}

impl Scenario {
    /// A scenario that must pass.
    #[must_use]
    pub const fn runnable(name: &'static str, about: &'static str, run: ScenarioFn) -> Self {
        Self { name, about, waits_for: None, topology: Topology::OneNode, run }
    }

    /// A scenario that must pass and needs node B: the runner brings node B
    /// up and registers it as a remote server before the scenario starts.
    #[must_use]
    pub const fn two_nodes(name: &'static str, about: &'static str, run: ScenarioFn) -> Self {
        Self { name, about, waits_for: None, topology: Topology::TwoNodes, run }
    }

    /// A scenario that must pass and needs three nodes: node C comes up on
    /// the test network beside node B (which the runner registers as the
    /// remote server); the scenario registers node C itself.
    #[must_use]
    pub const fn three_nodes(name: &'static str, about: &'static str, run: ScenarioFn) -> Self {
        Self { name, about, waits_for: None, topology: Topology::ThreeNodes, run }
    }

    /// A scenario for a feature that is not built yet. It exists and fails
    /// until the step in `waits_for` is done.
    #[must_use]
    pub const fn waiting(
        name: &'static str,
        about: &'static str,
        waits_for: &'static str,
        run: ScenarioFn,
    ) -> Self {
        Self { name, about, waits_for: Some(waits_for), topology: Topology::OneNode, run }
    }
}

/// The scenarios to run: the named ones in the order given, or all of them
/// when no name is given.
///
/// # Errors
///
/// When a name is not a scenario. The message lists the ones that are.
pub fn select<'a>(all: &'a [Scenario], names: &[String]) -> Result<Vec<&'a Scenario>, String> {
    if names.is_empty() {
        return Ok(all.iter().collect());
    }
    // A name ending in '_' (such as 'domain_', as a plan's Verify line
    // writes it) selects every scenario whose name starts with it.
    let expands = |name: &str| {
        name.ends_with('_') && all.iter().any(|scenario| scenario.name.starts_with(name))
    };
    let unknown: Vec<&str> = names
        .iter()
        .filter(|name| !all.iter().any(|scenario| scenario.name == name.as_str()) && !expands(name))
        .map(String::as_str)
        .collect();
    if !unknown.is_empty() {
        let known: Vec<&str> = all.iter().map(|scenario| scenario.name).collect();
        let unknown = unknown.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");
        let known = known.join(", ");
        return Err(format!("unknown scenario {unknown}; the scenarios are: {known}"));
    }
    let mut selected = Vec::new();
    for name in names {
        if let Some(scenario) = all.iter().find(|scenario| scenario.name == name.as_str()) {
            selected.push(scenario);
        } else {
            selected.extend(all.iter().filter(|scenario| scenario.name.starts_with(name.as_str())));
        }
    }
    Ok(selected)
}

/// What came out of one scenario.
#[derive(Debug, Clone)]
pub enum Outcome {
    /// Every check passed, and nothing was left behind.
    Passed {
        /// The scenario.
        name: &'static str,
        /// Its counts.
        summary: String,
        /// How long it took.
        duration: Duration,
    },
    /// A check failed, a prerequisite was missing, or the run left something behind.
    Failed {
        /// The scenario.
        name: &'static str,
        /// Why, in words.
        reason: String,
        /// Its counts.
        summary: String,
        /// How long it took.
        duration: Duration,
    },
    /// The runner was interrupted while it ran.
    Interrupted {
        /// The scenario.
        name: &'static str,
        /// Its counts.
        summary: String,
    },
    /// It waits for a plan step that is not done, and was not run.
    Ignored {
        /// The scenario.
        name: &'static str,
        /// The step it waits for.
        waits_for: &'static str,
        /// What it proves.
        about: &'static str,
    },
}

impl Outcome {
    /// A pass.
    #[must_use]
    pub fn passed(name: &'static str, summary: String, duration: Duration) -> Self {
        Self::Passed { name, summary, duration }
    }

    /// A failure.
    #[must_use]
    pub fn failed(name: &'static str, reason: String, summary: String, duration: Duration) -> Self {
        Self::Failed { name, reason, summary, duration }
    }

    /// An interrupt.
    #[must_use]
    pub fn interrupted(name: &'static str, summary: String) -> Self {
        Self::Interrupted { name, summary }
    }

    /// A scenario that was skipped.
    #[must_use]
    pub fn ignored(name: &'static str, waits_for: &'static str, about: &'static str) -> Self {
        Self::Ignored { name, waits_for, about }
    }

    /// One line for the log.
    #[must_use]
    pub fn line(&self) -> String {
        match self {
            Self::Passed { name, summary, duration } => {
                format!("scenario {name}: PASS, {summary}, in {}s", duration.as_secs())
            }
            Self::Failed { name, reason, summary, .. } => {
                format!("scenario {name}: FAIL ({reason}), {summary}")
            }
            Self::Interrupted { name, summary } => {
                format!("scenario {name}: INTERRUPTED, {summary}")
            }
            Self::Ignored { name, waits_for, about } => {
                format!("scenario {name}: IGNORED, waits for {waits_for} ({about})")
            }
        }
    }
}

/// What a failure looked like once teardown had its turn.
pub(crate) fn with_problems(reason: &str, problems: &[String]) -> String {
    if problems.is_empty() {
        return reason.to_owned();
    }
    format!("{reason}; left behind: {}", problems.join("; "))
}

async fn run_one(scenario: &Scenario, options: &Options, out: &Out, stop: &Notify) -> Outcome {
    let started = Instant::now();
    let mut env = match Env::new(options, out.clone()) {
        Ok(env) => env,
        Err(error) => {
            return Outcome::failed(
                scenario.name,
                error.to_string(),
                "no environment".to_owned(),
                Duration::ZERO,
            );
        }
    };
    out.line(format!(
        "run {}: oxploy {}, docker {}",
        env.run_id(),
        options.oxploy_bin.display(),
        options.docker_host
    ));
    out.line(format!("scenario {}: {}", scenario.name, scenario.about));

    // Interrupting drops `attempt` where it stands. That is safe: the future
    // owns nothing that has to finish. Everything it started belongs to
    // `env`, which is torn down below on every path.
    let result = {
        let attempt = async {
            env.up(scenario.topology).await?;
            (scenario.run)(&mut env).await
        };
        tokio::pin!(attempt);
        tokio::select! {
            biased;
            // Cancel safe: a notification that arrives with no waiter is kept as a permit.
            () = stop.notified() => None,
            // Cancel safe: dropped only by the arm above, see the comment before the block.
            outcome = AssertUnwindSafe(attempt).catch_unwind() => Some(outcome),
        }
    };

    let Some(result) = result else {
        let mut summary = env.check_summary();
        let problems = env.teardown().await;
        if !problems.is_empty() {
            summary = with_problems(&summary, &problems);
        }
        return Outcome::interrupted(scenario.name, summary);
    };

    let failure = match result {
        Err(_) => Some("the scenario panicked; its message is above".to_owned()),
        Ok(Err(failure)) => Some(failure.message),
        Ok(Ok(())) if env.failed_checks().is_empty() => None,
        Ok(Ok(())) => Some(format!("failed checks: {}", env.failed_checks().join("; "))),
    };
    if failure.is_some() {
        env.diagnostics().await;
    }
    let summary = env.check_summary();
    let problems = env.teardown().await;
    match failure {
        None if problems.is_empty() => Outcome::passed(scenario.name, summary, started.elapsed()),
        None => Outcome::failed(
            scenario.name,
            format!("teardown left something behind: {}", problems.join("; ")),
            summary,
            started.elapsed(),
        ),
        Some(reason) => Outcome::failed(
            scenario.name,
            with_problems(&reason, &problems),
            summary,
            started.elapsed(),
        ),
    }
}

/// Run the scenarios in order. One that waits for a plan step is reported
/// and not run, unless `run_waiting` is set. Nothing runs after an interrupt.
pub async fn run_all(
    selected: &[&Scenario],
    run_waiting: bool,
    options: &Options,
    out: &Out,
    stop: &Notify,
) -> Vec<Outcome> {
    let mut outcomes = Vec::new();
    for scenario in selected {
        if let Some(waits_for) = scenario.waits_for
            && !run_waiting
        {
            let outcome = Outcome::ignored(scenario.name, waits_for, scenario.about);
            out.line(outcome.line());
            outcomes.push(outcome);
            continue;
        }
        let outcome = run_one(scenario, options, out, stop).await;
        let interrupted = matches!(outcome, Outcome::Interrupted { .. });
        out.line(outcome.line());
        outcomes.push(outcome);
        if interrupted {
            break;
        }
    }
    outcomes
}

/// 0 when every scenario that ran passed, 1 when one failed, 130 after an interrupt.
#[must_use]
pub fn exit_code(outcomes: &[Outcome]) -> i32 {
    if outcomes.iter().any(|outcome| matches!(outcome, Outcome::Failed { .. })) {
        return 1;
    }
    if outcomes.iter().any(|outcome| matches!(outcome, Outcome::Interrupted { .. })) {
        return 130;
    }
    0
}

/// The last line of a run, as the smoke script ended: what was unexpected.
#[must_use]
pub fn final_line(outcomes: &[Outcome]) -> String {
    let failures = outcomes
        .iter()
        .filter(|outcome| matches!(outcome, Outcome::Failed { .. } | Outcome::Interrupted { .. }))
        .count();
    if failures == 0 {
        "E2E finished: no unexpected failures.".to_owned()
    } else {
        format!("E2E finished: {failures} unexpected failures.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::Out;
    use std::sync::{Arc, Mutex, PoisonError};

    fn green(_env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
        Box::pin(async { Ok(()) })
    }

    fn registry() -> Vec<Scenario> {
        vec![
            Scenario::runnable("doctor", "Bring a clean environment up and tear it down", green),
            Scenario::runnable(
                "smoke",
                "Every check of the old smoke script, in one environment",
                green,
            ),
            Scenario::waiting(
                "app_limits_applied",
                "CPU and memory limits appear on the running task",
                "P04.S01",
                green,
            ),
        ]
    }

    fn text(written: &Arc<Mutex<Vec<u8>>>) -> String {
        String::from_utf8(written.lock().unwrap_or_else(PoisonError::into_inner).clone()).unwrap()
    }

    #[test]
    fn no_name_means_every_scenario_and_an_unknown_name_is_an_error() {
        let all = registry();
        let names = select(&all, &[]).unwrap();
        assert_eq!(
            names.iter().map(|scenario| scenario.name).collect::<Vec<_>>(),
            ["doctor", "smoke", "app_limits_applied"]
        );

        let all = registry();
        let chosen = select(&all, &["smoke".to_owned(), "doctor".to_owned()]).unwrap();
        assert_eq!(
            chosen.iter().map(|scenario| scenario.name).collect::<Vec<_>>(),
            ["smoke", "doctor"]
        );

        let error = select(&registry(), &["smoke".to_owned(), "nope".to_owned()]).unwrap_err();
        assert!(error.contains("unknown scenario `nope`"), "{error}");
        for known in ["doctor", "smoke", "app_limits_applied"] {
            assert!(error.contains(known), "{error}");
        }
    }

    #[test]
    fn a_scenario_says_how_many_nodes_it_needs() {
        let mut nodes = Vec::new();
        for scenario in [
            Scenario::runnable("doctor", "one node", green),
            Scenario::waiting("app_limits_applied", "waits", "P04.S01", green),
            Scenario::two_nodes("two_node_smoke", "two nodes", green),
        ] {
            assert_eq!(scenario.waits_for.is_some(), scenario.name == "app_limits_applied");
            nodes.push((scenario.name, scenario.topology));
        }
        assert_eq!(
            nodes,
            [
                ("doctor", Topology::OneNode),
                ("app_limits_applied", Topology::OneNode),
                ("two_node_smoke", Topology::TwoNodes),
            ]
        );
    }

    #[test]
    fn the_exit_code_is_zero_only_when_nothing_failed_or_was_interrupted() {
        let passed = Outcome::passed(
            "smoke",
            "46 passed, 0 failed, 5 known bugs".to_owned(),
            Duration::from_mins(15),
        );
        let ignored = Outcome::ignored(
            "app_limits_applied",
            "P04.S01",
            "CPU and memory limits appear on the running task",
        );
        assert_eq!(exit_code(&[passed.clone(), ignored.clone()]), 0);

        let failed = Outcome::failed(
            "smoke",
            "project id is empty".to_owned(),
            "1 passed, 0 failed, 0 known bugs".to_owned(),
            Duration::ZERO,
        );
        assert_eq!(exit_code(std::slice::from_ref(&failed)), 1);

        let interrupted =
            Outcome::interrupted("smoke", "9 passed, 0 failed, 0 known bugs".to_owned());
        assert_eq!(exit_code(&[interrupted]), 130);

        assert_eq!(final_line(&[passed.clone(), ignored]), "E2E finished: no unexpected failures.");
        assert_eq!(
            final_line(&[passed, failed.clone(), failed]),
            "E2E finished: 2 unexpected failures."
        );
    }

    #[test]
    fn every_outcome_prints_one_line() {
        assert_eq!(
            Outcome::passed(
                "smoke",
                "46 passed, 0 failed, 5 known bugs".to_owned(),
                Duration::from_mins(15)
            )
            .line(),
            "scenario smoke: PASS, 46 passed, 0 failed, 5 known bugs, in 900s"
        );
        assert_eq!(
            Outcome::failed(
                "smoke",
                "project id is empty".to_owned(),
                "1 passed, 0 failed, 0 known bugs".to_owned(),
                Duration::ZERO
            )
            .line(),
            "scenario smoke: FAIL (project id is empty), 1 passed, 0 failed, 0 known bugs"
        );
        assert_eq!(
            Outcome::ignored(
                "app_limits_applied",
                "P04.S01",
                "CPU and memory limits appear on the running task"
            )
            .line(),
            "scenario app_limits_applied: IGNORED, waits for P04.S01 (CPU and memory limits appear on the running task)"
        );
        assert_eq!(
            Outcome::interrupted("smoke", "9 passed, 0 failed, 0 known bugs".to_owned()).line(),
            "scenario smoke: INTERRUPTED, 9 passed, 0 failed, 0 known bugs"
        );
    }

    #[tokio::test]
    async fn a_scenario_that_waits_for_another_step_is_reported_and_never_run() {
        let root = tempfile::tempdir().unwrap();
        let options = Options { work_root: root.path().join("runs"), ..Options::stand_in() };
        let (out, written) = Out::buffer();
        let stop = Notify::new();
        let all = registry();
        let selected = select(&all, &[]).unwrap();
        let outcomes = run_all(&selected, false, &options, &out, &stop).await;

        assert!(matches!(outcomes[2], Outcome::Ignored { .. }));
        let written = text(&written);
        assert!(written.contains("scenario app_limits_applied: IGNORED"), "{written}");
        // An ignored scenario starts nothing, and the two that did start cleaned up after themselves.
        assert_eq!(std::fs::read_dir(root.path().join("runs")).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn an_environment_that_cannot_start_fails_the_scenario_and_the_next_one_still_runs() {
        let root = tempfile::tempdir().unwrap();
        // Port 9 on loopback answers nothing: "no Docker daemon" without needing one.
        let options = Options { work_root: root.path().join("runs"), ..Options::stand_in() };
        let (out, written) = Out::buffer();
        let stop = Notify::new();
        let all = registry();
        let selected = select(&all, &["doctor".to_owned(), "smoke".to_owned()]).unwrap();
        let outcomes = run_all(&selected, false, &options, &out, &stop).await;

        assert_eq!(outcomes.len(), 2);
        for outcome in &outcomes {
            let Outcome::Failed { reason, .. } = outcome else {
                panic!("expected a failure, got {}", outcome.line());
            };
            assert!(reason.contains("docker"), "{}", outcome.line());
        }
        let written = text(&written);
        assert!(
            written.contains("scenario doctor: FAIL") && written.contains("scenario smoke: FAIL"),
            "{written}"
        );
        assert!(!written.contains("E2E"), "the last line is printed by the caller: {written}");
        assert!(written.contains("Teardown removed 0 container(s)"), "{written}");
        // What each run created is gone again.
        assert_eq!(std::fs::read_dir(root.path().join("runs")).unwrap().count(), 0);
        assert_eq!(exit_code(&outcomes), 1);
    }

    #[tokio::test]
    async fn an_interrupt_stops_the_scenario_and_the_run() {
        let root = tempfile::tempdir().unwrap();
        let options = Options { work_root: root.path().join("runs"), ..Options::stand_in() };
        let (out, written) = Out::buffer();
        let stop = Notify::new();
        stop.notify_one();
        let all = registry();
        let selected = select(&all, &[]).unwrap();
        let outcomes = run_all(&selected, false, &options, &out, &stop).await;

        // Only the first scenario was started, and it was interrupted.
        assert!(matches!(&outcomes[0], Outcome::Interrupted { .. }));
        assert_eq!(outcomes.len(), 1);
        assert!(text(&written).contains("scenario doctor: INTERRUPTED"), "{}", text(&written));
        // The interrupt came before the scenario was first polled, so it never created a thing.
        assert!(!root.path().join("runs").exists());
        assert_eq!(exit_code(&outcomes), 130);
    }
}
