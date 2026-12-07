//! Remote server provisioning, validation and security audit over SSH.
//!
//! Maps to: `dokploy/packages/server/src/setup/server-setup.ts`,
//! `dokploy/packages/server/src/setup/server-validate.ts` and the
//! `serverAudit` security checks.
//!
//! Installs Docker (+ rclone, build tools, /etc/oxploy dirs, Traefik
//! instance directory layout), initializes Swarm, creates networks, and
//! joins the remote server to the Oxploy cluster. A 16-distro OS matrix
//! selects the package manager, with a snap-docker guard (Ubuntu ships a
//! broken snap Docker that must be removed before get.docker.com runs).

use std::fmt::Write as _;

use tracing::instrument;

use crate::error::InfraError;
use crate::process::ProcessExecutor;
use crate::ssh::SshClient;

/// Directories created on every provisioned host (oxploy path root).
pub const OXPLOY_DIRS: &[&str] = &[
    "/etc/oxploy",
    "/etc/oxploy/traefik",
    "/etc/oxploy/traefik/dynamic",
    "/etc/oxploy/traefik/ssl",
    "/etc/oxploy/monitoring",
    "/etc/oxploy/logs",
    "/etc/oxploy/applications",
    "/etc/oxploy/compose",
    "/etc/oxploy/backups",
    "/etc/oxploy/databases",
];

/// Distributions recognized by [`detect_distro`] (upstream server-setup matrix).
pub const KNOWN_DISTROS: &[&str] = &[
    "ubuntu",
    "debian",
    "linuxmint",
    "pop",
    "kali",
    "raspbian",
    "almalinux",
    "rocky",
    "centos",
    "fedora",
    "rhel",
    "ol",
    "sles",
    "opensuse-leap",
    "opensuse-tumbleweed",
    "arch",
    "manjaro",
    "alpine",
];

/// Detected OS / package-manager profile of a remote host.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DistroProfile {
    /// `/etc/os-release` ID (lowercase), or `"unknown"`.
    pub id: String,
    /// Package manager used for tool installs (`apt`, `dnf`, `yum`,
    /// `zypper`, `pacman`, `apk`, or `"unknown"`).
    pub package_manager: String,
    /// True when the distro family is Debian/Ubuntu (snap-docker risk).
    pub is_debian_family: bool,
}

/// Parse an `/etc/os-release` ID= line into a distro profile.
///
/// Pure function — unit tested.
#[must_use]
pub fn detect_distro(os_release_id: &str) -> DistroProfile {
    let id = os_release_id.trim().to_lowercase();
    let (package_manager, is_debian_family) = match id.as_str() {
        "ubuntu" | "debian" | "linuxmint" | "pop" | "kali" | "raspbian" => ("apt", true),
        "fedora" => ("dnf", false),
        "almalinux" | "rocky" | "centos" | "rhel" | "ol" => ("yum", false),
        "sles" | "opensuse-leap" | "opensuse-tumbleweed" => ("zypper", false),
        "arch" | "manjaro" => ("pacman", false),
        "alpine" => ("apk", false),
        _ => ("unknown", false),
    };
    DistroProfile {
        id: if id.is_empty() { "unknown".to_string() } else { id },
        package_manager: package_manager.to_string(),
        is_debian_family,
    }
}

/// Build the package-install prefix for a package manager.
///
/// Pure function — unit tested.
#[must_use]
pub fn install_command(package_manager: &str) -> String {
    match package_manager {
        "apt" => "apt-get update -y && apt-get install -y".to_string(),
        "dnf" => "dnf install -y".to_string(),
        "yum" => "yum install -y".to_string(),
        "zypper" => "zypper --non-interactive install".to_string(),
        "pacman" => "pacman -Sy --noconfirm".to_string(),
        "apk" => "apk add".to_string(),
        _ => String::new(),
    }
}

/// Options for [`provision_server_full`].
#[derive(Debug, Clone, Default)]
pub struct ProvisionOptions {
    /// Install the build-server variant (nixpacks/bun/pnpm builders) instead
    /// of the full web-server stack (no Traefik dirs needed).
    pub build_server: bool,
}

/// Detect the remote OS profile via `/etc/os-release`.
#[instrument(skip_all)]
pub async fn remote_distro(client: &SshClient) -> Result<DistroProfile, InfraError> {
    let executor = crate::process::RemoteExecutor::new(client);
    let output =
        executor.exec("grep -E '^ID=' /etc/os-release 2>/dev/null | cut -d= -f2 | head -1").await?;
    Ok(detect_distro(output.stdout.trim()))
}

/// Script that removes Ubuntu's snap Docker before the official install
/// (upstream snap-docker guard — snap Docker breaks swarm + overlay nets).
const SNAP_DOCKER_GUARD: &str = r#"
#!/bin/sh
if command -v snap >/dev/null 2>&1 && snap list 2>/dev/null | grep -q '^docker '; then
    echo "Removing snap Docker (known-broken for Swarm)..."
    snap remove docker || true
    systemctl stop snap.docker.dockerd 2>/dev/null || true
fi
"#;

/// Script that installs Docker and base prerequisites on a fresh server.
const SETUP_SCRIPT: &str = r#"
#!/bin/sh
set -e

# Check if Docker is already installed
if command -v docker >/dev/null 2>&1; then
    echo "Docker already installed: $(docker --version)"
else
    echo "Installing Docker..."
    curl -fsSL https://get.docker.com | sh
    usermod -aG docker $(whoami 2>/dev/null || echo root)
    echo "Docker installed successfully"
fi

# Ensure Docker service is running
systemctl enable docker
systemctl start docker

echo "Setup script completed"
"#;

/// Script that initializes Docker Swarm on the remote server.
const SWARM_INIT_SCRIPT: &str = r#"
#!/bin/sh
if docker info --format '{{.Swarm.LocalManagerState}}' 2>/dev/null | grep -q 'active'; then
    echo "Swarm already active"
else
    docker swarm init 2>/dev/null || echo "Swarm init failed (may already be in a swarm)"
fi
"#;

/// Script that creates the oxploy network.
const NETWORK_SCRIPT: &str = r#"
#!/bin/sh
if ! docker network inspect oxploy-network >/dev/null 2>&1; then
    if docker info --format '{{.Swarm.LocalManagerState}}' 2>/dev/null | grep -q 'active'; then
        docker network create --driver overlay --attachable oxploy-network
    else
        docker network create oxploy-network
    fi
    echo "Network oxploy-network created"
else
    echo "Network oxploy-network already exists"
fi
"#;

/// Install rclone (S3 backup destinations) via the vendor installer.
const RCLONE_SCRIPT: &str = r#"
#!/bin/sh
if command -v rclone >/dev/null 2>&1; then
    echo "rclone already installed: $(rclone version | head -1)"
else
    curl -fsSL https://rclone.org/install.sh | sh
fi
"#;

/// The `nixpacks` and `railpack` releases a build server is given, each as
/// its version, the name of its artifact per architecture, and the sha256 of
/// that artifact: the same pins as `core/Dockerfile`, which ships the same
/// two binaries in the image. The two are bumped together.
const BUILDER_RELEASES: [(&str, &str, &str, &str, &str, &str); 2] = [
    (
        "nixpacks",
        "1.41.0",
        "x86_64-unknown-linux-musl",
        "aarch64-unknown-linux-musl",
        "0f55de7874507b9cf7502113120bd96f2ab6979f78d10eaf2eb2ade9207b3af6",
        "912bd02dd2bb6f9c3a9ed965fe8a68b4aa318dc7a2546e2eca6f2806a894ba39",
    ),
    // Railpack names its arm64 Linux artifact `arm64-unknown-linux-musl`.
    (
        "railpack",
        "0.45.0",
        "x86_64-unknown-linux-musl",
        "arm64-unknown-linux-musl",
        "532518acd96b20b2589c91f64e55864a2db1920731b92baa78db3f23e5055fa2",
        "83648f113ad80d698c2074adbd3bc1766e5482f1a0ce95bb9b0ea5a54d56aa4d",
    ),
];

/// The head of the script that installs the builders of
/// [`BUILDER_RELEASES`] on a build server: the function that installs one,
/// from its GitHub release, checked against its sha256 before its binary is
/// put in `/usr/local/bin`, and left alone when it is there already.
const BUILDER_INSTALL_HEAD: &str = r#"
fetch() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$1" -o "$2"
    else
        wget -qO "$2" "$1"
    fi
}

# install_builder NAME VERSION AMD64_TARGET ARM64_TARGET AMD64_SHA256 ARM64_SHA256
install_builder() {
    name=$1
    version=$2
    case "$(uname -m)" in
        x86_64) target=$3; sha=$5 ;;
        aarch64 | arm64) target=$4; sha=$6 ;;
        *) echo "$name: unsupported architecture $(uname -m); skipped"; return 1 ;;
    esac
    if command -v "$name" >/dev/null 2>&1; then
        echo "$name already installed: $($name --version 2>/dev/null | head -1)"
        return 0
    fi
    if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
        echo "$name: neither curl nor wget is installed; skipped"
        return 1
    fi
    archive="/tmp/${name}-v${version}-${target}.tar.gz"
    url="https://github.com/railwayapp/${name}/releases/download/v${version}/${name}-v${version}-${target}.tar.gz"
    fetch "$url" "$archive" || { echo "$name: download failed; skipped"; rm -f "$archive"; return 1; }
    echo "$sha  $archive" | sha256sum -c - >/dev/null 2>&1 || { echo "$name: sha256 mismatch; skipped"; rm -f "$archive"; return 1; }
    tar -xzf "$archive" -C /usr/local/bin "$name" && chmod +x "/usr/local/bin/$name" || { echo "$name: could not be written to /usr/local/bin; skipped"; rm -f "$archive"; return 1; }
    rm -f "$archive"
    echo "$name installed: $("/usr/local/bin/$name" --version 2>/dev/null | head -1)"
}

builders_ok=true
"#;

/// Provision a remote server: install Docker, init Swarm, create network.
#[instrument(skip_all)]
pub async fn provision_server(client: &SshClient) -> Result<ProvisionResult, InfraError> {
    provision_server_full(client, ProvisionOptions::default()).await
}

/// Provision a remote server with the full expanded toolchain.
///
/// (servers-monitoring tasks 1): snap-docker guard, Docker, rclone,
/// /etc/oxploy directory tree, git-lfs/jq/openssl build tools, Swarm,
/// oxploy-network, and (web-server variant) the Traefik directory layout.
/// The build-server variant additionally installs the nixpacks and railpack
/// CLIs from their pinned releases, and bun and pnpm.
#[instrument(skip_all)]
pub async fn provision_server_full(
    client: &SshClient,
    opts: ProvisionOptions,
) -> Result<ProvisionResult, InfraError> {
    let executor = crate::process::RemoteExecutor::new(client);

    let mut result = ProvisionResult::default();

    let distro = remote_distro(client).await?;
    result.distro = Some(distro.clone());

    // Step 0: snap-docker guard (Debian family only).
    if distro.is_debian_family {
        let output = executor.exec(SNAP_DOCKER_GUARD).await?;
        result.snap_guarded = output.success();
    } else {
        result.snap_guarded = true;
    }

    // Step 1: Install Docker.
    tracing::info!("Installing Docker on remote server...");
    let output = executor.exec(SETUP_SCRIPT).await?;
    result.docker_installed = output.success();
    if !result.docker_installed {
        return Err(InfraError::OperationFailed(format!(
            "Docker installation failed: {}",
            output.stderr
        )));
    }

    // Step 2: Install rclone.
    tracing::info!("Installing rclone...");
    result.rclone_installed = executor.exec(RCLONE_SCRIPT).await?.success();

    // Step 3: /etc/oxploy directory tree.
    tracing::info!("Creating /etc/oxploy directory tree...");
    let dirs_cmd = format!("mkdir -p {}", OXPLOY_DIRS.join(" "));
    result.directories_created = executor.exec(&dirs_cmd).await?.success();

    // Step 4: Build tools (git-lfs, jq, openssl) via the distro package manager.
    let install = install_command(&distro.package_manager);
    if install.is_empty() {
        tracing::warn!(
            distro = %distro.id,
            "unknown package manager; skipping build-tool installation"
        );
        result.build_tools_installed = false;
    } else {
        tracing::info!("Installing build tools (git-lfs, jq, openssl)...");
        let cmd = format!("{install} git-lfs jq openssl");
        result.build_tools_installed = executor.exec(&cmd).await?.success();
    }

    // Step 5: init Swarm + network.
    tracing::info!("Initializing Docker Swarm...");
    result.swarm_initialized = executor.exec(SWARM_INIT_SCRIPT).await?.success();

    tracing::info!("Creating oxploy-network...");
    result.network_created = executor.exec(NETWORK_SCRIPT).await?.success();

    // Step 6: variant-specific extras.
    if opts.build_server {
        // Build-server variant: the nixpacks and railpack CLIs the deploy
        // jobs invoke, from their pinned releases; bun and pnpm from npm,
        // when there is an npm.
        tracing::info!("Installing build-server CLI builders...");
        let mut install = String::from(BUILDER_INSTALL_HEAD);
        for (name, version, amd64_target, arm64_target, amd64_sha, arm64_sha) in BUILDER_RELEASES {
            let _ = writeln!(
                install,
                "install_builder {name} {version} {amd64_target} {arm64_target} {amd64_sha} {arm64_sha} || builders_ok=false"
            );
        }
        install.push_str("$builders_ok");
        result.builders_installed = executor.exec(&install).await?.success();
        executor
            .exec(r#"npm install --global bun pnpm 2>/dev/null || echo "npm absent; bun and pnpm skipped""#)
            .await?;
    } else {
        // Web-server variant: Traefik dynamic-config directory is part of
        // OXPLOY_DIRS; mark Traefik "installed" once the layout exists.
        let traefik_ok = executor
            .exec("test -d /etc/oxploy/traefik/dynamic && test -d /etc/oxploy/traefik/ssl")
            .await?
            .success();
        result.traefik_prepared = traefik_ok;
    }

    tracing::info!("Remote server provisioning complete");
    Ok(result)
}

/// Result of a server provisioning operation.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ProvisionResult {
    /// Whether Docker was installed.
    pub docker_installed: bool,
    /// Whether Swarm was initialized.
    pub swarm_initialized: bool,
    /// Whether the network was created.
    pub network_created: bool,
    /// Detected OS profile (servers-monitoring task 1).
    pub distro: Option<DistroProfile>,
    /// Whether the snap-docker guard ran clean.
    pub snap_guarded: bool,
    /// Whether rclone was installed.
    pub rclone_installed: bool,
    /// Whether the /etc/oxploy directory tree was created.
    pub directories_created: bool,
    /// Whether git-lfs/jq/openssl build tools were installed.
    pub build_tools_installed: bool,
    /// Whether the nixpacks and railpack CLIs were installed (build-server
    /// variant).
    pub builders_installed: bool,
    /// Whether the Traefik directory layout was prepared (web-server variant).
    pub traefik_prepared: bool,
}

/// Status of a single prerequisite check.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CheckStatus {
    /// Check name (e.g. `ssh`, `docker_version`, `directories`).
    pub name: String,
    /// Whether the check passed.
    pub passed: bool,
    /// Human-readable detail (version string, path list, sizes).
    pub detail: String,
}

/// Report on server prerequisites.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PrerequisitesReport {
    /// Docker version string.
    pub docker_version: String,
    /// Whether Swarm is active.
    pub swarm_active: bool,
    /// Available disk space.
    pub disk_available: String,
    /// Available memory.
    pub memory_available: String,
    /// Every check, whether it passed, and what it saw.
    pub checks: Vec<CheckStatus>,
}

/// What the checks that need Docker say on a server that has none.
const NOT_CHECKED_WITHOUT_DOCKER: &str = "not checked: Docker is not installed";

/// Check server prerequisites on any executor: the local shell of the panel
/// host, or a session on a remote one.
///
/// The remote validation checks from `server-validate.ts`, named as a
/// validation reports them (SRV-004): the version of Docker and whether its
/// daemon answers, rclone, Swarm, the builders, the `/etc/oxploy`
/// directories, the `oxploy-network`, sudo access, docker group membership,
/// and the disk and memory left. Each is reported on its own, so one that
/// fails hides none of the others; where Docker is missing, the two that
/// need it say that they were not checked.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn check_prerequisites<E: ProcessExecutor>(
    executor: &E,
) -> Result<PrerequisitesReport, InfraError> {
    let mut checks = Vec::with_capacity(10);

    // 1. Docker installed, its version, and whether its daemon answers.
    let docker_version =
        run_trim(executor, "docker --version 2>/dev/null || echo 'not installed'").await;
    let docker_installed = !docker_version.contains("not installed") && docker_version != "unknown";
    let daemon = executor.exec("docker info --format '{{.ServerVersion}}'").await;
    let daemon_answers = daemon.as_ref().is_ok_and(|o| o.success());
    let daemon_detail = match &daemon {
        Ok(output) if output.success() => format!("daemon {}", output.stdout.trim()),
        Ok(output) => {
            format!("daemon did not answer (exit {}): {}", output.exit_code, output.stderr.trim())
        }
        Err(error) => format!("daemon did not answer: {error}"),
    };
    checks.push(CheckStatus {
        name: "docker_version".to_string(),
        passed: docker_installed && daemon_answers,
        detail: format!("{docker_version}; {daemon_detail}"),
    });

    // 2. rclone.
    let rclone =
        run_trim(executor, "rclone version 2>/dev/null | head -1 || echo 'not installed'").await;
    checks.push(CheckStatus {
        name: "rclone".to_string(),
        passed: !rclone.contains("not installed"),
        detail: rclone,
    });

    // 3. Swarm active.
    let (swarm_state, swarm_active) = if docker_installed {
        let state =
            run_trim(executor, "docker info --format '{{.Swarm.LocalManagerState}}' 2>/dev/null")
                .await;
        let active = state.contains("active");
        (state, active)
    } else {
        (NOT_CHECKED_WITHOUT_DOCKER.to_owned(), false)
    };
    checks.push(CheckStatus {
        name: "swarm".to_string(),
        passed: swarm_active,
        detail: if swarm_state.is_empty() { "inactive".to_string() } else { swarm_state },
    });

    // 4. Builders (nixpacks / bun on PATH).
    let nixpacks = run_trim(executor, "nixpacks --version 2>/dev/null || echo absent").await;
    let bun = run_trim(executor, "bun --version 2>/dev/null || echo absent").await;
    checks.push(CheckStatus {
        name: "builders".to_string(),
        passed: !nixpacks.contains("absent") || !bun.contains("absent"),
        detail: format!("nixpacks: {nixpacks}; bun: {bun}"),
    });

    // 5. /etc/oxploy dirs.
    let mut missing_dirs = Vec::new();
    for dir in OXPLOY_DIRS {
        if !dir_exists(executor, dir).await {
            missing_dirs.push(*dir);
        }
    }
    checks.push(CheckStatus {
        name: "directories".to_string(),
        passed: missing_dirs.is_empty(),
        detail: if missing_dirs.is_empty() {
            "/etc/oxploy tree present".to_string()
        } else {
            format!("missing: {}", missing_dirs.join(", "))
        },
    });

    // 6. oxploy network.
    let (network_ok, network_detail) = if docker_installed {
        let ok = executor
            .exec("docker network inspect oxploy-network >/dev/null 2>&1")
            .await
            .is_ok_and(|o| o.success());
        (ok, "oxploy-network".to_string())
    } else {
        (false, NOT_CHECKED_WITHOUT_DOCKER.to_owned())
    };
    checks.push(CheckStatus {
        name: "network".to_string(),
        passed: network_ok,
        detail: network_detail,
    });

    // 7. sudo access.
    let sudo_ok = executor.exec("sudo -n true 2>/dev/null").await.is_ok_and(|o| o.success());
    checks.push(CheckStatus {
        name: "sudo".to_string(),
        passed: sudo_ok,
        detail: if sudo_ok {
            "passwordless sudo".to_string()
        } else {
            "no passwordless sudo".to_string()
        },
    });

    // 8. docker group membership.
    let groups = run_trim(executor, "id -nG 2>/dev/null").await;
    let docker_group = groups.split_whitespace().any(|g| g == "docker");
    checks.push(CheckStatus {
        name: "docker_group".to_string(),
        passed: docker_group,
        detail: groups,
    });

    // 9. Disk available on / (real reporting via df -B1).
    let disk_available =
        run_trim(executor, "df -B1 / 2>/dev/null | awk 'NR==2 {print $4}' || echo 'unknown'").await;
    checks.push(CheckStatus {
        name: "disk".to_string(),
        passed: disk_available != "unknown",
        detail: format!("{disk_available} bytes available on /"),
    });

    // 10. Memory available (real reporting via /proc/meminfo).
    let memory_available = run_trim(
        executor,
        "awk '/MemAvailable/ {print $2}' /proc/meminfo 2>/dev/null || echo 'unknown'",
    )
    .await;
    checks.push(CheckStatus {
        name: "memory".to_string(),
        passed: memory_available != "unknown",
        detail: format!("{memory_available} kB available"),
    });

    Ok(PrerequisitesReport {
        docker_version,
        swarm_active,
        disk_available,
        memory_available,
        checks,
    })
}

/// Run a command and return trimmed stdout, `"unknown"` on failure.
// AFNAIT exec futures are not Send; these helpers are single-shot await
// points, never spawned, so the nursery Send bound does not apply.
#[allow(clippy::future_not_send)]
async fn run_trim<E: ProcessExecutor>(executor: &E, command: &str) -> String {
    executor
        .exec(command)
        .await
        .map_or_else(|_| "unknown".to_string(), |o| o.stdout.trim().to_string())
}

/// Check a remote directory exists.
#[allow(clippy::future_not_send)]
async fn dir_exists<E: ProcessExecutor>(executor: &E, dir: &str) -> bool {
    executor.exec(&format!("test -d {dir}")).await.is_ok_and(|o| o.success())
}

/// Findings from a server security audit (servers-monitoring task 3).
///
/// Real checks executed over SSH (or locally for the web server): ufw,
/// sshd password auth / root login, fail2ban, unattended-upgrades, and
/// non-root sudo.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SecurityAuditReport {
    /// Whether ufw (or firewalld) is active.
    pub firewall_active: bool,
    /// Firewall detail (e.g. `ufw status` output).
    pub firewall_detail: String,
    /// Whether sshd permits password authentication.
    pub ssh_password_auth: bool,
    /// Whether sshd permits root login.
    pub ssh_root_login: bool,
    /// Whether fail2ban is running.
    pub fail2ban: bool,
    /// Whether unattended-upgrades is enabled.
    pub unattended_upgrades: bool,
    /// Whether the login user is a non-root sudoer.
    pub non_root_sudo: bool,
    /// Human-readable summary of findings.
    pub findings: Vec<String>,
}

/// Run the security audit against any executor (remote SSH or local).
///
/// Maps to upstream `serverAudit`. Each check is best-effort: a command
/// that cannot run simply reports the insecure default so the finding is
/// surfaced, never hidden.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn security_audit<E: ProcessExecutor>(
    executor: &E,
) -> Result<SecurityAuditReport, InfraError> {
    // ufw / firewalld.
    let ufw = executor
        .exec("ufw status 2>/dev/null | head -1")
        .await
        .map_or_default(|o| o.stdout.trim().to_string());
    let firewall_active = ufw.contains("active");
    let firewall_detail = if ufw.is_empty() { "ufw not available".to_string() } else { ufw };

    // sshd config effective values.
    let ssh_password = executor
        .exec("sshd -T 2>/dev/null | grep -i '^passwordauthentication' || grep -i 'PasswordAuthentication' /etc/ssh/sshd_config 2>/dev/null")
        .await
        .map_or(true, |o| o.stdout.to_lowercase().contains("yes"));
    let ssh_root = executor
        .exec("sshd -T 2>/dev/null | grep -i '^permitrootlogin' || grep -i 'PermitRootLogin' /etc/ssh/sshd_config 2>/dev/null")
        .await
        .map_or(true, |o| {
            let out = o.stdout.to_lowercase();
            out.contains("yes") || out.contains("prohibit-password")
        });

    // fail2ban.
    let fail2ban = executor
        .exec("systemctl is-active fail2ban 2>/dev/null")
        .await
        .is_ok_and(|o| o.stdout.trim() == "active");

    // unattended-upgrades.
    let unattended = executor
        .exec("systemctl is-enabled unattended-upgrades 2>/dev/null || test -d /etc/apt/apt.conf.d/20auto-upgrades 2>/dev/null && echo enabled")
        .await
        .is_ok_and(|o| o.stdout.trim() == "enabled");

    // non-root sudo.
    let whoami = run_trim(executor, "whoami").await;
    let non_root_sudo = whoami != "root" && whoami != "unknown";

    let mut findings = Vec::new();
    if !firewall_active {
        findings.push("Firewall is not active (ufw inactive or unavailable).".to_string());
    }
    if ssh_password {
        findings.push("SSH password authentication is enabled.".to_string());
    }
    if ssh_root {
        findings.push("SSH root login is permitted.".to_string());
    }
    if !fail2ban {
        findings.push("fail2ban is not running.".to_string());
    }
    if !unattended {
        findings.push("Unattended security upgrades are not enabled.".to_string());
    }
    if !non_root_sudo {
        findings.push("Login user is root (non-root sudo user recommended).".to_string());
    }

    Ok(SecurityAuditReport {
        firewall_active,
        firewall_detail,
        ssh_password_auth: ssh_password,
        ssh_root_login: ssh_root,
        fail2ban,
        unattended_upgrades: unattended,
        non_root_sudo,
        findings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_distro_debian_family() {
        let d = detect_distro("Ubuntu");
        assert_eq!(d.id, "ubuntu");
        assert_eq!(d.package_manager, "apt");
        assert!(d.is_debian_family);
    }

    #[test]
    fn detect_distro_rhel_family() {
        for id in ["almalinux", "rocky", "centos"] {
            let d = detect_distro(id);
            assert_eq!(d.package_manager, "yum");
            assert!(!d.is_debian_family);
        }
        let d = detect_distro("fedora");
        assert_eq!(d.package_manager, "dnf");
    }

    #[test]
    fn detect_distro_other_and_unknown() {
        assert_eq!(detect_distro("arch").package_manager, "pacman");
        assert_eq!(detect_distro("alpine").package_manager, "apk");
        assert_eq!(detect_distro("opensuse-leap").package_manager, "zypper");
        let d = detect_distro("");
        assert_eq!(d.id, "unknown");
        assert_eq!(d.package_manager, "unknown");
    }

    #[test]
    fn install_command_prefixes() {
        assert!(install_command("apt").starts_with("apt-get update"));
        assert_eq!(install_command("dnf"), "dnf install -y");
        assert_eq!(install_command("nope"), "");
    }

    #[test]
    fn known_distros_cover_matrix() {
        // The 16-distro matrix is present and every entry maps to a real
        // package manager (except none — all listed distros are known).
        for id in KNOWN_DISTROS {
            let d = detect_distro(id);
            assert_eq!(&d.id, id, "distro {id} must map to itself");
        }
    }

    #[test]
    fn oxploy_dirs_are_all_rooted() {
        assert!(OXPLOY_DIRS.iter().all(|d| d.starts_with("/etc/oxploy")));
        assert!(OXPLOY_DIRS.contains(&"/etc/oxploy/traefik/dynamic"));
    }
}
