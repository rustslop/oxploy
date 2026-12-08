//! `oxploy login`: a sign-in approved in a browser (IAM-036).
//!
//! On the shape of the OAuth 2.0 device authorization grant (RFC 8628): the
//! CLI starts a request, shows a link and a short code, and polls until the
//! person approves or denies it in a signed-in browser. An approved request
//! hands over an API key once. A request nobody answers runs out, and so
//! does the wait of the CLI.
use anyhow::{Context, Result, bail};
use clap::Args;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

/// The file the key is saved to: `config.json` under `~/.config/oxploy`.
fn config_path() -> std::path::PathBuf {
    std::env::home_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("."))
        .join(".config")
        .join("oxploy")
        .join("config.json")
}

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
}

/// What `POST /auth/cli/start` answers.
#[derive(Deserialize)]
struct Started {
    device_code: String,
    user_code: String,
    verification_url: String,
    expires_in: i64,
    interval: i64,
}

/// What `POST /auth/cli/poll` answers.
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

/// The problem+json the panel answered, as the error of this command.
async fn problem(response: reqwest::Response) -> anyhow::Error {
    let status = response.status();
    let detail = response
        .json::<serde_json::Value>()
        .await
        .ok()
        .and_then(|body| {
            body.get("detail").and_then(|detail| detail.as_str()).map(ToOwned::to_owned)
        })
        .unwrap_or_default();
    anyhow::anyhow!("the panel answered {status}: {detail}")
}

/// Open `url` in the browser of this machine, and say so when none can be.
fn open_browser(url: &str) {
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let opened = tokio::process::Command::new(program).arg(url).spawn().is_ok();
    if !opened {
        println!("No browser could be opened: open the link yourself.");
    }
}

/// Save the key where later commands of the CLI read it, readable by its owner only.
fn save(server: &str, key: &str, key_id: &str) -> Result<std::path::PathBuf> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("could not make {}", parent.display()))?;
    }
    let saved = json!({ "server": server, "api_key": key, "key_id": key_id });
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file =
        options.open(&path).with_context(|| format!("could not open {}", path.display()))?;
    let text = serde_json::to_string_pretty(&saved).context("could not write the login as JSON")?;
    std::io::Write::write_all(&mut file, text.as_bytes())
        .with_context(|| format!("could not write {}", path.display()))?;
    Ok(path)
}

/// Run `oxploy login`.
///
/// # Errors
///
/// When the panel cannot be reached or refuses, when the person denies, when
/// the request runs out, or when the key cannot be saved.
pub async fn run(args: LoginArgs) -> Result<()> {
    let server = args.server.trim_end_matches('/').to_owned();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .context("could not make an HTTP client")?;
    let device_name =
        args.device_name.unwrap_or_else(|| format!("oxploy on {}", std::env::consts::OS));

    let response = http
        .post(format!("{server}/api/v1/auth/cli/start"))
        .json(&json!({
            "device_name": device_name,
            "scopes": args.scopes,
            "expires_in_days": args.expires_in_days,
        }))
        .send()
        .await
        .context("could not reach the panel")?;
    if !response.status().is_success() {
        return Err(problem(response).await);
    }
    let started: Started = response
        .json()
        .await
        .context("the panel answered something that is not a sign-in request")?;

    println!("Sign in to {server}: approve \"{device_name}\" in a browser.");
    println!(
        "  Open {}, or enter the code {} on that page.",
        started.verification_url, started.user_code
    );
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
        let response = http
            .post(format!("{server}/api/v1/auth/cli/poll"))
            .json(&json!({ "device_code": started.device_code }))
            .send()
            .await
            .context("could not reach the panel")?;
        if !response.status().is_success() {
            return Err(problem(response).await);
        }
        match response
            .json::<Polled>()
            .await
            .context("the panel answered something that is not a sign-in status")?
        {
            Polled::Pending => {}
            Polled::Approved { key, key_id, name, expires_at } => {
                let path = save(&server, &key, &key_id)?;
                let until = expires_at.map_or_default(|at| format!(", which runs out at {at}"));
                match name {
                    Some(name) => println!("Signed in to {server} with the key \"{name}\"{until}."),
                    None => println!("Signed in to {server} with a CLI key{until}."),
                }
                println!("The key is saved to {}.", path.display());
                return Ok(());
            }
        }
    }
}
