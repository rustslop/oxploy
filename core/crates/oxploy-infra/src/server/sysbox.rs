//! Per-server Sysbox runtime detection and installation (RUN-030, P04.S06).
//!
//! Adapted from Coolify's Apache-2.0 `InstallSysbox.php` action (see `NOTICE`).
//! Installs the pinned Sysbox `.deb` package on Debian/Ubuntu servers while
//! preserving existing Docker bridge `bip` and `default-address-pools` in
//! `/etc/docker/daemon.json` so Docker reloads without restarting running
//! containers.

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::InfraError;
use crate::process::ProcessExecutor;
use crate::server::ServerContext;

/// Docker OCI runtime name registered by Sysbox.
pub const SYSBOX_RUNTIME: &str = oxploy_domain::container_options::SYSBOX_RUNTIME_NAME;

/// Pinned Sysbox CE release version.
pub const SYSBOX_VERSION: &str = "0.7.1";

/// Pinned SHA-256 checksum for `sysbox-ce_0.7.1.linux_amd64.deb`.
pub const SYSBOX_SHA256_AMD64: &str =
    "9d6d5484f980d0a17f86c492c1262015c2afb66280bdb97215b79fde6a0261c5";

/// Pinned SHA-256 checksum for `sysbox-ce_0.7.1.linux_arm64.deb`.
pub const SYSBOX_SHA256_ARM64: &str =
    "04ca894ae0b53f0fa54eaacc173ce40363c9a95ea5450f773716a84ef650a69b";

/// Minimum Linux kernel version (major, minor) required for ID-mapped mounts.
const MIN_KERNEL: (u32, u32) = (5, 12);

/// Docker daemon configuration file path.
const DAEMON_CONFIG_PATH: &str = "/etc/docker/daemon.json";

/// Status of Sysbox on a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SysboxStatus {
    /// Whether `sysbox-runc` is active and registered in Docker.
    pub installed: bool,
    /// Runtime name (`sysbox-runc`).
    pub runtime: String,
    /// Detected registered Docker runtimes (empty when services/FUSE3 are missing).
    pub detected_runtimes: Vec<String>,
}

/// Result of installing Sysbox on a server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SysboxInstallResult {
    /// Whether Sysbox is installed and verified active after the run.
    pub installed: bool,
    /// Runtime name (`sysbox-runc`).
    pub runtime: String,
    /// Sysbox version installed.
    pub version: String,
    /// Target Debian architecture (`amd64` or `arm64`).
    pub architecture: String,
    /// Detected Linux kernel release string.
    pub kernel: String,
    /// Combined installer stdout/stderr output.
    pub output: String,
}

/// Shell command that prints registered Docker runtimes only when `sysbox-mgr`,
/// `sysbox-fs`, and `fusermount3` are all present and active.
#[must_use]
pub const fn installed_check_command() -> &'static str {
    "systemctl is-active --quiet sysbox-mgr sysbox-fs && test -x /usr/bin/fusermount3 && docker info --format '{{range $name, $runtime := .Runtimes}}{{$name}} {{end}}'"
}

/// Return `true` when the Linux kernel release string (e.g. `"6.1.0-18-amd64"`)
/// is at least 5.12.
#[must_use]
pub fn is_kernel_supported(kernel: &str) -> bool {
    let mut parts = kernel.trim().split('.');
    let Some(major_s) = parts.next() else {
        return false;
    };
    let Some(minor_raw) = parts.next() else {
        return false;
    };
    let minor_digits: String = minor_raw.chars().take_while(char::is_ascii_digit).collect();
    let Ok(major) = major_s.parse::<u32>() else {
        return false;
    };
    let Ok(minor) = minor_digits.parse::<u32>() else {
        return false;
    };
    (major, minor) >= MIN_KERNEL
}

/// Return the pinned SHA-256 checksum for a supported Debian architecture.
///
/// # Errors
///
/// Returns [`InfraError::OperationFailed`] for unsupported architectures.
pub fn checksum_for_arch(arch: &str) -> Result<&'static str, InfraError> {
    match arch.trim() {
        "amd64" => Ok(SYSBOX_SHA256_AMD64),
        "arm64" => Ok(SYSBOX_SHA256_ARM64),
        other => Err(InfraError::OperationFailed(format!(
            "Sysbox packages are not available for the '{other}' architecture (supported: amd64, arm64)"
        ))),
    }
}

fn docker_default_address_pools() -> serde_json::Value {
    let mut pools = Vec::with_capacity(16);
    for octet in 17..=31 {
        pools.push(serde_json::json!({
            "base": format!("172.{octet}.0.0/16"),
            "size": 16
        }));
    }
    pools.push(serde_json::json!({
        "base": "192.168.0.0/16",
        "size": 20
    }));
    serde_json::Value::Array(pools)
}

/// Ensure `/etc/docker/daemon.json` contains both `"bip"` and
/// `"default-address-pools"`, returning the updated JSON text or `None` when
/// both keys are already set.
///
/// `bridge` is `"<gateway> <subnet>"` from `docker network inspect bridge`
/// (for example `"172.17.0.1 172.17.0.0/16"`).
///
/// # Errors
///
/// Returns [`InfraError::OperationFailed`] if the existing `daemon.json` is not
/// a valid JSON object or the bridge address cannot be parsed.
pub fn daemon_config_with_network_settings(
    current_config: Option<&str>,
    bridge: &str,
) -> Result<Option<String>, InfraError> {
    let mut obj = match current_config.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => match serde_json::from_str::<serde_json::Value>(raw) {
            Ok(serde_json::Value::Object(map)) => map,
            _ => {
                return Err(InfraError::OperationFailed(format!(
                    "{DAEMON_CONFIG_PATH} is not a valid JSON object; fix it before installing Sysbox"
                )));
            }
        },
        None => serde_json::Map::new(),
    };

    let has_bip = obj.get("bip").is_some_and(|v| !v.is_null() && v.as_str() != Some(""));
    let has_pools = obj
        .get("default-address-pools")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|a| !a.is_empty());

    if has_bip && has_pools {
        return Ok(None);
    }

    if !has_bip {
        let mut tokens = bridge.split_whitespace();
        let Some(gateway) = tokens.next() else {
            return Err(InfraError::OperationFailed(
                "could not read the default Docker bridge gateway and subnet".to_owned(),
            ));
        };
        let Some(subnet) = tokens.next() else {
            return Err(InfraError::OperationFailed(
                "could not read the default Docker bridge subnet".to_owned(),
            ));
        };
        let Some((_, prefix)) = subnet.split_once('/') else {
            return Err(InfraError::OperationFailed(format!(
                "invalid Docker bridge subnet '{subnet}'"
            )));
        };
        if gateway.parse::<std::net::Ipv4Addr>().is_err()
            || prefix.parse::<u8>().ok().is_none_or(|p| p > 32)
        {
            return Err(InfraError::OperationFailed(format!(
                "could not parse Docker bridge address '{bridge}'"
            )));
        }
        obj.insert("bip".to_owned(), serde_json::Value::String(format!("{gateway}/{prefix}")));
    }

    if !has_pools {
        obj.insert("default-address-pools".to_owned(), docker_default_address_pools());
    }

    let mut rendered = serde_json::to_string_pretty(&serde_json::Value::Object(obj))
        .map_err(|e| InfraError::OperationFailed(format!("failed to serialize daemon.json: {e}")))?;
    rendered.push('\n');
    Ok(Some(rendered))
}

/// Build the ordered shell steps that install and verify Sysbox on a
/// Debian/Ubuntu host.
///
/// # Errors
///
/// Returns [`InfraError::OperationFailed`] if `architecture` is unsupported.
pub fn install_commands(
    architecture: &str,
    daemon_config: Option<&str>,
) -> Result<Vec<String>, InfraError> {
    let arch = architecture.trim();
    let checksum = checksum_for_arch(arch)?;
    let package = format!("/tmp/sysbox-ce_{SYSBOX_VERSION}_{arch}.deb");
    let url = format!(
        "https://github.com/nestybox/sysbox/releases/download/v{SYSBOX_VERSION}/sysbox-ce_{SYSBOX_VERSION}.linux_{arch}.deb"
    );
    let apt = "DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=300";

    let mut cmds = vec![format!("echo 'Installing Sysbox {SYSBOX_VERSION}.'")];
    if let Some(cfg) = daemon_config {
        let encoded = base64::engine::general_purpose::STANDARD.encode(cfg.as_bytes());
        cmds.push(format!(
            "echo 'Saving current Docker network settings in {DAEMON_CONFIG_PATH} so Docker reloads without restarting containers.'"
        ));
        cmds.push("mkdir -p /etc/docker".to_owned());
        cmds.push(format!(
            "cp {DAEMON_CONFIG_PATH} {DAEMON_CONFIG_PATH}.before-sysbox 2>/dev/null || true"
        ));
        cmds.push(format!("echo '{encoded}' | base64 -d | tee {DAEMON_CONFIG_PATH} > /dev/null"));
    }

    cmds.push("echo 'Downloading Sysbox package.'".to_owned());
    cmds.push(format!("curl -fsSL -o {package} {url}"));
    cmds.push(format!("echo '{checksum}  {package}' | sha256sum -c -"));
    cmds.push(format!("{apt} update"));
    cmds.push(format!("{apt} install -y fuse3 {package}"));
    cmds.push(format!("rm -f {package}"));
    cmds.push("systemctl is-active --quiet sysbox-mgr sysbox-fs".to_owned());
    cmds.push("test -x /usr/bin/fusermount3".to_owned());
    cmds.push(format!(
        "docker info --format '{{{{range $name, $runtime := .Runtimes}}}}{{{{$name}}}} {{{{end}}}}' | grep -qw {SYSBOX_RUNTIME}"
    ));
    cmds.push("echo 'Sysbox is installed.'".to_owned());
    Ok(cmds)
}

/// Check whether Sysbox is installed and active on the target server.
///
/// # Errors
///
/// Returns [`InfraError`] if command execution itself fails.
#[instrument(skip(ctx), fields(server_id = ?ctx.server_id()))]
pub async fn check_sysbox_installed(ctx: &ServerContext) -> Result<SysboxStatus, InfraError> {
    let out = ctx.executor().exec(installed_check_command()).await?;
    if !out.success() {
        return Ok(SysboxStatus {
            installed: false,
            runtime: SYSBOX_RUNTIME.to_owned(),
            detected_runtimes: Vec::new(),
        });
    }
    let detected_runtimes: Vec<String> =
        out.stdout.split_whitespace().map(ToOwned::to_owned).collect();
    let installed = detected_runtimes.iter().any(|r| r == SYSBOX_RUNTIME);
    Ok(SysboxStatus {
        installed,
        runtime: SYSBOX_RUNTIME.to_owned(),
        detected_runtimes,
    })
}

/// Install Sysbox on the target Debian/Ubuntu server via its [`ServerContext`].
///
/// # Errors
///
/// Returns [`InfraError::OperationFailed`] if prerequisites (apt-get,
/// amd64/arm64, Linux kernel >= 5.12, valid `daemon.json`) are not met or an
/// install step exits non-zero.
#[instrument(skip(ctx), fields(server_id = ?ctx.server_id()))]
pub async fn install_sysbox(ctx: &ServerContext) -> Result<SysboxInstallResult, InfraError> {
    let exec = ctx.executor();

    let apt_check = exec.exec("command -v apt-get || true").await?;
    if apt_check.stdout.trim().is_empty() {
        return Err(InfraError::OperationFailed(
            "automatic Sysbox installation is only available on Debian and Ubuntu servers"
                .to_owned(),
        ));
    }

    let arch_out = exec.exec("dpkg --print-architecture").await?;
    let architecture = arch_out.stdout.trim().to_owned();
    let _ = checksum_for_arch(&architecture)?;

    let kernel_out = exec.exec("uname -r").await?;
    let kernel = kernel_out.stdout.trim().to_owned();
    if !is_kernel_supported(&kernel) {
        return Err(InfraError::OperationFailed(format!(
            "Sysbox requires Linux kernel {}.{} or newer; this server runs '{kernel}'",
            MIN_KERNEL.0, MIN_KERNEL.1
        )));
    }

    let current_cfg = exec.exec(&format!("cat {DAEMON_CONFIG_PATH} 2>/dev/null || true")).await?;
    let bridge_out = exec
        .exec(
            "docker network inspect bridge --format '{{range .IPAM.Config}}{{.Gateway}} {{.Subnet}}{{end}}'",
        )
        .await?;

    let updated_cfg =
        daemon_config_with_network_settings(Some(&current_cfg.stdout), &bridge_out.stdout)?;
    let cmds = install_commands(&architecture, updated_cfg.as_deref())?;
    let script = format!("set -euo pipefail\n{}", cmds.join("\n"));

    let out = exec.exec(&script).await?;
    let succeeded = out.success();
    let exit_code = out.exit_code;
    let mut combined = out.stdout;
    if !out.stderr.is_empty() {
        if !combined.is_empty() && !combined.ends_with('\n') {
            combined.push('\n');
        }
        combined.push_str(&out.stderr);
    }

    if !succeeded {
        return Err(InfraError::OperationFailed(format!(
            "Sysbox installation exited with status {exit_code}: {}",
            combined.trim()
        )));
    }

    let status = check_sysbox_installed(ctx).await?;
    Ok(SysboxInstallResult {
        installed: status.installed,
        runtime: SYSBOX_RUNTIME.to_owned(),
        version: SYSBOX_VERSION.to_owned(),
        architecture,
        kernel,
        output: combined,
    })
}
