//! Patching a server (SRV-010 to SRV-012): the updates its package manager
//! has waiting, updating one package or all of them, automatic security
//! updates, and a reboot.
//!
//! Maps to: `coolify/app/Actions/Server/CheckUpdates.php`, `UpdatePackage.php`,
//! `ConfigureAutomaticSecurityUpdates.php` and `RebootServer.php`
//!
//! Every tool runs on the server of a [`ServerContext`], through the session
//! of a remote server or in the shell of the panel host for the local one.
//! The package manager follows the `ID` of `/etc/os-release`: `apt`, `dnf`
//! (also where the command is `yum`), `zypper`, `pacman` or `apk`. A server
//! with another one says so in `supported`, and its updates are neither
//! listed nor installed.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use tracing::instrument;
use utoipa::ToSchema;

use crate::error::InfraError;
use crate::process::{ProcessExecutor as _, ProcessOutput};
use crate::server::ServerContext;
use crate::server::security::{SUDO_PREAMBLE, SecurityError, first_line, reason, split_sections};

/// The suffix an `rpm` package carries in the output of `dnf`: its arch.
const RPM_ARCHES: &str = "x86_64|aarch64|noarch|i686|i386|ppc64le|s390x|armv7hl|riscv64|src";

/// The package managers whose updates this reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackageManager {
    /// Debian and Ubuntu.
    Apt,
    /// Fedora and the RHEL family; the command is `yum` before dnf.
    Dnf,
    /// openSUSE and SLES.
    Zypper,
    /// Arch Linux.
    Pacman,
    /// Alpine.
    Apk,
}

impl PackageManager {
    /// The package manager of the distribution whose `ID` in `/etc/os-release`
    /// is `id`; `None` where this reads none. It agrees with [`DISTRO_CASE`].
    #[must_use]
    pub fn from_distro(id: &str) -> Option<Self> {
        match id {
            "ubuntu" | "debian" | "linuxmint" | "pop" | "kali" | "raspbian" => Some(Self::Apt),
            "fedora" | "almalinux" | "rocky" | "centos" | "rhel" | "ol" | "amzn" => Some(Self::Dnf),
            "sles" | "opensuse-leap" | "opensuse-tumbleweed" => Some(Self::Zypper),
            "arch" | "manjaro" | "manjaro-arm" | "endeavouros" => Some(Self::Pacman),
            "alpine" => Some(Self::Apk),
            _ => None,
        }
    }

    /// The manager from the name the check script prints.
    #[must_use]
    pub fn from_manager(name: &str) -> Option<Self> {
        match name {
            "apt" => Some(Self::Apt),
            "dnf" => Some(Self::Dnf),
            "zypper" => Some(Self::Zypper),
            "pacman" => Some(Self::Pacman),
            "apk" => Some(Self::Apk),
            _ => None,
        }
    }

    /// The name the answer sends.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Apt => "apt",
            Self::Dnf => "dnf",
            Self::Zypper => "zypper",
            Self::Pacman => "pacman",
            Self::Apk => "apk",
        }
    }

    /// Whether one package can be updated on its own: Arch supports no
    /// partial upgrade, so `pacman` updates everything or nothing.
    #[must_use]
    pub const fn updates_one_package(self) -> bool {
        !matches!(self, Self::Pacman)
    }

    /// Whether automatic security updates can be configured for it.
    #[must_use]
    pub const fn has_automatic_security_updates(self) -> bool {
        matches!(self, Self::Apt | Self::Dnf)
    }
}

/// The `ID` of `/etc/os-release`, in `ID`, and the package manager it names,
/// in `PM`: empty where this reads none.
const READ_MANAGER: &str = r#"
ID=$(sed -n 's/^ID=//p' /etc/os-release 2>/dev/null | head -n 1 | tr -d '"')
case "$ID" in
    ubuntu|debian|linuxmint|pop|kali|raspbian) PM=apt ;;
    fedora|almalinux|rocky|centos|rhel|ol|amzn) PM=dnf ;;
    sles|opensuse-leap|opensuse-tumbleweed) PM=zypper ;;
    arch|manjaro|manjaro-arm|endeavouros) PM=pacman ;;
    alpine) PM=apk ;;
    *) PM="" ;;
esac
"#;

/// One package with an update waiting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PendingUpdate {
    /// The name of the package, as it is given to update it.
    pub name: String,
    /// The version installed; `None` where the package manager does not say.
    pub installed: Option<String>,
    /// The version it would go to.
    pub candidate: String,
    /// Whether the update comes from a security repository; `None` where the
    /// package manager does not tell.
    pub security: Option<bool>,
}

/// The updates a package manager of a server has waiting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct PendingUpdates {
    /// Whether the server has a package manager this reads.
    pub supported: bool,
    /// The package manager: `apt`, `dnf`, `zypper`, `pacman` or `apk`.
    pub package_manager: Option<String>,
    /// The `ID` of `/etc/os-release`.
    pub os_id: String,
    /// Whether the server asks for a reboot to finish an update.
    pub reboot_required: bool,
    /// Whether the lists of packages could be read.
    pub check_succeeded: bool,
    /// Why the lists could not be read, when they could not.
    pub error: Option<String>,
    /// When the check ran, as a Unix time in seconds.
    pub checked_at: Option<i64>,
    /// The packages with an update from a security repository.
    pub pending_security_updates: Vec<String>,
    /// The packages whose update needs the reboot.
    pub reboot_required_by: Vec<String>,
    /// Every package with an update.
    pub updates: Vec<PendingUpdate>,
    /// How many packages have an update.
    pub total_updates: usize,
    /// The packages held back, which an update leaves alone.
    pub held: Vec<String>,
}

/// What a server does about security updates on its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AutomaticSecurityUpdates {
    /// Whether it can be configured on this server.
    pub supported: bool,
    /// Whether Oxploy turned it on.
    pub enabled: bool,
    /// The time of day it runs, as `HH:MM`; `None` where the timer of the
    /// distribution keeps its own.
    pub time: Option<String>,
}

/// Returns `true` when `time` is a time of day as `HH:MM`, `00:00` to `23:59`.
#[must_use]
pub fn is_time_of_day(time: &str) -> bool {
    let Some((hour, minute)) = time.split_once(':') else {
        return false;
    };
    let digits = |part: &str| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit());
    digits(hour)
        && digits(minute)
        && hour.parse::<u8>().is_ok_and(|h| h <= 23)
        && minute.parse::<u8>().is_ok_and(|m| m <= 59)
}

/// Returns `true` when `package` is a name every package manager takes as it
/// is: letters, digits and `._+:-`, and nothing a shell reads.
#[must_use]
pub fn is_package_name(package: &str) -> bool {
    !package.is_empty()
        && package.len() <= 200
        && package.chars().all(|c| c.is_ascii_alphanumeric() || "._+:-".contains(c))
}

/// Run a script on the server of `ctx`, whatever it exits with.
async fn exec(ctx: &ServerContext, script: &str) -> Result<ProcessOutput, InfraError> {
    ctx.executor().exec(&format!("{SUDO_PREAMBLE}\n{script}")).await
}

/// Run a script on the server of `ctx` and return what it wrote to stdout.
/// The script stops at its first command that fails.
///
/// # Errors
///
/// [`SecurityError::Failed`] with the last line the script wrote to stderr;
/// [`SecurityError::Infra`] where the server cannot be reached.
async fn run(ctx: &ServerContext, script: &str) -> Result<String, SecurityError> {
    let output = exec(ctx, &format!("set -e\n{script}")).await?;
    if output.exit_code != 0 {
        return Err(SecurityError::Failed(reason(&output)));
    }
    Ok(output.stdout)
}

/// List the updates, four columns to a package separated by a tab: its name,
/// the version installed or `?`, the version it would go to, and whether it
/// comes from a security repository, which `pacman` and `apk` cannot tell.
const CHECK_SCRIPT: &str = r#"
ERR=""
HELD=""
echo "<<manager"
__READ_MANAGER__
echo "${PM:-}"
echo "<<os"
echo "${ID:-unknown}"
echo "<<checkedAt"
date +%s
echo "<<updates"
case "$PM" in
apt)
    $SUDO env DEBIAN_FRONTEND=noninteractive apt-get update -qq >/dev/null 2>&1 || ERR="apt-get update failed"
    LANG=C apt list --upgradable 2>/dev/null | awk 'NF >= 3 && $1 !~ /^Listing/ && $1 !~ /^[0-9]/ {
        n = $1; repo = ""
        if (index(n, "/") > 0) { repo = substr(n, index(n, "/") + 1); n = substr(n, 1, index(n, "/") - 1) }
        old = "?"
        if (match($0, /upgradable from: [^]]+/)) { old = substr($0, RSTART + 17, RLENGTH - 17); gsub(/^ +| +$/, "", old) }
        printf "%s\t%s\t%s\t%s\n", n, old, $2, (index(repo, "-security") > 0 ? "true" : "false")
    }'
    HELD=$(apt-mark showhold 2>/dev/null)
    ;;
dnf)
    BIN=dnf; command -v dnf >/dev/null 2>&1 || BIN=yum
    SECRC=0
    SEC=$($SUDO env LANG=C "$BIN" -q updateinfo list --security 2>/dev/null | tr ' ' '\n' \
        | grep -E "\.(__ARCHES__)$" \
        | sed -E 's/\.[^.]+$//; s/-[^-]+$//; s/-[^-]+$//' | sort -u) || SECRC=1
    OUT=$($SUDO env LANG=C "$BIN" -q check-update 2>/dev/null); rc=$?
    if [ "$rc" -ne 0 ] && [ "$rc" -ne 100 ]; then ERR="$BIN check-update failed"; fi
    printf '%s\n' "$OUT" | awk '/^Obsoleting Packages/ { exit }
        NF == 3 && $1 != "Last" && $2 ~ /[0-9]/ {
            n = $1; sub(/\.(x86_64|aarch64|noarch|i686|i386|ppc64le|s390x|armv7hl|riscv64|src)$/, "", n)
            printf "%s\t%s\t%s\n", n, $2, $3
        }' | while IFS="$(printf '\t')" read -r n cand repo; do
        [ -n "$n" ] || continue
        installed=$($SUDO rpm -q --qf '%{VERSION}-%{RELEASE}' "$n" 2>/dev/null | grep -v 'not installed' | head -n 1)
        [ -n "$installed" ] || installed="?"
        if [ "$SECRC" -ne 0 ]; then sec=unknown
        elif printf '%s\n' "$SEC" | grep -qxF -- "$n"; then sec=true
        else sec=false; fi
        printf '%s\t%s\t%s\t%s\n' "$n" "$installed" "$cand" "$sec"
    done
    ;;
zypper)
    OUT=$($SUDO env LANG=C zypper --non-interactive --xmlout list-updates 2>/dev/null) || ERR="zypper list-updates failed"
    printf '%s\n' "$OUT" | awk '
        function attr(line, key,   s) {
            if (match(line, key "=\"")) { s = substr(line, RSTART + RLENGTH); sub(/".*/, "", s); return s }
            return ""
        }
        /<update / {
            if (attr($0, "kind") != "package") next
            o = attr($0, "edition-old")
            printf "%s\t%s\t%s\t%s\n", attr($0, "name"), (o == "" ? "?" : o), attr($0, "edition"), (attr($0, "category") == "security" ? "true" : "false")
        }'
    ;;
pacman)
    if command -v checkupdates >/dev/null 2>&1; then
        OUT=$(LANG=C checkupdates 2>/dev/null); rc=$?
        if [ "$rc" -gt 2 ]; then ERR="checkupdates failed"; fi
        printf '%s\n' "$OUT" | awk 'NF >= 4 && $2 == "->" { printf "%s\t%s\t%s\tunknown\n", $1, $1, $4 }'
    else
        ERR="checkupdates is not installed: install pacman-contrib"
    fi
    ;;
apk)
    $SUDO apk update -q >/dev/null 2>&1 || ERR="apk update failed"
    LANG=C apk list --upgradable 2>/dev/null | awk 'NF >= 2 {
        old = "?"
        if (match($0, /\([^)]*\)/)) { old = substr($0, RSTART + 1); sub(/[ )].*/, "", old) }
        n = $1; sub(/-[0-9][^ ]*$/, "", n)
        printf "%s\t%s\t%s\tunknown\n", n, old, $1
    }'
    ;;
"")
    ERR="no package manager that Oxploy reads"
    ;;
esac
echo "<<held"
printf '%s\n' "$HELD" | sort -u
echo "<<rebootPkgs"
$SUDO cat /var/run/reboot-required.pkgs 2>/dev/null | sort -u
echo "<<reboot"
REBOOT=unknown
if [ -f /var/run/reboot-required ]; then
    REBOOT=yes
elif command -v needrestart >/dev/null 2>&1; then
    k=$($SUDO needrestart -b 2>/dev/null | sed -n 's/^NEEDRESTART-KSTA: *//p' | head -n 1)
    case "$k" in 2|3) REBOOT=yes ;; 1) REBOOT=no ;; esac
elif command -v dnf >/dev/null 2>&1; then
    o=$($SUDO env LANG=C dnf needs-restarting -r 2>/dev/null)
    case "$o" in *"Reboot is required"*) REBOOT=yes ;; *"should not be necessary"*) REBOOT=no ;; esac
elif command -v zypper >/dev/null 2>&1; then
    $SUDO zypper -q needs-rebooting >/dev/null 2>&1; rc=$?
    if [ "$rc" -eq 102 ]; then REBOOT=yes; elif [ "$rc" -eq 0 ]; then REBOOT=no; fi
elif [ -d /var/lib/dpkg ]; then
    REBOOT=no
fi
echo "$REBOOT"
echo "<<error"
printf '%s\n' "$ERR"
"#;

/// Read the updates waiting on the server of `ctx`: the lists of packages
/// are refreshed first, as the check of upstream does.
///
/// # Errors
///
/// [`SecurityError::Infra`] when the server cannot be reached. A server
/// whose lists cannot be read is no error: it says so in
/// `check_succeeded`, with the reason in `error`.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn check_updates(ctx: &ServerContext) -> Result<PendingUpdates, SecurityError> {
    let script =
        CHECK_SCRIPT.replace("__READ_MANAGER__", READ_MANAGER).replace("__ARCHES__", RPM_ARCHES);
    let output = exec(ctx, &script).await?;
    let sections = split_sections(&output.stdout);
    let first = |section: &str| first_line(&sections, section);
    let lines = |section: &str| -> Vec<String> {
        sections.get(section).into_iter().flatten().map(|line| line.trim().to_owned()).collect()
    };
    let package_manager = first("manager").and_then(PackageManager::from_manager);
    let error = first("error").filter(|e| !e.is_empty()).map(str::to_owned);

    let mut updates = Vec::new();
    for line in sections.get("updates").into_iter().flatten() {
        let mut columns = line.split('\t').map(str::trim);
        let (Some(name), Some(installed), Some(candidate), security) =
            (columns.next(), columns.next(), columns.next(), columns.next())
        else {
            continue;
        };
        if name.is_empty() || candidate.is_empty() {
            continue;
        }
        updates.push(PendingUpdate {
            name: name.to_owned(),
            installed: (!installed.is_empty() && installed != "?").then(|| installed.to_owned()),
            candidate: candidate.to_owned(),
            security: match security.unwrap_or_default() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            },
        });
    }
    let pending_security_updates =
        updates.iter().filter(|u| u.security == Some(true)).map(|u| u.name.clone()).collect();
    let total_updates = updates.len();
    Ok(PendingUpdates {
        supported: package_manager.is_some(),
        package_manager: package_manager.map(PackageManager::as_str).map(str::to_owned),
        os_id: first("os").unwrap_or("unknown").to_owned(),
        reboot_required: first("reboot") == Some("yes"),
        check_succeeded: error.is_none(),
        error,
        checked_at: first("checkedAt").and_then(|at| at.parse::<i64>().ok()),
        pending_security_updates,
        reboot_required_by: lines("rebootPkgs"),
        updates,
        total_updates,
        held: lines("held"),
    })
}

const DPKG_RECOVERY: &str = r#"n=0
until out=$($SUDO env DEBIAN_FRONTEND=noninteractive dpkg --force-confdef --force-confold --configure -a 2>&1); do
    case "$out" in *"locked by another process"*|*"dpkg frontend lock"*|*"database lock"*) ;; *) printf '%s\n' "$out"; break ;; esac
    n=$((n+1))
    [ "$n" -ge 60 ] && { printf '%s\n' "$out" >&2; exit 100; }
    sleep 5
done"#;

/// The script that updates packages on `manager`: every one where `package`
/// is `None`. Nothing waits for an answer, and `apt` keeps a configuration
/// file that was changed and takes the default of the package for one that
/// was not.
fn update_script(manager: PackageManager, package: Option<&str>) -> String {
    let apt = "-y -o DPkg::Lock::Timeout=300 -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold";
    let apt_head = "env DEBIAN_FRONTEND=noninteractive";
    let apt_get = format!("$SUDO {apt_head} apt-get");
    let apt_update = format!("{DPKG_RECOVERY}\n{apt_get} -o DPkg::Lock::Timeout=300 update -qq");
    match (manager, package) {
        (PackageManager::Apt, None) => {
            format!("{apt_update} && {apt_get} {apt} --with-new-pkgs upgrade")
        }
        (PackageManager::Apt, Some(name)) => {
            format!("{apt_update} && {apt_get} {apt} install --only-upgrade '{name}'")
        }
        (PackageManager::Dnf, None) => "$SUDO dnf upgrade -y".to_owned(),
        (PackageManager::Dnf, Some(name)) => format!("$SUDO dnf upgrade -y '{name}'"),
        (PackageManager::Zypper, None) => "$SUDO zypper --non-interactive update".to_owned(),
        (PackageManager::Zypper, Some(name)) => {
            format!("$SUDO zypper --non-interactive update '{name}'")
        }
        (PackageManager::Pacman, None) => "$SUDO pacman -Syu --noconfirm".to_owned(),
        (PackageManager::Apk, None) => "$SUDO apk update && $SUDO apk upgrade".to_owned(),
        (PackageManager::Apk, Some(name)) => {
            format!("$SUDO apk update && $SUDO apk upgrade '{name}'")
        }
        // Refused by `update` before the script is built.
        (PackageManager::Pacman, Some(_)) => String::new(),
    }
}

/// The package manager of the server of `ctx`.
///
/// # Errors
///
/// [`SecurityError::Refused`] where the server has none this reads;
/// [`SecurityError::Failed`] or [`SecurityError::Infra`] where it cannot be
/// asked.
async fn manager_of(ctx: &ServerContext) -> Result<PackageManager, SecurityError> {
    let id =
        run(ctx, "sed -n 's/^ID=//p' /etc/os-release 2>/dev/null | head -n 1 | tr -d '\"'").await?;
    PackageManager::from_distro(id.trim()).ok_or_else(|| {
        SecurityError::Refused("this server has no package manager that Oxploy updates".to_owned())
    })
}

/// Update `package` on the server of `ctx`, or every package where it is
/// `None`, and return what the package manager wrote and how it ended.
///
/// # Errors
///
/// [`SecurityError::Refused`] where the server has no package manager this
/// reads, where one package cannot be updated on its own, or where the name
/// is not one a package manager takes as it is; [`SecurityError::Infra`]
/// where the server cannot be reached. A package manager that did not do it
/// is no error here: its exit code is returned.
#[instrument(skip_all, fields(package))]
#[allow(clippy::future_not_send)]
pub async fn update(
    ctx: &ServerContext,
    package: Option<&str>,
) -> Result<ProcessOutput, SecurityError> {
    let manager = manager_of(ctx).await?;
    if let Some(name) = package {
        if !is_package_name(name) {
            return Err(SecurityError::Refused(
                "Package names hold letters, digits and . _ + : - alone".to_owned(),
            ));
        }
        if !manager.updates_one_package() {
            return Err(SecurityError::Refused(format!(
                "{} supports a full upgrade alone: update every package",
                manager.as_str()
            )));
        }
    }
    let script = update_script(manager, package);
    Ok(exec(ctx, &script).await?)
}

/// The drop-in that runs the timer of the automatic updates at `time` of day.
fn timer_drop_in(time: &str) -> String {
    format!("[Timer]\nOnCalendar=\nOnCalendar=*-*-* {time}\nRandomizedDelaySec=0\n")
}

/// The file of `apt` that lets `unattended-upgrades` install the security
/// updates alone: the security origins, and nothing else.
const APT_AUTOMATIC_CONTENT: &str = r#"// Managed by Oxploy: install security updates only.
APT::Periodic::Update-Package-Lists "1";
APT::Periodic::Unattended-Upgrade "1";
#clear Unattended-Upgrade::Allowed-Origins;
#clear Unattended-Upgrade::Origins-Pattern;
Unattended-Upgrade::Origins-Pattern {
    "origin=Debian,codename=${distro_codename}-security,label=Debian-Security";
    "origin=Debian,codename=${distro_codename},label=Debian-Security";
    "origin=Ubuntu,archive=${distro_codename}-security";
    "origin=UbuntuESMApps,archive=${distro_codename}-apps-security";
    "origin=UbuntuESM,archive=${distro_codename}-infra-security";
};
"#;

fn b64(content: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(content)
}

/// The timer of the `dnf-automatic` that is installed: that of dnf5, else
/// that of dnf4; its name is in `t`.
const DNF_TIMER: &str = "t=dnf-automatic.timer; [ -e /usr/lib/systemd/system/dnf5-automatic.timer ] && t=dnf5-automatic.timer";

const AUTOMATIC_STATUS_SCRIPT: &str = r#"
__READ_MANAGER__
echo "<<manager"
echo "${PM:-}"
echo "<<aptEnabled"
if $SUDO grep -qs "Managed by Oxploy" /etc/apt/apt.conf.d/52oxploy-unattended-upgrades; then echo true; else echo false; fi
echo "<<aptTime"
$SUDO sed -n 's/^OnCalendar=\*-\*-\* \(.*\)$/\1/p' /etc/systemd/system/apt-daily-upgrade.timer.d/oxploy.conf 2>/dev/null | head -n 1
echo "<<dnfEnabled"
__DNF_TIMER__
security=no; apply=no; on=no
$SUDO grep -qsE '^[[:space:]]*upgrade_type[[:space:]]*=[[:space:]]*security' /etc/dnf/automatic.conf && security=yes
$SUDO grep -qsE '^[[:space:]]*apply_updates[[:space:]]*=[[:space:]]*(yes|True|1|true)' /etc/dnf/automatic.conf && apply=yes
$SUDO systemctl is-enabled "$t" >/dev/null 2>&1 && on=yes
if [ "$security" = yes ] && [ "$apply" = yes ] && [ "$on" = yes ]; then echo true; else echo false; fi
echo "<<dnfTime"
$SUDO sed -n 's/^OnCalendar=\*-\*-\* \(.*\)$/\1/p' "/etc/systemd/system/$t.d/oxploy.conf" 2>/dev/null | head -n 1
"#;

/// Read whether automatic security updates are on for the server of `ctx`.
///
/// # Errors
///
/// [`SecurityError::Infra`] when the server cannot be reached.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn automatic_security_updates(
    ctx: &ServerContext,
) -> Result<AutomaticSecurityUpdates, SecurityError> {
    let script = AUTOMATIC_STATUS_SCRIPT
        .replace("__READ_MANAGER__", READ_MANAGER)
        .replace("__DNF_TIMER__", DNF_TIMER);
    let output = exec(ctx, &script).await?;
    let sections = split_sections(&output.stdout);
    let first = |section: &str| first_line(&sections, section);
    let flag = |section: &str| first(section) == Some("true");
    let time =
        |section: &str| first(section).filter(|line| is_time_of_day(line)).map(str::to_owned);
    let manager = first("manager").and_then(PackageManager::from_manager);
    Ok(match manager {
        Some(apt @ (PackageManager::Apt | PackageManager::Dnf)) => AutomaticSecurityUpdates {
            supported: true,
            enabled: flag(if apt == PackageManager::Apt { "aptEnabled" } else { "dnfEnabled" }),
            time: time(if apt == PackageManager::Apt { "aptTime" } else { "dnfTime" }),
        },
        _ => AutomaticSecurityUpdates { supported: false, enabled: false, time: None },
    })
}

/// Turn automatic security updates on or off on the server of `ctx`, at
/// `time` of day where they are turned on: the timer of the distribution
/// keeps its own where it is `None`.
///
/// On `apt` it is `unattended-upgrades` with a file of Oxploy's that allows
/// the security origins alone; on `dnf` it is `dnf-automatic`, told to apply
/// the security updates. Turning them off removes what Oxploy wrote, and
/// leaves what the distribution installed.
///
/// # Errors
///
/// [`SecurityError::Refused`] where the server cannot be configured so, or
/// the time is not one; [`SecurityError::Failed`] where the server did not
/// do it; [`SecurityError::Infra`] where it cannot be reached.
#[instrument(skip_all, fields(enabled))]
#[allow(clippy::future_not_send)]
pub async fn configure_automatic_security_updates(
    ctx: &ServerContext,
    enabled: bool,
    time: Option<&str>,
) -> Result<(), SecurityError> {
    let manager = manager_of(ctx).await?;
    if !manager.has_automatic_security_updates() {
        return Err(SecurityError::Refused(format!(
            "automatic security updates are not supported for {}",
            manager.as_str()
        )));
    }
    if let Some(time) = time
        && !is_time_of_day(time)
    {
        return Err(SecurityError::Refused("the time must be HH:MM, 00:00 to 23:59".to_owned()));
    }
    let apt_file = b64(APT_AUTOMATIC_CONTENT);
    let drop_in = b64(&timer_drop_in(time.unwrap_or("")));
    let script = match (manager, enabled) {
        (PackageManager::Apt, true) => format!(
            r#"
command -v unattended-upgrade >/dev/null 2>&1 || {{ $SUDO env DEBIAN_FRONTEND=noninteractive apt-get update -qq && $SUDO env DEBIAN_FRONTEND=noninteractive apt-get install -y unattended-upgrades; }}
$SUDO mkdir -p /etc/apt/apt.conf.d /etc/systemd/system/apt-daily-upgrade.timer.d
printf '%s' '{apt_file}' | base64 -d | $SUDO tee /etc/apt/apt.conf.d/52oxploy-unattended-upgrades >/dev/null
printf '%s' '{drop_in}' | base64 -d | $SUDO tee /etc/systemd/system/apt-daily-upgrade.timer.d/oxploy.conf >/dev/null
$SUDO chmod 644 /etc/apt/apt.conf.d/52oxploy-unattended-upgrades /etc/systemd/system/apt-daily-upgrade.timer.d/oxploy.conf
$SUDO systemctl daemon-reload
$SUDO systemctl enable --now apt-daily.timer apt-daily-upgrade.timer
"#
        ),
        (PackageManager::Apt, false) => r#"
$SUDO rm -f /etc/apt/apt.conf.d/52oxploy-unattended-upgrades /etc/systemd/system/apt-daily-upgrade.timer.d/oxploy.conf
$SUDO systemctl daemon-reload
"#
        .to_owned(),
        (PackageManager::Dnf, true) => format!(
            r#"
$SUDO dnf install -y dnf-automatic
$SUDO sh -c 'set -e; f=/etc/dnf/automatic.conf; touch "$f"; sed -i -E "/^[[:space:]]*(upgrade_type|apply_updates)[[:space:]]*=/d" "$f"; grep -q "^\[commands\]" "$f" || printf "\n[commands]\n" >> "$f"; sed -i -e "/^\[commands\]/a upgrade_type = security" -e "/^\[commands\]/a apply_updates = yes" "$f"; chmod 644 "$f"'
{DNF_TIMER}
$SUDO mkdir -p "/etc/systemd/system/$t.d"
printf '%s' '{drop_in}' | base64 -d | $SUDO tee "/etc/systemd/system/$t.d/oxploy.conf" >/dev/null
$SUDO chmod 644 "/etc/systemd/system/$t.d/oxploy.conf"
$SUDO systemctl daemon-reload
$SUDO systemctl enable --now "$t"
"#
        ),
        (PackageManager::Dnf, false) => format!(
            r#"
{DNF_TIMER}
if [ -e "/usr/lib/systemd/system/$t" ]; then $SUDO systemctl disable --now "$t"; fi
$SUDO rm -f "/etc/systemd/system/$t.d/oxploy.conf"
$SUDO systemctl daemon-reload
"#
        ),
        // Neither of the others supports it, which was refused above.
        _ => return Err(SecurityError::Refused(
            "automatic security updates are not supported for this server".to_owned(),
        )),
    };
    run(ctx, &script).await.map(|_| ())
}

/// Start the reboot of the server of `ctx`.
///
/// It starts five seconds from now, so that the command returns before the
/// connection drops: `systemd-run` runs it outside of the session, and other
/// systems get a detached `reboot`.
///
/// # Errors
///
/// [`SecurityError::Failed`] where the reboot could not be started;
/// [`SecurityError::Infra`] where the server cannot be reached.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn reboot(ctx: &ServerContext) -> Result<(), SecurityError> {
    let output = run(
        ctx,
        r#"
if command -v systemd-run >/dev/null 2>&1; then
    $SUDO systemd-run --on-active=5 --timer-property=AccuracySec=1s systemctl reboot >/dev/null 2>&1 || exit 1
else
    nohup sh -c "sleep 5; $SUDO reboot" >/dev/null 2>&1 </dev/null &
fi
echo REBOOT_SCHEDULED
"#,
    )
    .await?;
    if !output.contains("REBOOT_SCHEDULED") {
        return Err(SecurityError::Failed("the reboot could not be started".to_owned()));
    }
    Ok(())
}

/// The time the kernel of the server of `ctx` was started, in seconds since
/// the epoch; `None` where it cannot be read.
///
/// # Errors
///
/// [`SecurityError::Infra`] when the server cannot be reached.
#[instrument(skip_all)]
#[allow(clippy::future_not_send)]
pub async fn boot_time(ctx: &ServerContext) -> Result<Option<i64>, SecurityError> {
    let output = run(ctx, "sed -n 's/^btime //p' /proc/stat | head -n 1").await?;
    Ok(output.trim().parse::<i64>().ok())
}

/// How long a reboot gets: until SSH answers again from another boot, and
/// as long again for Docker to answer after it.
pub const REBOOT_TIMEOUT: Duration = Duration::from_secs(600);

/// The time between two probes of a server that reboots.
pub const REBOOT_PROBE_INTERVAL: Duration = Duration::from_secs(3);
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_manager_follows_the_distro() {
        for id in ["ubuntu", "debian", "linuxmint", "pop", "kali", "raspbian"] {
            assert_eq!(PackageManager::from_distro(id), Some(PackageManager::Apt), "{id}");
        }
        for id in ["fedora", "almalinux", "rocky", "centos", "rhel", "ol", "amzn"] {
            assert_eq!(PackageManager::from_distro(id), Some(PackageManager::Dnf), "{id}");
        }
        for id in ["sles", "opensuse-leap", "opensuse-tumbleweed"] {
            assert_eq!(PackageManager::from_distro(id), Some(PackageManager::Zypper), "{id}");
        }
        for id in ["arch", "manjaro", "manjaro-arm", "endeavouros"] {
            assert_eq!(PackageManager::from_distro(id), Some(PackageManager::Pacman), "{id}");
        }
        assert_eq!(PackageManager::from_distro("alpine"), Some(PackageManager::Apk));
        assert_eq!(PackageManager::from_distro("nixos"), None);
        assert_eq!(PackageManager::from_distro(""), None);
        for (name, manager) in [
            ("apt", PackageManager::Apt),
            ("dnf", PackageManager::Dnf),
            ("zypper", PackageManager::Zypper),
            ("pacman", PackageManager::Pacman),
            ("apk", PackageManager::Apk),
        ] {
            assert_eq!(PackageManager::from_manager(name), Some(manager), "{name}");
        }
        assert_eq!(PackageManager::from_manager("debian"), None);
        assert_eq!(PackageManager::from_manager(""), None);
        assert_eq!(PackageManager::Apt.as_str(), "apt");
        assert_eq!(PackageManager::Dnf.as_str(), "dnf");
        assert_eq!(PackageManager::Zypper.as_str(), "zypper");
        assert_eq!(PackageManager::Pacman.as_str(), "pacman");
        assert_eq!(PackageManager::Apk.as_str(), "apk");
        assert!(!PackageManager::Pacman.updates_one_package());
        assert!(PackageManager::Apt.updates_one_package());
        assert!(PackageManager::Apt.has_automatic_security_updates());
        assert!(PackageManager::Dnf.has_automatic_security_updates());
        assert!(!PackageManager::Apk.has_automatic_security_updates());
        assert!(!PackageManager::Zypper.has_automatic_security_updates());
        assert!(!PackageManager::Pacman.has_automatic_security_updates());
        for marker in ["PM=apt", "PM=dnf", "PM=zypper", "PM=pacman", "PM=apk"] {
            assert!(READ_MANAGER.contains(marker), "READ_MANAGER must set {marker}");
        }
    }

    #[cfg(unix)]
    fn run_with_stubs(dpkg: &str) -> (i32, String) {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        for (name, body) in
            [("dpkg", dpkg), ("apt-get", "echo \"apt-get $*\" >> \"$LOG\""), ("sleep", "exit 0")]
        {
            let path = dir.path().join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let log = dir.path().join("log");
        std::fs::write(&log, "").unwrap();
        let path = format!("{}:/usr/bin:/bin", dir.path().display());
        let status = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("SUDO=\n{}", update_script(PackageManager::Apt, None)))
            .env("PATH", path)
            .env("LOG", &log)
            .output()
            .unwrap()
            .status;
        (status.code().unwrap(), std::fs::read_to_string(&log).unwrap())
    }

    #[cfg(unix)]
    #[test]
    fn apt_recovers_dpkg_and_waits_for_the_lock_for_a_bounded_time() {
        let (code, log) = run_with_stubs("echo \"dpkg $*\" >> \"$LOG\"");
        assert_eq!(code, 0, "{log}");
        let lines: Vec<&str> = log.lines().collect();
        assert!(lines[0].starts_with("dpkg ") && lines[0].ends_with("--configure -a"), "{log}");
        assert!(lines[1].ends_with("update -qq"), "{log}");
        assert!(lines[2].contains("--with-new-pkgs upgrade"), "{log}");
        assert!(lines[2].contains("DPkg::Lock::Timeout=300"), "{log}");

        let (code, log) = run_with_stubs(
            "echo dpkg >> \"$LOG\"; echo 'dpkg: error: dpkg frontend lock is locked' >&2; exit 2",
        );
        assert_eq!(code, 100, "{log}");
        assert_eq!(log.lines().count(), 60, "{log}");

        let (code, log) = run_with_stubs("echo 'dpkg: error processing package' >&2; exit 1");
        assert_eq!(code, 0, "{log}");
        assert!(log.contains("--with-new-pkgs upgrade"), "{log}");
    }

    #[test]
    fn update_script_branches_per_manager() {
        let apt_all = update_script(PackageManager::Apt, None);
        assert!(apt_all.contains("apt-get"), "{apt_all}");
        assert!(apt_all.contains("--force-confdef"), "{apt_all}");
        let apt_one = update_script(PackageManager::Apt, Some("curl"));
        assert!(apt_one.contains("install --only-upgrade 'curl'"), "{apt_one}");
        assert!(update_script(PackageManager::Dnf, None).contains("dnf upgrade -y"));
        assert!(update_script(PackageManager::Dnf, Some("curl")).contains("dnf upgrade -y 'curl'"));
        assert!(
            update_script(PackageManager::Zypper, None).contains("zypper --non-interactive update")
        );
        assert!(update_script(PackageManager::Pacman, None).contains("pacman -Syu --noconfirm"));
        assert_eq!(update_script(PackageManager::Pacman, Some("curl")), "");
        assert!(update_script(PackageManager::Apk, None).contains("apk upgrade"));
        assert!(update_script(PackageManager::Apk, Some("curl")).contains("apk upgrade 'curl'"));
    }

    #[test]
    fn validators() {
        assert!(is_time_of_day("00:00"));
        assert!(is_time_of_day("23:59"));
        assert!(!is_time_of_day("24:00"));
        assert!(!is_time_of_day("12:60"));
        assert!(!is_time_of_day("1:00"));
        assert!(!is_time_of_day("noon"));
        assert!(is_package_name("curl"));
        assert!(is_package_name("libfoo++1.2-3"));
        assert!(!is_package_name(""));
        assert!(!is_package_name("curl;rm -rf /"));
        assert!(!is_package_name("curl && id"));
        assert!(!is_package_name("$(id)"));
    }
}
