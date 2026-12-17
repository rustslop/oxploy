//! Server security tools on a real systemd host (P11.S03: SRV-006, SRV-008,
//! SRV-009): fail2ban ban/unban changes fail2ban-client status, a bad sshd
//! settings change reverts with access surviving, Oxploy's own key is
//! refused, and login activity/session disconnect read and act on the host.

use std::path::PathBuf;
use std::time::Duration;

use futures_util::future::BoxFuture;
use serde_json::{Value, json};

use super::real_host::{AuthorizedKeysGuard, host_command, local_username, register, sudo_command};
use crate::Failure;
use crate::env::Env;

/// Percent-encode one URL path segment (fingerprints and terminals carry
/// characters such as ':' and '/').
fn encode_segment(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

async fn get_json(env: &Env, api: &crate::api::ApiClient, path: &str) -> Result<Value, Failure> {
    let answer = api.get(path).await?;
    if answer.code() != 200 {
        return Err(env.abort(format!(
            "GET {path} answered {}: {}",
            answer.code(),
            answer.problem()
        )));
    }
    answer.decode().map_err(|error| env.abort(format!("GET {path}: {error}")))
}

/// The scenario.
pub fn run(env: &mut Env) -> BoxFuture<'_, Result<(), Failure>> {
    Box::pin(async move {
        let api = env.api()?;
        env.section("The runner's real host as a remote server");
        let (server_id, _host_key_guard) = register(env, &api, "realsec").await?;

        env.section("fail2ban: configure, ban and unban");
        let before = api.get(&format!("servers/{server_id}/security/fail2ban")).await?;
        env.eq("fail2ban status answers", &before.code(), &200);
        let configured = api
            .send(
                reqwest::Method::PUT,
                &format!("servers/{server_id}/security/fail2ban"),
                Some(
                    json!({
                        "bantime": -1,
                        "findtime": 3600,
                        "maxretry": 5,
                        "ignoreip": []
                    })
                    .to_string(),
                ),
                Duration::from_secs(600),
            )
            .await?;
        env.is(
            "fail2ban configuration is accepted (installing it on a host without it)",
            configured.code() == 200,
            || configured.problem(),
        );
        let mut status = Value::Null;
        let mut active = false;
        for _ in 0..30 {
            let answer = api.get(&format!("servers/{server_id}/security/fail2ban")).await?;
            if answer.code() == 200 {
                status = answer.decode().unwrap_or(Value::Null);
                active = status["installed"] == true && status["active"] == true;
                if active {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        env.is("fail2ban is installed and active", active, || format!("status: {status}"));
        env.is(
            "the manual jail and sshd jail are present",
            status["jails"].as_array().is_some_and(|jails| {
                jails.iter().any(|jail| jail["name"] == "oxploy-manual")
                    && jails.iter().any(|jail| jail["name"] == "sshd")
            }),
            || format!("jails: {}", status["jails"]),
        );
        let test_ip = "203.0.113.45";
        let banned = api
            .post(&format!("servers/{server_id}/security/fail2ban/ban"), json!({ "ip": test_ip }))
            .await?;
        env.is("ban answers 200", banned.code() == 200, || banned.problem());
        let banned_client =
            sudo_command(&["fail2ban-client", "status", "oxploy-manual"]).unwrap_or_default();
        env.is(
            "the ban is in fail2ban-client status oxploy-manual",
            banned_client.contains(test_ip),
            || format!("fail2ban-client said: {banned_client}"),
        );
        let status = get_json(env, &api, &format!("servers/{server_id}/security/fail2ban")).await?;
        env.is(
            "the status answer lists the banned address",
            status["bans"].as_array().is_some_and(|bans| {
                bans.iter().any(|ban| ban["ip"] == test_ip && ban["jail"] == "oxploy-manual")
            }),
            || format!("status: {status}"),
        );
        let own = api
            .post(
                &format!("servers/{server_id}/security/fail2ban/ban"),
                json!({ "ip": "127.0.0.1" }),
            )
            .await?;
        env.is(
            "banning Oxploy's own session address is refused",
            own.code() == 409 || own.code() == 422,
            || format!("{}: {}", own.code(), own.problem()),
        );
        let unbanned = api
            .post(
                &format!("servers/{server_id}/security/fail2ban/unban"),
                json!({ "jail": "oxploy-manual", "ip": test_ip }),
            )
            .await?;
        env.is("unban answers 200", unbanned.code() == 200, || unbanned.problem());
        let unbanned_client =
            sudo_command(&["fail2ban-client", "status", "oxploy-manual"]).unwrap_or_default();
        env.is(
            "the unban is gone from fail2ban-client status oxploy-manual",
            !unbanned_client.contains(test_ip),
            || format!("fail2ban-client said: {unbanned_client}"),
        );

        env.section("sshd: a bad change reverts and Oxploy's key cannot be removed");
        let ssh_before = get_json(env, &api, &format!("servers/{server_id}/security/ssh")).await?;
        let own_fingerprint = ssh_before["authorized_keys"]
            .as_array()
            .and_then(|keys| keys.iter().find(|key| key["used_by_oxploy"] == true))
            .and_then(|key| key["fingerprint"].as_str())
            .map(str::to_owned);
        let Some(own_fingerprint) = own_fingerprint else {
            return Err(
                env.abort(format!("the SSH keys answer did not mark Oxploy's key: {ssh_before}"))
            );
        };
        let removed = api
            .delete(&format!(
                "servers/{server_id}/security/ssh/authorized-keys/{}",
                encode_segment(&own_fingerprint)
            ))
            .await?;
        env.is(
            "removing Oxploy's own key answers 409 naming the reason",
            removed.code() == 409 && removed.problem().contains("key Oxploy uses"),
            || format!("{}: {}", removed.code(), removed.problem()),
        );

        let override_path = "/etc/ssh/sshd_config.d/00-aaa-oxploy-e2e.conf";
        let _ = host_command(
            "sudo",
            &[
                "-n",
                "sh",
                "-c",
                &format!(
                    "mkdir -p /etc/ssh/sshd_config.d && printf 'PasswordAuthentication yes\\n' > {override_path}"
                ),
            ],
        );
        let bad = api
            .send(
                reqwest::Method::PUT,
                &format!("servers/{server_id}/security/ssh/settings"),
                Some(
                    json!({
                        "password_authentication": false,
                        "permit_root_login": "prohibit-password",
                        "max_auth_tries": 4
                    })
                    .to_string(),
                ),
                Duration::from_secs(120),
            )
            .await?;
        let _ = host_command("sudo", &["-n", "rm", "-f", override_path]);
        env.is("an overridden sshd setting is refused as reverted", bad.code() == 409, || {
            format!("{}: {}", bad.code(), bad.problem())
        });
        let ssh_after_bad =
            get_json(env, &api, &format!("servers/{server_id}/security/ssh")).await?;
        env.is(
            "the refused change was reverted and SSH access survives",
            ssh_after_bad["settings"].is_object(),
            || format!("ssh status after revert: {ssh_after_bad}"),
        );

        let original = ssh_before["settings"].clone();
        let valid = api
            .send(
                reqwest::Method::PUT,
                &format!("servers/{server_id}/security/ssh/settings"),
                Some(
                    json!({
                        "password_authentication": false,
                        "permit_root_login": "prohibit-password",
                        "max_auth_tries": 4
                    })
                    .to_string(),
                ),
                Duration::from_secs(120),
            )
            .await?;
        env.is(
            "a valid sshd settings change commits through a new session",
            valid.code() == 200,
            || valid.problem(),
        );
        let ssh_after_valid =
            get_json(env, &api, &format!("servers/{server_id}/security/ssh")).await?;
        env.eq(
            "the committed settings are what sshd applies",
            &ssh_after_valid["settings"]["max_auth_tries"].as_i64().unwrap_or(0),
            &4,
        );
        env.eq(
            "ssh reports the settings are managed by Oxploy",
            &ssh_after_valid["managed_by_oxploy"].as_bool().unwrap_or(false),
            &true,
        );
        if original.is_object() {
            let restore = api
                .send(
                    reqwest::Method::PUT,
                    &format!("servers/{server_id}/security/ssh/settings"),
                    Some(
                        json!({
                            "password_authentication": original["password_authentication"].as_bool().unwrap_or(false),
                            "permit_root_login": original["permit_root_login"].as_str().unwrap_or("prohibit-password"),
                            "max_auth_tries": original["max_auth_tries"].as_i64().unwrap_or(6)
                        })
                        .to_string(),
                    ),
                    Duration::from_secs(120),
                )
                .await?;
            env.is("the original sshd settings are restored", restore.code() == 200, || {
                restore.problem()
            });
        }

        env.section("Sessions, failed logins and disconnect");
        let key_path = env.work_dir().join("session-ed25519");
        let _ = std::fs::remove_file(&key_path);
        host_command(
            "ssh-keygen",
            &["-q", "-t", "ed25519", "-N", "", "-f", &key_path.display().to_string()],
        )?;
        let public_path = PathBuf::from(format!("{}.pub", key_path.display()));
        let public =
            std::fs::read_to_string(&public_path).map_err(|e| Failure::new(e.to_string()))?;
        let authorized_path = env.work_dir().join("home").join(".ssh").join("authorized_keys");
        let _ = authorized_path;
        let home =
            std::env::var_os("HOME").map_or_else(|| PathBuf::from("/home/axent"), PathBuf::from);
        let _session_key_guard =
            AuthorizedKeysGuard::append(home.join(".ssh").join("authorized_keys"), &public)?;
        let user = local_username();
        let mut child = std::process::Command::new("ssh")
            .args([
                "-i",
                &key_path.display().to_string(),
                "-o",
                "StrictHostKeyChecking=no",
                "-o",
                "UserKnownHostsFile=/dev/null",
                "-o",
                "BatchMode=yes",
                "-o",
                "LogLevel=ERROR",
                "-p",
                "22",
                &format!("{user}@127.0.0.1"),
                "sleep",
                "120",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| Failure::new(format!("ssh session did not start: {e}")))?;
        let mut active_terminal: Option<String> = None;
        for _ in 0..30 {
            let activity =
                get_json(env, &api, &format!("servers/{server_id}/security/activity")).await?;
            active_terminal = activity["active_sessions"].as_array().and_then(|sessions| {
                sessions
                    .iter()
                    .find(|session| {
                        session["user"] == user
                            && session["terminal"].as_str().is_some_and(|terminal| {
                                terminal.starts_with("pts") || terminal.starts_with("tty")
                            })
                    })
                    .and_then(|session| session["terminal"].as_str().map(str::to_owned))
            });
            if active_terminal.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        env.is("an active SSH session is listed in activity", active_terminal.is_some(), || {
            format!("active sessions: {active_terminal:?}")
        });
        if let Some(terminal) = active_terminal {
            let disconnected = api
                .post(
                    &format!(
                        "servers/{server_id}/security/sessions/{}/disconnect",
                        encode_segment(&terminal)
                    ),
                    json!({}),
                )
                .await?;
            env.is("disconnect answers 200", disconnected.code() == 200, || disconnected.problem());
            let mut gone = false;
            for _ in 0..20 {
                let activity =
                    get_json(env, &api, &format!("servers/{server_id}/security/activity")).await?;
                gone = !activity["active_sessions"]
                    .as_array()
                    .is_some_and(|sessions| sessions.iter().any(|s| s["terminal"] == terminal));
                if gone {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            env.is("the disconnected session leaves active sessions", gone, || {
                "the terminal is still listed".to_owned()
            });
        }
        let _ = child.kill();
        let _ = child.wait();

        let _ = std::process::Command::new("ssh")
            .args([
                "-i",
                &key_path.display().to_string(),
                "-o",
                "StrictHostKeyChecking=no",
                "-o",
                "UserKnownHostsFile=/dev/null",
                "-o",
                "BatchMode=yes",
                "-o",
                "LogLevel=ERROR",
                "-o",
                "PreferredAuthentications=publickey",
                "-p",
                "22",
                "oxploy-no-such-user@127.0.0.1",
                "true",
            ])
            .output();
        let mut failed_seen = false;
        let mut activity = Value::Null;
        for _ in 0..20 {
            activity =
                get_json(env, &api, &format!("servers/{server_id}/security/activity")).await?;
            failed_seen = activity["failed_logins"]
                .as_array()
                .is_some_and(|sources| sources.iter().any(|source| source["ip"] == "127.0.0.1"));
            if failed_seen {
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        env.is(
            "a failed login is counted from the host journal",
            failed_seen
                && activity["failed_logins_total"].as_u64().unwrap_or(0) >= 1
                && activity["failed_logins_window"] == "24h",
            || format!("activity: {activity}"),
        );
        Ok(())
    })
}
