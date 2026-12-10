//! The E2E runner: `oxploy-e2e [SCENARIO]...`, and `oxploy-e2e --stack`.
//!
//! `just e2e` builds it with the `oxploy` binary and runs it. It needs
//! nothing from the machine but a Docker daemon; see the crate's README.

#![deny(unsafe_code)]
// A runner reports on stdout and stderr by design.
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::sync::Arc;

use clap::Parser;
use oxploy_e2e::env::Options;
use oxploy_e2e::report::Out;
use oxploy_e2e::runner;
use oxploy_e2e::scenarios;
use oxploy_e2e::{signal, stack};
use tokio::sync::Notify;

#[derive(Parser)]
#[command(
    name = "oxploy-e2e",
    version,
    about = "Run Oxploy end to end on a throwaway Docker-in-Docker host"
)]
struct Cli {
    /// The scenarios to run. All of them when none is named.
    #[arg(conflicts_with = "stack")]
    scenario: Vec<String>,

    /// List the scenarios and exit.
    #[arg(long)]
    list: bool,

    /// Also run the scenarios that wait for another plan step. They are
    /// expected to fail until that step is done.
    #[arg(long)]
    ignored: bool,

    /// Keep one clean environment up for a browser suite instead of running
    /// a scenario, until its standard input closes or a signal comes.
    #[arg(long, conflicts_with_all = ["list", "ignored"])]
    stack: bool,
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();
    let scenarios = scenarios::all();
    if cli.list {
        let width = scenarios.iter().map(|scenario| scenario.name.len()).max().unwrap_or(0);
        for scenario in &scenarios {
            let waits_for =
                scenario.waits_for.map_or_else(String::new, |step| format!(" (waits for {step})"));
            println!("{:<width$}  {}{}", scenario.name, scenario.about, waits_for);
        }
        return;
    }
    let selected = match runner::select(&scenarios, &cli.scenario) {
        Ok(selected) => selected,
        Err(message) => {
            eprintln!("oxploy-e2e: {message}");
            std::process::exit(2);
        }
    };
    let options = match Options::from_env() {
        Ok(options) => options,
        Err(error) => {
            eprintln!("oxploy-e2e: {error}");
            std::process::exit(2);
        }
    };
    let out = Out::stdout();

    if cli.stack {
        std::process::exit(stack::hold(&options, &out).await);
    }

    // One interrupt stops the scenario that runs and tears its environment down; a second ends the runner at once.
    let stop = Arc::new(Notify::new());
    tokio::spawn(watch_signals(stop.clone()));

    let outcomes = runner::run_all(&selected, cli.ignored, &options, &out, &stop).await;
    out.line(runner::final_line(&outcomes));
    std::process::exit(runner::exit_code(&outcomes));
}

async fn watch_signals(stop: Arc<Notify>) {
    signal::signal().await;
    stop.notify_one();
    signal::signal().await;
    std::process::exit(130);
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn the_stack_flag_stands_alone() {
        let parsed = Cli::try_parse_from(["oxploy-e2e", "--stack"]);
        assert!(
            parsed
                .is_ok_and(|cli| cli.stack && cli.scenario.is_empty() && !cli.list && !cli.ignored)
        );
        // A stack is not a scenario, and is not listed or forced like one.
        for args in [
            ["--stack", "smoke"],
            ["smoke", "--stack"],
            ["--stack", "--list"],
            ["--stack", "--ignored"],
        ] {
            let command = std::iter::once("oxploy-e2e").chain(args);
            assert!(Cli::try_parse_from(command).is_err(), "{args:?} was accepted");
        }
    }

    #[test]
    fn without_the_flag_the_scenarios_are_as_before() {
        let parsed = Cli::try_parse_from(["oxploy-e2e", "smoke", "doctor", "--ignored"]);
        assert!(
            parsed
                .is_ok_and(|cli| !cli.stack && cli.scenario == ["smoke", "doctor"] && cli.ignored)
        );
        assert!(
            Cli::try_parse_from(["oxploy-e2e"])
                .is_ok_and(|cli| !cli.stack && cli.scenario.is_empty())
        );
    }
}
