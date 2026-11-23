//! The E2E runner: `oxploy-e2e [SCENARIO]...`.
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
use tokio::sync::Notify;

#[derive(Parser)]
#[command(
    name = "oxploy-e2e",
    version,
    about = "Run Oxploy end to end on a throwaway Docker-in-Docker host"
)]
struct Cli {
    /// The scenarios to run. All of them when none is named.
    scenario: Vec<String>,

    /// List the scenarios and exit.
    #[arg(long)]
    list: bool,

    /// Also run the scenarios that wait for another plan step. They are
    /// expected to fail until that step is done.
    #[arg(long)]
    ignored: bool,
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

    // One interrupt stops the scenario that runs and tears its environment down; a second ends the runner at once.
    let stop = Arc::new(Notify::new());
    tokio::spawn(watch_signals(stop.clone()));

    let out = Out::stdout();
    let outcomes = runner::run_all(&selected, cli.ignored, &options, &out, &stop).await;
    out.line(runner::final_line(&outcomes));
    std::process::exit(runner::exit_code(&outcomes));
}

async fn watch_signals(stop: Arc<Notify>) {
    interrupt().await;
    stop.notify_one();
    interrupt().await;
    std::process::exit(130);
}

/// Resolve at the next Ctrl-C or SIGTERM.
async fn interrupt() {
    #[cfg(unix)]
    {
        let terminate = async {
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(mut signal) => {
                    signal.recv().await;
                }
                Err(_) => std::future::pending::<()>().await,
            }
        };
        // Both arms are cancel safe: a signal that arrives while nothing waits for it stays queued.
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            () = terminate => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
