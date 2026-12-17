//! A remote server row for the host the e2e runner runs on (P11).
//!
//! Its systemd, sshd and package manager are the real host, unlike the Alpine
//! DinD node B used by the two-node topology.

use std::path::PathBuf;
use std::time::Duration;

use super::steps::{accepted, project};
use crate::Failure;
use crate::api::{ApiClient, CreateServer, GenerateSshKey, Id, SshKey};
use crate::env::Env;

/// The key appended to authorized_keys while a scenario runs; Drop puts the
/// file back as it was.
#[derive(Debug)]
pub struct AuthorizedKeysGuard {
    path: PathBuf,
    original: Option<Vec<u8>>,
}

impl AuthorizedKeysGuard {
    /// Append one public key line, keeping the original bytes for Drop.
    ///
    /// # Errors
    ///
    /// When the file cannot be read or written.
    pub fn append(path: PathBuf, public_key: &str) -> Result<Self, Failure> {
        let original = std::fs::read(&path).ok();
        let mut content = original.clone().unwrap_or_default();
        if !content.is_empty() && !content.ends_with(b"\n") {
            content.push(b'\n');
        }
        content.extend_from_slice(public_key.trim().as_bytes());
        content.push(b'\n');
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Failure::new(e.to_string()))?;
        }
        std::fs::write(&path, content).map_err(|e| Failure::new(e.to_string()))?;
        Ok(Self { path, original })
    }
}

impl Drop for AuthorizedKeysGuard {
    fn drop(&mut self) {
        if let Some(original) = &self.original {
            let _ = std::fs::write(&self.path, original);
        } else {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The home directory of the user the runner runs as.
fn home_dir() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/home/axent"), PathBuf::from)
}

/// The login name of the runner's own user.
pub fn local_username() -> String {
    std::process::Command::new("id")
        .arg("-un")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "axent".to_owned())
}

/// Run a command on the runner's host with sudo (passwordless in the test bed
/// and on GitHub's runner).
pub fn host_command(program: &str, args: &[&str]) -> Result<String, Failure> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| Failure::new(format!("{program} did not run: {e}")))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    if !output.status.success() {
        return Err(Failure::new(format!(
            "{program} {} failed ({}): {}",
            args.join(" "),
            output.status,
            text.trim()
        )));
    }
    Ok(text)
}

/// Run a command with sudo -n, returning stdout+stderr without failing on a
/// non-zero status (callers assert what the output says).
pub fn sudo_command(args: &[&str]) -> Result<String, Failure> {
    let output = std::process::Command::new("sudo")
        .arg("-n")
        .args(args)
        .output()
        .map_err(|e| Failure::new(format!("sudo did not run: {e}")))?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(text)
}

/// Register the machine the runner runs on as a remote server through the API.
///
/// The caller may keep the returned guard alive for the scenario's lifetime;
/// when it drops the appended key is removed from authorized_keys.
///
/// # Errors
///
/// When the organization, key or server row could not be made, or the host's
/// SSH server did not accept Oxploy's generated key.
pub async fn register(
    env: &mut Env,
    api: &ApiClient,
    name: &str,
) -> Result<(String, AuthorizedKeysGuard), Failure> {
    let _project = project(env, api, name).await?;
    let orgs =
        api.organizations().await.map_err(|e| Failure::new(format!("organizations: {e}")))?;
    let org_id = env.need(
        "an organization for the real host server",
        orgs.data.into_iter().find(|org| !org.id.is_empty()).map(|org| org.id),
    )?;
    let made = api
        .post_typed(
            "ssh-keys/generate",
            &GenerateSshKey { name: format!("{name}-key"), organization_id: Some(org_id.clone()) },
        )
        .await
        .map_err(|e| Failure::new(format!("generate key: {e}")))?;
    accepted("generate a key for the real host", &made)?;
    let key: SshKey = made.decode().map_err(|e| Failure::new(format!("ssh key: {e}")))?;
    let authorized_path = home_dir().join(".ssh").join("authorized_keys");
    let guard = AuthorizedKeysGuard::append(authorized_path, &key.public_key)?;
    let username = local_username();
    let registered = api
        .post_typed(
            "servers",
            &CreateServer {
                name: name.to_owned(),
                ip_address: "127.0.0.1".to_owned(),
                port: Some(22),
                username,
                ssh_key_id: Some(key.id),
                organization_id: org_id,
                jump_server_id: None,
            },
        )
        .await
        .map_err(|e| Failure::new(format!("register server: {e}")))?;
    accepted("register the real host as a server", &registered)?;
    let server: Id = registered.decode().map_err(|e| Failure::new(format!("server id: {e}")))?;
    if server.id.is_empty() {
        return Err(Failure::new("the server row has no id"));
    }
    let ssh = api
        .send(
            reqwest::Method::GET,
            &format!("servers/{}/security/ssh", server.id),
            None,
            Duration::from_secs(60),
        )
        .await
        .map_err(|e| Failure::new(format!("read ssh settings: {e}")))?;
    env.is("the real host accepts Oxploy's generated SSH key", ssh.code() == 200, || {
        format!("ssh security answered {}: {}", ssh.code(), ssh.problem())
    });
    if ssh.code() != 200 {
        return Err(Failure::new(format!(
            "the real host did not accept the generated key: {}",
            ssh.problem()
        )));
    }
    Ok((server.id, guard))
}
