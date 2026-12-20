//! Remote server provisioning, validation and security audit over SSH.
//!
//! Maps to: `dokploy/packages/server/src/setup/server-setup.ts`,
//! `dokploy/packages/server/src/setup/server-validate.ts` and the
//! `serverAudit` security checks.
//!
//! Installs the prerequisites, Docker (+ rclone, /etc/oxploy dirs, Traefik
//! instance directory layout), initializes Swarm and creates networks. Every
//! script looks first, so provisioning a server again changes nothing. A
//! 16-distro OS matrix selects the package manager; Docker is looked for
//! through snap first, wherever `snap` is there (Ubuntu ships a snap Docker
//! that cannot run Swarm), and its daemon is started by the init system that
//! is running, or by hand where none is, as in a container.

use std::fmt::Write as _;

use tracing::instrument;
use utoipa::ToSchema;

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
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ToSchema)]
pub struct DistroProfile {
    /// `/etc/os-release` ID (lowercase), or `"unknown"`.
    pub id: String,
    /// Package manager used for tool installs (`apt`, `dnf`, `yum`,
    /// `zypper`, `pacman`, `apk`, or `"unknown"`).
    pub package_manager: String,
    /// True when the distro family is Debian/Ubuntu.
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

/// Build the commands that install packages for a package manager, with no
/// package after them: [`prerequisites_script`] runs them as root with the
/// names of the missing packages appended.
///
/// Pure function — unit tested.
#[must_use]
pub fn install_command(package_manager: &str) -> String {
    match package_manager {
        "apt" => "apt-get update -y && apt-get install -y".to_string(),
        "dnf" => "dnf install -y".to_string(),
        "yum" => "yum install -y".to_string(),
        "zypper" => "zypper --non-interactive install".to_string(),
        "pacman" => "pacman -Sy --noconfirm --needed".to_string(),
        // git-lfs is in the community repository of Alpine, which an image
        // may leave commented out, and apk adds nothing without an index.
        "apk" => concat!(
            "sed -i '/^#.*\\/community/s/^#//' /etc/apk/repositories 2>/dev/null || true; ",
            "apk update && apk add"
        )
        .to_string(),
        _ => String::new(),
    }
}

/// The head of every script that changes the server. `SUDO_CMD` is nothing
/// for root and `sudo` for a user with passwordless sudo, as the script of
/// upstream decides it; a user with neither stops the script, since nothing
/// it runs would be allowed.
const ROOT_HEAD: &str = r#"
if [ "$(id -u)" -eq 0 ]; then
    SUDO_CMD=""
elif sudo -n true 2>/dev/null; then
    SUDO_CMD="sudo"
else
    echo "This user is neither root nor allowed passwordless sudo, so nothing can be installed as it" >&2
    exit 1
fi
"#;

/// Tools a server needs before anything else is installed: the commands the
/// scripts below and the installers they run call, each as the command and
/// as the package that holds it. Only those that are missing are installed.
const PREREQUISITES: [(&str, &str); 7] = [
    ("curl", "curl"),
    ("wget", "wget"),
    ("git", "git"),
    ("git-lfs", "git-lfs"),
    ("jq", "jq"),
    ("openssl", "openssl"),
    ("unzip", "unzip"),
];

/// The script that installs the [`PREREQUISITES`] that are missing through
/// the package manager, as root, and changes nothing where all are there.
fn prerequisites_script(package_manager: &str) -> String {
    let tools = PREREQUISITES
        .iter()
        .map(|(command, package)| format!("{command}:{package}"))
        .collect::<Vec<_>>()
        .join(" ");
    let install = install_command(package_manager);
    format!(
        r#"{ROOT_HEAD}
need=""
for tool in {tools}; do
    command -v "${{tool%%:*}}" >/dev/null 2>&1 || need="$need ${{tool#*:}}"
done
if [ -z "$need" ]; then
    echo "Prerequisites already installed"
else
    echo "Installing prerequisites:$need"
    $SUDO_CMD sh -c "export DEBIAN_FRONTEND=noninteractive; {install} $need" || exit 1
fi
"#
    )
}

/// The commands that install Docker where it is missing on a distro: from
/// the packages of the distro on Alpine and on Arch, which the installer of
/// Docker does not know; elsewhere through that installer and, where it
/// fails, from the repository of Docker for the distro.
fn docker_install_script(distro: &DistroProfile) -> String {
    let official = r#"$SUDO_CMD sh -c "curl -fsSL https://get.docker.com | sh""#;
    match distro.package_manager.as_str() {
        "apk" => r#"$SUDO_CMD apk add docker docker-cli-buildx docker-cli-compose"#.to_owned(),
        "pacman" => {
            r#"$SUDO_CMD pacman -Sy --noconfirm --needed docker docker-compose docker-buildx"#
                .to_owned()
        }
        "yum" => format!(
            r#"{official} || {{
    if command -v dnf >/dev/null 2>&1; then
        $SUDO_CMD dnf install -y dnf-plugins-core && $SUDO_CMD dnf config-manager --add-repo=https://download.docker.com/linux/centos/docker-ce.repo && $SUDO_CMD dnf install -y docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
    fi
}}"#
        ),
        "dnf" => format!(
            r#"{official} || {{
    if command -v dnf5 >/dev/null 2>&1; then
        $SUDO_CMD dnf install -y dnf5-plugins && $SUDO_CMD dnf config-manager addrepo --from-repofile=https://download.docker.com/linux/fedora/docker-ce.repo --overwrite
    else
        $SUDO_CMD dnf install -y dnf-plugins-core && $SUDO_CMD dnf config-manager --add-repo=https://download.docker.com/linux/fedora/docker-ce.repo
    fi
    $SUDO_CMD dnf install -y docker-ce docker-ce-cli containerd.io docker-buildx-plugin docker-compose-plugin
}}"#
        ),
        _ => official.to_owned(),
    }
}

/// The script that installs Docker where it is missing and makes sure its
/// daemon answers.
///
/// Docker installed through snap is looked for first, whatever the distro,
/// since the installer of Docker would else see a `docker` command and do
/// nothing: it is removed, and where it stays the script stops, as that
/// Docker cannot run Swarm. A daemon that is not answering yet is given a
/// minute to come up on its own (an entrypoint or init may have started it
/// just before this script ran) before one is started by hand, which would
/// fight it for the socket and data directory; the daemon is then started
/// by the init system that is running, or by hand where none is, as in a
/// container, and the script waits until it answers. Run again on a server
/// whose Docker answers, it changes nothing.
fn docker_script(distro: &DistroProfile) -> String {
    format!(
        r#"{ROOT_HEAD}
snap_docker() {{
    command -v snap >/dev/null 2>&1 && snap list docker >/dev/null 2>&1
}}
if snap_docker; then
    echo "Docker is installed through snap; removing it"
    $SUDO_CMD snap remove docker || true
    if snap_docker; then
        echo "Docker is still installed through snap, which cannot run Swarm: remove it with 'snap remove docker' and provision again" >&2
        exit 1
    fi
fi
if command -v docker >/dev/null 2>&1; then
    echo "Docker already installed: $(docker --version 2>/dev/null)"
else
    echo "Installing Docker..."
    {install}
    if ! command -v docker >/dev/null 2>&1; then
        echo "Docker could not be installed: install it as https://docs.docker.com/engine/install/ says and provision again" >&2
        exit 1
    fi
fi
if $SUDO_CMD docker info >/dev/null 2>&1; then
    echo "Docker daemon is answering"
else
    # A daemon may already be coming up on its own -- a container
    # entrypoint or init started it just before this script ran: give it
    # a minute before starting one by hand, which would fight it for the
    # socket and the data directory and can wedge the node (a swarm init
    # that then hangs is how this was found on a Docker-in-Docker cloud
    # stand-in, CLD-002).
    echo "Waiting for the Docker daemon to answer..."
    waited=0
    while [ "$waited" -lt 60 ]; do
        $SUDO_CMD docker info >/dev/null 2>&1 && break
        waited=$((waited + 1))
        sleep 1
    done
fi
if $SUDO_CMD docker info >/dev/null 2>&1; then
    echo "Docker daemon is answering"
else
    echo "Starting Docker..."
    if command -v systemctl >/dev/null 2>&1 && [ -d /run/systemd/system ]; then
        $SUDO_CMD systemctl enable docker >/dev/null 2>&1 || true
        $SUDO_CMD systemctl start docker
    elif command -v rc-service >/dev/null 2>&1 && [ -d /run/openrc/softlevel ]; then
        $SUDO_CMD rc-update add docker default >/dev/null 2>&1 || true
        $SUDO_CMD rc-service docker start
    else
        echo "No init system is running: starting dockerd by hand"
        $SUDO_CMD sh -c 'nohup dockerd >/var/log/docker.log 2>&1 </dev/null &'
    fi
    waited=0
    while [ "$waited" -lt 60 ]; do
        $SUDO_CMD docker info >/dev/null 2>&1 && break
        waited=$((waited + 1))
        sleep 1
    done
    if ! $SUDO_CMD docker info >/dev/null 2>&1; then
        echo "The Docker daemon did not come up" >&2
        $SUDO_CMD docker info 2>&1 | tail -n 5 >&2
        exit 1
    fi
fi
user=$(id -un)
if grep -q '^docker:' /etc/group 2>/dev/null && ! id -nG "$user" | tr ' ' '\n' | grep -qx docker; then
    if command -v usermod >/dev/null 2>&1; then
        $SUDO_CMD usermod -aG docker "$user" || true
    elif command -v addgroup >/dev/null 2>&1; then
        $SUDO_CMD addgroup "$user" docker || true
    fi
fi
echo "Setup script completed"
"#,
        install = docker_install_script(distro),
    )
}

/// Script that puts the server in a Swarm of its own where it is in none.
///
/// A node that is in a Swarm already, as a manager or as a worker that
/// joined the Swarm of another server, is left as it is. One that cannot
/// initialize a Swarm fails the script, where the script only said so before
/// and answered success.
const SWARM_INIT_SCRIPT: &str = r#"
if [ "$($SUDO_CMD docker info --format '{{.Swarm.LocalNodeState}}' 2>/dev/null)" = "active" ]; then
    echo "Node already in a Swarm"
else
    if $SUDO_CMD docker swarm init; then
        echo "Swarm initialized"
    else
        echo "Swarm could not be initialized" >&2
        exit 1
    fi
fi
"#;

/// Script that creates the oxploy network where there is none.
///
/// An overlay one on a Swarm manager, the kind the applications of the server
/// are deployed on, and a bridge one on a server outside any Swarm. A worker
/// is given none: a network is made on a manager, and a bridge of that name
/// would not be the one the applications join.
const NETWORK_SCRIPT: &str = r#"
state=$($SUDO_CMD docker info --format '{{.Swarm.LocalNodeState}}' 2>/dev/null)
manager=$($SUDO_CMD docker info --format '{{.Swarm.ControlAvailable}}' 2>/dev/null)
if $SUDO_CMD docker network inspect oxploy-network >/dev/null 2>&1; then
    echo "Network oxploy-network already exists"
elif [ "$state" = "active" ] && [ "$manager" = "false" ]; then
    echo "Swarm worker: oxploy-network is made by the manager of the Swarm"
elif [ "$state" = "active" ]; then
    $SUDO_CMD docker network create --driver overlay --attachable oxploy-network >/dev/null || { echo "Network oxploy-network could not be created" >&2; exit 1; }
    echo "Network oxploy-network created"
else
    $SUDO_CMD docker network create oxploy-network >/dev/null || { echo "Network oxploy-network could not be created" >&2; exit 1; }
    echo "Network oxploy-network created"
fi
"#;

/// Script that installs rclone (S3 backup destinations) via the vendor
/// installer.
const RCLONE_SCRIPT: &str = r#"
if command -v rclone >/dev/null 2>&1; then
    echo "rclone already installed: $(rclone version | head -1)"
else
    $SUDO_CMD sh -c "curl -fsSL https://rclone.org/install.sh | sh"
fi
"#;

/// The script that makes the [`OXPLOY_DIRS`], and leaves them to the user
/// Oxploy logs in as where that is not root, since it writes its files there
/// as that user.
fn directories_script() -> String {
    format!(
        r#"{ROOT_HEAD}
$SUDO_CMD mkdir -p {} || exit 1
if [ -n "$SUDO_CMD" ]; then
    $SUDO_CMD chown -R "$(id -un):$(id -gn)" /etc/oxploy
fi
"#,
        OXPLOY_DIRS.join(" ")
    )
}

/// The `nixpacks`, `railpack` and `pack` releases a build server is given,
/// each as its version, its artifact per architecture, and the sha256 of
/// that artifact: the same pins as `core/Dockerfile`, which ships the same
/// three binaries in the image. The three are bumped together.
const BUILDER_RELEASES: [(&str, &str, &str, &str, &str, &str, &str); 3] = [
    (
        "nixpacks",
        "railwayapp",
        "1.41.0",
        "nixpacks-v1.41.0-x86_64-unknown-linux-musl.tar.gz",
        "nixpacks-v1.41.0-aarch64-unknown-linux-musl.tar.gz",
        "0f55de7874507b9cf7502113120bd96f2ab6979f78d10eaf2eb2ade9207b3af6",
        "912bd02dd2bb6f9c3a9ed965fe8a68b4aa318dc7a2546e2eca6f2806a894ba39",
    ),
    // Railpack names its arm64 Linux artifact `arm64-unknown-linux-musl`.
    (
        "railpack",
        "railwayapp",
        "0.45.0",
        "railpack-v0.45.0-x86_64-unknown-linux-musl.tar.gz",
        "railpack-v0.45.0-arm64-unknown-linux-musl.tar.gz",
        "532518acd96b20b2589c91f64e55864a2db1920731b92baa78db3f23e5055fa2",
        "83648f113ad80d698c2074adbd3bc1766e5482f1a0ce95bb9b0ea5a54d56aa4d",
    ),
    // `pack`, of Cloud Native Buildpacks, names them `linux` and
    // `linux-arm64`, and its archive is a `.tgz`.
    (
        "pack",
        "buildpacks",
        "0.40.11",
        "pack-v0.40.11-linux.tgz",
        "pack-v0.40.11-linux-arm64.tgz",
        "280a53ff6526f1aa26cc903b5c5aab515afef25e3d7abac977fe193331d3b301",
        "3f8ccaacd512a203849944b3591f19f3ec5994188203386cb0f7abfb5fa93c56",
    ),
];

/// The head of the script that installs the builders of
/// [`BUILDER_RELEASES`] on a build server: the function that installs one,
/// from its GitHub release, checked against its sha256 before its binary is
/// put in `/usr/local/bin`, and left alone when it is there already. The
/// script fails where `git-lfs` is missing, which the prerequisites install.
const BUILDER_INSTALL_HEAD: &str = r#"
fetch() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL "$1" -o "$2"
    else
        wget -qO "$2" "$1"
    fi
}

# install_builder NAME OWNER VERSION AMD64_ASSET ARM64_ASSET AMD64_SHA256 ARM64_SHA256
install_builder() {
    name=$1
    case "$(uname -m)" in
        x86_64) asset=$5; sha=$7 ;;
        aarch64 | arm64) asset=$6; sha=$8 ;;
        *) echo "$name: unsupported architecture $(uname -m); skipped"; return 1 ;;
    esac
    if command -v "$name" >/dev/null 2>&1; then
        echo "$name already installed: $("$name" --version 2>/dev/null | head -1)"
        return 0
    fi
    archive="/tmp/oxploy-${name}.tar.gz"
    url="https://github.com/$2/${name}/releases/download/v$4/${asset}"
    fetch "$url" "$archive" || { echo "$name: download failed; skipped"; rm -f "$archive"; return 1; }
    echo "$sha  $archive" | sha256sum -c - >/dev/null 2>&1 || { echo "$name: sha256 mismatch; skipped"; rm -f "$archive"; return 1; }
    $SUDO_CMD tar -xzf "$archive" -C /usr/local/bin "$name" && $SUDO_CMD chmod +x "/usr/local/bin/$name" || { echo "$name: could not be written to /usr/local/bin; skipped"; rm -f "$archive"; return 1; }
    rm -f "$archive"
    echo "$name installed: $("/usr/local/bin/$name" --version 2>/dev/null | head -1)"
}

builders_ok=true
command -v git-lfs >/dev/null 2>&1 || { echo "git-lfs is not installed: the prerequisites step failed"; builders_ok=false; }
"#;

/// Options for [`provision_server_full`].
#[derive(Debug, Clone, Default)]
pub struct ProvisionOptions {
    /// Provision the build-server variant: the nixpacks, railpack and pack
    /// CLIs, and bun and pnpm, instead of checking the Traefik layout of the
    /// web-server variant.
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

/// Provision a remote server: install Docker, init Swarm, create network.
#[instrument(skip_all)]
pub async fn provision_server(client: &SshClient) -> Result<ProvisionResult, InfraError> {
    provision_server_full(client, ProvisionOptions::default()).await
}

/// Provision a remote server with the full expanded toolchain, safe to run
/// again: every step looks first and changes only what is missing.
///
/// The prerequisites (curl, wget, git, git-lfs, jq, openssl, unzip) come
/// first, since the installers after them need them; then the snap guard and
/// Docker, whose daemon is left answering; rclone; the `/etc/oxploy` tree;
/// Swarm, where the node is in none; and `oxploy-network`. The build-server
/// variant then installs the nixpacks, railpack and pack CLIs from their
/// pinned releases, and bun and pnpm when there is an npm. The web-server
/// variant makes sure the Traefik directory layout is there; its proxy
/// container is started by the caller through the server's `ServerContext`
/// (SRV-003), as the proxy of a server is replaced (PRX-025).
#[instrument(skip_all)]
pub async fn provision_server_full(
    client: &SshClient,
    opts: ProvisionOptions,
) -> Result<ProvisionResult, InfraError> {
    let executor = crate::process::RemoteExecutor::new(client);

    let mut result = ProvisionResult::default();

    let distro = remote_distro(client).await?;
    result.distro = Some(distro.clone());

    // Step 1: the prerequisites, git-lfs among them, before anything that
    // is fetched.
    if install_command(&distro.package_manager).is_empty() {
        tracing::warn!(
            distro = %distro.id,
            "unknown package manager; skipping prerequisite installation"
        );
        result.build_tools_installed = false;
    } else {
        tracing::info!("Installing prerequisites (git, git-lfs, jq, openssl)...");
        let script = prerequisites_script(&distro.package_manager);
        result.build_tools_installed = executor.exec(&script).await?.success();
    }

    // Step 2: the snap guard and Docker, installed where missing and left
    // answering.
    tracing::info!("Installing Docker on remote server...");
    let script = docker_script(&distro);
    let output = executor.exec(&script).await?;
    result.snap_guarded = output.success();
    result.docker_installed = output.success();
    if !result.docker_installed {
        return Err(InfraError::OperationFailed(format!(
            "Docker installation failed: {}",
            output.stderr
        )));
    }

    // Step 3: Install rclone.
    tracing::info!("Installing rclone...");
    let script = format!("{ROOT_HEAD}{RCLONE_SCRIPT}");
    result.rclone_installed = executor.exec(&script).await?.success();

    // Step 4: /etc/oxploy directory tree.
    tracing::info!("Creating /etc/oxploy directory tree...");
    result.directories_created = executor.exec(&directories_script()).await?.success();

    // Step 5: init Swarm + network.
    tracing::info!("Initializing Docker Swarm...");
    let script = format!("{ROOT_HEAD}{SWARM_INIT_SCRIPT}");
    result.swarm_initialized = executor.exec(&script).await?.success();

    tracing::info!("Creating oxploy-network...");
    let script = format!("{ROOT_HEAD}{NETWORK_SCRIPT}");
    result.network_created = executor.exec(&script).await?.success();

    // Step 6: variant-specific extras.
    if opts.build_server {
        // Build-server variant: the nixpacks, railpack and pack CLIs the
        // deploy jobs invoke, from their pinned releases; bun and pnpm from
        // npm, when there is an npm.
        tracing::info!("Installing build-server CLI builders...");
        let mut install = String::from(ROOT_HEAD);
        install.push_str(BUILDER_INSTALL_HEAD);
        for (name, owner, version, amd64_asset, arm64_asset, amd64_sha, arm64_sha) in
            BUILDER_RELEASES
        {
            let _ = writeln!(
                install,
                "install_builder {name} {owner} {version} {amd64_asset} {arm64_asset} {amd64_sha} {arm64_sha} || builders_ok=false"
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
#[derive(Debug, Clone, Default, serde::Serialize, ToSchema)]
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
    /// Whether the prerequisites (curl, wget, git, git-lfs, jq, openssl,
    /// unzip) are installed.
    pub build_tools_installed: bool,
    /// Whether the nixpacks, railpack and pack CLIs are installed, with the
    /// git-lfs the prerequisites give (build-server variant).
    pub builders_installed: bool,
    /// Whether the Traefik directory layout was prepared (web-server variant).
    pub traefik_prepared: bool,
    /// Whether the proxy of the server runs after provisioning (SRV-003):
    /// the one its `proxy_type` names, started where there was none. `false`
    /// where it routes through `none`, which has no container. `None` for a
    /// build server, which has no proxy, and for a provisioning that failed
    /// before it.
    pub proxy_running: Option<bool>,
    /// Why the proxy of the server could not be made to run, when it could
    /// not: provisioning goes on, since the server is otherwise ready.
    pub proxy_error: Option<String>,
}

/// Status of a single prerequisite check.
#[derive(Debug, Clone, serde::Serialize, ToSchema)]
pub struct CheckStatus {
    /// Check name (e.g. `ssh`, `docker_version`, `directories`).
    pub name: String,
    /// Whether the check passed.
    pub passed: bool,
    /// Human-readable detail (version string, path list, sizes).
    pub detail: String,
}

/// Report on server prerequisites.
#[derive(Debug, Clone, serde::Serialize, ToSchema)]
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
#[derive(Debug, Clone, serde::Serialize, ToSchema)]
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

    /// A host with no Docker but every other prerequisite in place
    /// (P11.S01, SRV-004): the docker check fails on its own, swarm and
    /// network say they were not checked, and the rest still pass.
    #[tokio::test]
    async fn checks_on_a_host_without_docker_fail_only_the_docker_checks() {
        use crate::process::ProcessOutput;
        use std::path::Path;

        struct NoDockerHost;
        #[allow(clippy::unused_async_trait_impl)]
        impl ProcessExecutor for NoDockerHost {
            async fn exec(&self, command: &str) -> Result<ProcessOutput, crate::error::InfraError> {
                let out = |exit_code, stdout: &str, stderr: &str| {
                    Ok(ProcessOutput {
                        exit_code,
                        stdout: stdout.to_owned(),
                        stderr: stderr.to_owned(),
                    })
                };
                if command.contains("docker --version") {
                    return out(0, "not installed", "");
                }
                if command.contains("docker info") {
                    return out(1, "", "Cannot connect to the Docker daemon");
                }
                if command.contains("rclone version") {
                    return out(0, "rclone v1.65.0", "");
                }
                if command.contains("nixpacks --version") {
                    return out(0, "nixpacks 1.0.0", "");
                }
                if command.contains("bun --version") {
                    return out(0, "absent", "");
                }
                if command.starts_with("test -d ") {
                    return out(0, "", "");
                }
                if command.contains("sudo -n true") {
                    return out(0, "", "");
                }
                if command.contains("id -nG") {
                    return out(0, "root docker", "");
                }
                if command.contains("df -B1") {
                    return out(0, "8589934592", "");
                }
                if command.contains("/proc/meminfo") {
                    return out(0, "8388608", "");
                }
                out(1, "", "unexpected command")
            }

            async fn exec_in_dir(
                &self,
                command: &str,
                _work_dir: &Path,
            ) -> Result<ProcessOutput, crate::error::InfraError> {
                self.exec(command).await
            }
        }

        let report = check_prerequisites(&NoDockerHost).await.unwrap();
        let by_name: std::collections::HashMap<&str, &CheckStatus> =
            report.checks.iter().map(|check| (check.name.as_str(), check)).collect();
        assert_eq!(
            report.checks.iter().map(|check| check.name.as_str()).collect::<Vec<_>>(),
            [
                "docker_version",
                "rclone",
                "swarm",
                "builders",
                "directories",
                "network",
                "sudo",
                "docker_group",
                "disk",
                "memory"
            ]
        );
        let docker = by_name["docker_version"];
        assert!(!docker.passed, "{}", docker.detail);
        assert!(docker.detail.contains("not installed"), "{}", docker.detail);
        for name in ["swarm", "network"] {
            let check = by_name[name];
            assert!(!check.passed, "{name}: {}", check.detail);
            assert_eq!(check.detail, NOT_CHECKED_WITHOUT_DOCKER, "{name}");
        }
        for name in ["rclone", "builders", "directories", "sudo", "docker_group", "disk", "memory"]
        {
            let check = by_name[name];
            assert!(check.passed, "{name} should pass on this host: {}", check.detail);
        }
        assert!(!report.swarm_active);
    }

    /// The six distros of P11.S02's matrix, at the level the scripts can be
    /// checked without a machine of each: every one maps to its package
    /// manager, its prerequisites script installs through that manager and
    /// changes nothing where all is there, and its Docker install follows
    /// that manager's branch.
    #[test]
    fn six_distro_matrix_scripts() {
        let matrix = [
            ("ubuntu", "apt"),
            ("debian", "apt"),
            ("fedora", "dnf"),
            ("almalinux", "yum"),
            ("rocky", "yum"),
            ("alpine", "apk"),
        ];
        for (id, manager) in matrix {
            let distro = detect_distro(id);
            assert_eq!(distro.id, id, "{id}");
            assert_eq!(distro.package_manager, manager, "{id}");
            let script = prerequisites_script(manager);
            assert!(
                script.contains(&install_command(manager)),
                "{id}: prerequisites must install through {manager}"
            );
            for (_, package) in PREREQUISITES {
                assert!(script.contains(package), "{id}: script must name {package}");
            }
            assert!(script.contains("command -v"), "{id}: looks before it installs");
            assert!(
                script.contains("Prerequisites already installed"),
                "{id}: running it again changes nothing"
            );
            let install = docker_install_script(&distro);
            match manager {
                "apk" => assert!(install.contains("apk add docker"), "{id}: {install}"),
                "yum" => {
                    assert!(install.contains("get.docker.com"), "{id}: {install}");
                    assert!(
                        install.contains("download.docker.com/linux/centos"),
                        "{id}: {install}"
                    );
                }
                "dnf" => {
                    assert!(install.contains("get.docker.com"), "{id}: {install}");
                    assert!(
                        install.contains("download.docker.com/linux/fedora"),
                        "{id}: {install}"
                    );
                }
                _ => assert!(install.contains("get.docker.com"), "{id}: {install}"),
            }
        }
    }

    #[test]
    fn docker_script_guards_snap_and_is_idempotent() {
        for id in ["ubuntu", "debian", "fedora", "almalinux", "rocky", "alpine"] {
            let script = docker_script(&detect_distro(id));
            assert!(script.contains("snap remove docker"), "{id}: snap Docker is removed");
            assert!(script.contains("Docker already installed"), "{id}: looks first");
            assert!(script.contains("is answering"), "{id}: waits for the daemon");
            assert!(
                script.contains("Waiting for the Docker daemon to answer"),
                "{id}: gives a daemon already starting a minute before starting one by hand"
            );
        }
    }

    #[test]
    fn swarm_network_and_directories_scripts_are_idempotent() {
        assert!(SWARM_INIT_SCRIPT.contains("Node already in a Swarm"));
        assert!(SWARM_INIT_SCRIPT.contains("exit 1"));
        assert!(NETWORK_SCRIPT.contains("already exists"));
        assert!(NETWORK_SCRIPT.contains("Swarm worker"));
        let dirs = directories_script();
        for dir in OXPLOY_DIRS {
            assert!(dirs.contains(dir), "directories script must make {dir}");
        }
    }

    #[test]
    fn build_server_releases_cover_the_three_builders() {
        let names: Vec<&str> = BUILDER_RELEASES.iter().map(|release| release.0).collect();
        assert_eq!(names, ["nixpacks", "railpack", "pack"]);
        assert!(BUILDER_INSTALL_HEAD.contains("git-lfs is not installed"));
        assert!(BUILDER_INSTALL_HEAD.contains("sha256sum -c"));
        assert!(BUILDER_INSTALL_HEAD.contains("already installed"));
        for release in &BUILDER_RELEASES {
            assert!(!release.3.is_empty() && !release.4.is_empty(), "{}", release.0);
            for sha in [release.5, release.6] {
                assert_eq!(sha.len(), 64, "{}: sha256 of {}", release.0, release.3);
                assert!(sha.bytes().all(|b| b.is_ascii_hexdigit()), "{}: sha256", release.0);
            }
        }
    }
}
