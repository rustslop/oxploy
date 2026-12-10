//! `oxploy login`: a sign-in approved in a browser (IAM-036).
//!
//! On the shape of the OAuth 2.0 device authorization grant (RFC 8628): the
//! CLI starts a request, shows a link and a short code, and polls until the
//! person approves or denies it in a signed-in browser. An approved request
//! hands over an API key once. A request nobody answers runs out, and so
//! does the wait of the CLI.
//!
//! Both requests go through the client of the OpenAPI document (P16.S07).

// A CLI reports on stderr by design; the deny lints otherwise stay enforced.
#![allow(clippy::print_stderr)]

use anyhow::{Context, Result, bail};
use clap::Args;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

use crate::client::generated::operations as ops;
use crate::client::generated::schemas;
use crate::client::{Client, normalized, save_login};

#[derive(Args, Debug)]
pub struct LoginArgs {
    /// The panel to sign in to, such as https://panel.example.com
    #[arg(long)]
    pub server: String,
    /// What the approval page shows is asking. Defaults to `oxploy on <os>`.
    #[arg(long)]
    pub device_name: Option<String>,
    /// What the key may do: `read`, `read:sensitive`, `write`, `deploy` or
    /// `root`, comma-separated. Defaults to `read`.
    #[arg(long, value_delimiter = ',')]
    pub scopes: Option<Vec<String>>,
    /// How many days the key lasts. Defaults to 30.
    #[arg(long)]
    pub expires_in_days: Option<i32>,
    /// Print the link only; do not try to open a browser.
    #[arg(long)]
    pub no_browser: bool,
    /// Seconds to wait for the approval before giving up. Defaults to 600.
    #[arg(long, default_value_t = 600)]
    pub timeout_secs: u64,
    /// Print the key and where it is saved as one JSON object.
    ///
    /// The link to approve with goes to stderr.
    #[arg(long)]
    pub json: bool,
}

/// What `POST /auth/cli/poll` answers. The document types the answer only as
/// an object, so it is read here.
#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Polled {
    /// Nobody has answered yet.
    Pending,
    /// Approved: the key, this once.
    Approved { key: String, key_id: String, name: Option<String>, expires_at: Option<String> },
}

fn seconds(value: i64) -> Duration {
    Duration::from_secs(u64::try_from(value.max(1)).unwrap_or(1))
}

/// Open `url` in the browser of this machine, and say so when none can be.
fn open_browser(url: &str) {
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let opened = tokio::process::Command::new(program).arg(url).spawn().is_ok();
    if !opened {
        println!("No browser could be opened: open the link yourself.");
    }
}

/// Run `oxploy login`.
///
/// # Errors
///
/// When the panel cannot be reached or refuses, when the person denies, when
/// the request runs out, or when the key cannot be saved.
pub async fn run(args: LoginArgs) -> Result<()> {
    let server = normalized(&args.server);
    let client = Client::anonymous(&server)?;
    let device_name =
        args.device_name.unwrap_or_else(|| format!("oxploy on {}", std::env::consts::OS));

    // The document types the request only as an object, so it is written here.
    let started: schemas::CliStartResponse = client
        .call(
            ops::PostAuthCliStart,
            (),
            (),
            json!({
                "device_name": device_name,
                "scopes": args.scopes,
                "expires_in_days": args.expires_in_days,
            }),
        )
        .await?;

    let ask = json!({
        "verification_url": started.verification_url,
        "user_code": started.user_code,
        "expires_in": started.expires_in,
    });
    if args.json {
        eprintln!("{ask}");
    } else {
        println!("Sign in to {server}: approve \"{device_name}\" in a browser.");
        println!(
            "  Open {}, or enter the code {} on that page.",
            started.verification_url, started.user_code
        );
    }
    if !args.no_browser {
        open_browser(&started.verification_url);
    }

    let wait = seconds(started.interval);
    let asked = i64::try_from(args.timeout_secs).unwrap_or(i64::MAX);
    let budget = seconds(asked.min(started.expires_in));
    let deadline = tokio::time::Instant::now() + budget;
    loop {
        tokio::time::sleep(wait).await;
        if tokio::time::Instant::now() >= deadline {
            bail!("no approval came in time: the sign-in request has run out");
        }
        let polled: Value = client
            .call(
                ops::PostAuthCliPoll,
                (),
                (),
                schemas::CliPollRequest { device_code: started.device_code.clone() },
            )
            .await?;
        match serde_json::from_value::<Polled>(polled)
            .context("the panel answered something that is not a sign-in status")?
        {
            Polled::Pending => {}
            Polled::Approved { key, key_id, name, expires_at } => {
                let path = save_login(&server, &key, &key_id)?;
                let until = expires_at
                    .as_deref()
                    .map_or_else(String::new, |at| format!(", which runs out at {at}"));
                if args.json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&json!({
                            "server": server,
                            "key_id": key_id,
                            "name": name,
                            "expires_at": expires_at,
                            "config_path": path.display().to_string(),
                        }))?
                    );
                } else {
                    let what = name.as_ref().map_or_else(
                        || "a CLI key".to_owned(),
                        |name| format!("the key \"{name}\""),
                    );
                    println!("Signed in to {server} with {what}{until}.");
                    println!("The key is saved to {}.", path.display());
                }
                return Ok(());
            }
        }
    }
}
