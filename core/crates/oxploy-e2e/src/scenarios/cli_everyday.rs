//! The everyday CLI (PLT-024, P16.S07): login through the browser-approval
//! flow, then list, deploy, logs, exec and ssh against this panel, signed
//! in with the key the login saved.

use std::process::Stdio;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use super::steps::{deploy, image_app, project};
use crate::Failure;
use crate::env::Env;

/// An nginx image: it has a shell and the usual commands, which the
/// throwaway whoami image does not.
const IMAGE: &str = "nginx:1.27-alpine";

fn stdout_of(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_tail(output: &std::process::Output) -> String {
    let text = String::from_utf8_lossy(&output.stderr).into_owned();
    text.lines().rev().take(3).collect::<Vec<_>>().join(" | ")
}

fn user_code_in(text: &str) -> Option<String> {
    let at = text.find("\"user_code\"")?;
    let rest = &text[at..];
    let colon = rest.find(':')?;
    let rest = &rest[colon..];
    let open = rest.find('"')?;
    let rest = &rest[open + 1..];
    let end = rest.find('"')?;
    let code = &rest[..end];
    (!code.is_empty()).then(|| code.to_owned())
}

async fn run_cli(env: &Env, home: &str, args: &[&str]) -> Result<std::process::Output, Failure> {
    env.product_output(args, &[("HOME", home)]).await
}

/// Every everyday command against the panel, signed in as the login left it.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        let project = project(env, &api, "cli").await?;
        let app = image_app(env, &api, &project, "cliapp", IMAGE).await?;
        let status = deploy(env, &api, &app).await?;
        if status != "done" {
            return Err(env.abort(format!("the app deploys before the CLI drives it: {status}")));
        }
        env.pass("the app deploys before the CLI drives it");
        let _ = env.wait_service(&app.service(), "1/1", 15).await?;

        env.section("Login");
        let home = env.work_dir().join("cli-home");
        std::fs::create_dir_all(home.join(".config"))?;
        let home_text = home.to_string_lossy().into_owned();
        let server = env.url();
        let mut login = env
            .product_command(
                &[
                    "login",
                    "--server",
                    &server,
                    "--no-browser",
                    "--json",
                    "--timeout-secs",
                    "300",
                    "--scopes",
                    "read,write,deploy",
                ],
                &[("HOME", &home_text)],
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let Some(stderr) = login.stderr.take() else {
            return Err(Failure::new("oxploy login was started without a stderr pipe"));
        };
        let Some(mut login_stdout) = login.stdout.take() else {
            return Err(Failure::new("oxploy login was started without a stdout pipe"));
        };
        let login_stdout_buf = std::sync::Arc::new(tokio::sync::Mutex::new(String::new()));
        {
            let buf = login_stdout_buf.clone();
            tokio::spawn(async move {
                let mut chunk = [0u8; 4096];
                loop {
                    match login_stdout.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.lock().await.push_str(&String::from_utf8_lossy(&chunk[..n])),
                    }
                }
            });
        }
        let mut lines = BufReader::new(stderr).lines();
        let heard_buf = std::sync::Arc::new(tokio::sync::Mutex::new(String::new()));
        let mut code: Option<String> = None;
        for _ in 0..80 {
            match tokio::time::timeout(Duration::from_secs(5), lines.next_line()).await {
                Ok(Ok(Some(line))) => {
                    {
                        let mut heard = heard_buf.lock().await;
                        heard.push_str(&line);
                        heard.push('\n');
                    }
                    let heard_now = heard_buf.lock().await.clone();
                    if let Some(found) = user_code_in(&heard_now) {
                        code = Some(found);
                        break;
                    }
                }
                Ok(Ok(None)) => break,
                Ok(Err(e)) => return Err(Failure::new(format!("reading the login prompt: {e}"))),
                Err(_) => {}
            }
        }
        {
            let buf = heard_buf.clone();
            tokio::spawn(async move {
                while let Ok(Some(line)) = lines.next_line().await {
                    let mut heard = buf.lock().await;
                    heard.push_str(&line);
                    heard.push('\n');
                }
            });
        }
        let Some(code) = code else {
            let _ = login.kill().await;
            let heard = heard_buf.lock().await.clone();
            return Err(Failure::new(format!(
                "oxploy login never printed a user code; it said: {}",
                heard.lines().rev().take(3).collect::<Vec<_>>().join(" | ")
            )));
        };
        let approval = api
            .post("auth/cli/approve", json!({"user_code": code}))
            .await
            .map_err(|e| Failure::new(format!("approving the sign-in request: {e}")))?;
        super::steps::accepted("the sign-in request is approved", &approval)?;
        let approval_body: Value = approval.decode().unwrap_or(Value::Null);
        if approval_body["ok"] != json!(true) {
            return Err(env.abort(format!("the approval did not take effect: {approval_body}")));
        }
        env.pass("the sign-in request is approved");
        let login_wait = tokio::time::timeout(Duration::from_secs(330), login.wait()).await;
        let login_status = match login_wait {
            Ok(Ok(status)) => status,
            Ok(Err(e)) => return Err(Failure::new(format!("waiting for oxploy login: {e}"))),
            Err(_) => {
                let heard = heard_buf.lock().await.clone();
                return Err(Failure::new(format!(
                    "oxploy login did not finish after approval; it said: {}",
                    heard.lines().rev().take(3).collect::<Vec<_>>().join(" | ")
                )));
            }
        };
        let login_stdout_text = login_stdout_buf.lock().await.clone();
        let heard_text = heard_buf.lock().await.clone();
        env.is("oxploy login ends once approved", login_status.success(), || {
            format!(
                "exit {:?}; stdout: {login_stdout_text}; stderr tail: {}",
                login_status.code(),
                heard_text.lines().rev().take(3).collect::<Vec<_>>().join(" | ")
            )
        });
        let saved_path = home.join(".config/oxploy/config.json");
        let saved_text = std::fs::read_to_string(&saved_path).map_err(|e| {
            Failure::new(format!("the login saved its key at {}: {e}", saved_path.display()))
        })?;
        let saved: Value = serde_json::from_str(&saved_text)
            .map_err(|e| Failure::new(format!("the saved login is not JSON: {e}")))?;
        env.is(
            "the saved login holds a key for this panel",
            saved["api_key"].as_str().is_some_and(|key| !key.is_empty())
                && saved["server"].as_str().is_some_and(|s| s == server.trim_end_matches('/')),
            || "saved login does not name this panel with a key".to_string(),
        );

        env.section("List");
        let out = run_cli(env, &home_text, &["list", "--server", &server, "--json"]).await?;
        env.is("oxploy list --json ends well", out.status.success(), || stderr_tail(&out));
        let listed: Value = serde_json::from_str(&stdout_of(&out)).unwrap_or(Value::Null);
        let listed_ids: Vec<&str> = listed
            .as_array()
            .map_or_default(|items| items.iter().filter_map(|i| i["id"].as_str()).collect());
        env.is("oxploy list names the app", listed_ids.contains(&app.id.as_str()), || {
            stdout_of(&out)
        });

        env.section("Deploy");
        let out =
            run_cli(env, &home_text, &["deploy", &app.id, "--server", &server, "--json"]).await?;
        env.is("oxploy deploy --json ends well", out.status.success(), || stderr_tail(&out));
        let deployed: Value = serde_json::from_str(&stdout_of(&out)).unwrap_or(Value::Null);
        env.is(
            "oxploy deploy queues the app",
            deployed["deployments"][0]["resource_id"].as_str() == Some(app.id.as_str()),
            || stdout_of(&out),
        );
        let _ = env.wait_deploy(crate::api::DeploymentKind::Application, &app.id, 30).await?;

        env.section("Logs");
        let out = run_cli(env, &home_text, &["logs", &app.id, "--server", &server]).await?;
        env.is("oxploy logs ends well", out.status.success(), || stderr_tail(&out));
        let logs = stdout_of(&out).to_lowercase();
        env.is("oxploy logs shows what the app wrote", logs.contains("nginx"), || stdout_of(&out));

        env.section("Exec");
        let out =
            run_cli(env, &home_text, &["exec", &app.id, "--server", &server, "--", "ls", "/"])
                .await?;
        env.is("oxploy exec -- ls ends well", out.status.success(), || stderr_tail(&out));
        let listing = stdout_of(&out);
        env.is(
            "oxploy exec ran ls in the container",
            listing.contains("bin") || listing.contains("etc"),
            || listing.clone(),
        );

        env.section("Ssh");
        let mut ssh = env
            .product_command(&["ssh", &app.id, "--server", &server], &[("HOME", &home_text)])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut ssh_in = ssh
            .stdin
            .take()
            .ok_or_else(|| Failure::new("oxploy ssh was started without a stdin pipe"))?;
        let mut ssh_out = ssh
            .stdout
            .take()
            .ok_or_else(|| Failure::new("oxploy ssh was started without a stdout pipe"))?;
        let shell_buf = std::sync::Arc::new(tokio::sync::Mutex::new(String::new()));
        {
            let buf = shell_buf.clone();
            tokio::spawn(async move {
                let mut chunk = [0u8; 4096];
                loop {
                    match ssh_out.read(&mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.lock().await.push_str(&String::from_utf8_lossy(&chunk[..n])),
                    }
                }
            });
        }
        // The shell prints its prompt and asks where the cursor is (DSR):
        // typing before the prompt is lost, and the query wants an answer
        // shaped like a cursor position before the command line is read.
        let prompt_buf = shell_buf.clone();
        let prompt_seen = env
            .wait_for(30, Duration::from_secs(1), || {
                let prompt_buf = prompt_buf.clone();
                async move { prompt_buf.lock().await.contains("/ #") }
            })
            .await;
        let _ = ssh_in.write_all(b"\x1b[1;1R").await;
        let _ = ssh_in.write_all(b"echo hello-from-ssh\n").await;
        let echo_buf = shell_buf.clone();
        let echoed = env
            .wait_for(30, Duration::from_secs(1), || {
                let echo_buf = echo_buf.clone();
                async move { echo_buf.lock().await.contains("hello-from-ssh") }
            })
            .await;
        let _ = ssh_in.write_all(b"exit\n").await;
        let _ = ssh_in.shutdown().await;
        let _ = tokio::time::timeout(Duration::from_secs(60), ssh.wait()).await;
        let shell = shell_buf.lock().await.clone();
        env.is("oxploy ssh opens a shell in the container", prompt_seen && echoed, || {
            format!("prompt_seen={prompt_seen} echoed={echoed} stdout: {shell}")
        });
        Ok(())
    })
}
