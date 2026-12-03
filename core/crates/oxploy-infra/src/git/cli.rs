//! Cloning through the `git` CLI, for the one thing git2 cannot do: Git LFS
//! (SRC-008).
//!
//! Only [`clone_repository`](super::clone_repository) with
//! `git_lfs_enabled` comes here; every other clone stays on git2. The CLI
//! runs from an argument vector and never through a shell, and a credential
//! reaches it only through the child's environment, where the user running
//! Oxploy alone can read it. The LFS filter is set on the command line, so
//! the clone does not depend on `git lfs install` having run for this user.

use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{CloneOptions, CloneResult, GitAuth};
use crate::error::InfraError;

/// Where the credential helper reads the username from.
const ENV_GIT_USER: &str = "OXPLOY_GIT_USER";

/// Where the credential helper reads the password or token from.
const ENV_GIT_PASSWORD: &str = "OXPLOY_GIT_PASSWORD";

/// The user git2 falls back to when neither the URL nor the auth names one.
const DEFAULT_GIT_USER: &str = "git";

/// A git credential helper that answers from its environment. Its text holds
/// no secret: the two fixed names above are all it reads.
const CREDENTIAL_HELPER: &str = "!f() { if test \"$1\" = get; then printf 'username=%s\\npassword=%s\\n' \"$OXPLOY_GIT_USER\" \"$OXPLOY_GIT_PASSWORD\"; fi; }; f";

/// What `git lfs install` would write, so the clone needs no global config.
const LFS_FILTER: [&str; 4] = [
    "filter.lfs.smudge=git-lfs smudge -- %f",
    "filter.lfs.clean=git-lfs clean -- %f",
    "filter.lfs.process=git-lfs filter-process",
    "filter.lfs.required=true",
];

/// The first line of every Git LFS pointer file.
const LFS_POINTER_PREFIX: &[u8] = b"version https://git-lfs.github.com/spec/v1";

/// How much of a failed command's stderr is kept.
const STDERR_TAIL_CHARS: usize = 2000;

/// How many pointer files an error names.
const POINTER_NAMES_IN_ERROR: usize = 5;

/// Clone `url` through the `git` CLI, replacing Git LFS pointers with their
/// files, as `options` says. A key given as content is written to a private
/// file for the clone and removed afterwards.
pub(super) fn clone_with_lfs(
    url: &str,
    target_path: &Path,
    auth: &GitAuth,
    options: &CloneOptions,
) -> Result<CloneResult, InfraError> {
    let temp_key = match (&auth.ssh_key_path, &auth.ssh_key_content) {
        (None, Some(content)) => Some(write_temp_key(content)?),
        _ => None,
    };
    let result = clone_with_key(url, target_path, auth, options, temp_key.as_deref());
    if let Some(path) = &temp_key
        && let Err(error) = std::fs::remove_file(path)
    {
        tracing::warn!(path = %path.display(), error = %error, "failed to remove temporary git ssh key");
    }
    result
}

/// The `git` settings one clone runs with.
struct CliSetup {
    /// `GIT_SSH_COMMAND` for the clone.
    ssh_command: String,
    /// The `-c` settings every command of the clone starts with.
    config: Vec<String>,
    /// The username for the credential helper.
    git_user: Option<String>,
    /// The password or token for the credential helper.
    password: Option<String>,
}

impl CliSetup {
    /// Resolve the auth and the URL into what the `git` CLI can be given.
    fn prepare(auth: &GitAuth, url: &str, temp_key: Option<&Path>) -> Result<Self, InfraError> {
        let key = match auth.ssh_key_path.as_deref() {
            Some(path) => Some(path),
            None => match temp_key {
                Some(path) => {
                    Some(path.to_str().ok_or_else(|| InfraError::InvalidPath(path.to_path_buf()))?)
                }
                None => None,
            },
        };
        let ssh_command = match key {
            Some(key) => {
                if auth.password.is_some() {
                    return Err(InfraError::OperationFailed(
                        "a passphrase-protected SSH key cannot clone a Git LFS repository, \
                         because the git CLI cannot be given the passphrase; use a deploy key \
                         without one"
                            .to_owned(),
                    ));
                }
                format!(
                    "ssh -i {} -o IdentitiesOnly=yes -o StrictHostKeyChecking=accept-new",
                    single_quote(key)
                )
            }
            None => "ssh -o StrictHostKeyChecking=accept-new".to_owned(),
        };

        let mut config = Vec::new();
        let mut git_user = None;
        let mut password = None;
        if let Some(secret) = auth.password.as_deref().filter(|secret| !secret.is_empty()) {
            // A user and a password written into the URL are used as they
            // are; git does not ask a helper for them.
            let url_userinfo = http_url_userinfo(url);
            if !url_userinfo.is_some_and(|(_, has_password)| has_password) {
                git_user = Some(
                    url_userinfo
                        .map(|(user, _)| user)
                        .or(auth.username.as_deref())
                        .unwrap_or(DEFAULT_GIT_USER)
                        .to_owned(),
                );
                // An empty helper first, so whatever the host has configured
                // is not asked.
                config.push("credential.helper=".to_owned());
                config.push(format!("credential.helper={CREDENTIAL_HELPER}"));
                password = Some(secret.to_owned());
            }
        }
        config.extend(LFS_FILTER.iter().map(|setting| (*setting).to_owned()));

        Ok(Self { ssh_command, config, git_user, password })
    }

    /// `git`, set up for this clone.
    fn git(&self) -> Command {
        let mut command = Command::new("git");
        for setting in &self.config {
            command.arg("-c").arg(setting);
        }
        command.env("GIT_TERMINAL_PROMPT", "0");
        command.env_remove("GIT_LFS_SKIP_SMUDGE");
        command.env("GIT_SSH_COMMAND", &self.ssh_command);
        if let Some(git_user) = &self.git_user {
            command.env(ENV_GIT_USER, git_user);
        }
        if let Some(password) = &self.password {
            command.env(ENV_GIT_PASSWORD, password);
        }
        command
    }

    /// `text` with the secrets of this clone taken out.
    fn redact(&self, text: &str) -> String {
        let text = redact_url_passwords(text);
        match &self.password {
            Some(password) => text.replace(password.as_str(), "***"),
            None => text,
        }
    }
}

/// Clone with the key of [`GitAuth::ssh_key_content`] already in `temp_key`.
fn clone_with_key(
    url: &str,
    target_path: &Path,
    auth: &GitAuth,
    options: &CloneOptions,
    temp_key: Option<&Path>,
) -> Result<CloneResult, InfraError> {
    let setup = CliSetup::prepare(auth, url, temp_key)?;
    let in_clone = Some(target_path);

    run(&setup, setup.git().args(["lfs", "version"]), None).map_err(|error| {
        InfraError::OperationFailed(format!(
            "Git LFS is enabled, but git-lfs does not run on this host (provisioning installs it): {error}"
        ))
    })?;

    let mut command = setup.git();
    command.arg("clone");
    if options.shallow {
        command.arg("--depth=1");
    }
    if let Some(branch) = &options.branch {
        command.arg("-b").arg(branch);
    }
    if options.enable_submodules {
        command.arg("--recurse-submodules");
        if options.shallow {
            command.arg("--shallow-submodules");
        }
    }
    run(&setup, command.arg("--").arg(url).arg(target_path), None)?;

    let checked_out =
        run(&setup, setup.git().args(["rev-parse", "--abbrev-ref", "HEAD"]), in_clone)?;
    let mut branch = checked_out.trim().to_owned();
    if branch == "HEAD" {
        branch = options.branch.clone().unwrap_or_else(|| "unknown".to_owned());
    }

    if let Some(sha) = options.commit_sha.as_deref() {
        pin(&setup, target_path, options, sha)?;
    }

    let commit_sha = run(&setup, setup.git().args(["rev-parse", "HEAD"]), in_clone)?;
    let commit_sha = commit_sha.trim().to_owned();
    if let Some(sha) = options.commit_sha.as_deref()
        && !commit_sha.starts_with(sha)
    {
        return Err(InfraError::OperationFailed(format!(
            "checked out {commit_sha} where commit {sha} was asked for"
        )));
    }

    let pointers = lfs_pointers(&setup, target_path)?;
    if !pointers.is_empty() {
        let named =
            pointers.iter().take(POINTER_NAMES_IN_ERROR).cloned().collect::<Vec<_>>().join(", ");
        return Err(InfraError::OperationFailed(format!(
            "Git LFS left {} file(s) as pointers, so the build would use placeholder text in \
             their place: {named}",
            pointers.len()
        )));
    }

    Ok(CloneResult {
        path: target_path.to_string_lossy().to_string(),
        default_branch: branch,
        commit_sha: Some(commit_sha),
    })
}

/// Check out the pinned commit `sha` of the clone in `target_path`, fetching
/// what the clone lacks first.
fn pin(
    setup: &CliSetup,
    target_path: &Path,
    options: &CloneOptions,
    sha: &str,
) -> Result<(), InfraError> {
    let in_clone = Some(target_path);
    let holds = || {
        let object = format!("{sha}^{{commit}}");
        run(setup, setup.git().args(["cat-file", "-e", &object]), in_clone).is_ok()
    };

    if !holds() {
        // One commit straight from the server: every server that lets a
        // client ask for a commit by its SHA serves it this way.
        let mut by_sha = setup.git();
        by_sha.args(["fetch", "--depth=1", "origin", sha]);
        if run(setup, &mut by_sha, in_clone).is_err() {
            // The server serves only what a ref names: take the whole history.
            let mut all = setup.git();
            all.arg("fetch");
            if target_path.join(".git").join("shallow").exists() {
                all.arg("--unshallow");
            }
            run(setup, all.arg("origin"), in_clone)?;
        }
    }
    if !holds() {
        // The repository URL is left out: it may carry a token.
        return Err(InfraError::OperationFailed(format!("commit {sha} is not in the repository")));
    }
    run(setup, setup.git().args(["checkout", "--detach", sha]), in_clone)?;

    if options.enable_submodules {
        let mut submodules = setup.git();
        submodules.args(["submodule", "update", "--init", "--recursive"]);
        if options.shallow {
            submodules.arg("--depth=1");
        }
        run(setup, &mut submodules, in_clone)?;
    }
    Ok(())
}

/// The files Git LFS tracks in the clone that are still pointers.
fn lfs_pointers(setup: &CliSetup, target_path: &Path) -> Result<Vec<String>, InfraError> {
    let listed =
        run(setup, setup.git().args(["lfs", "ls-files", "--name-only"]), Some(target_path))?;
    Ok(listed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|path| is_pointer(&target_path.join(path)))
        .map(str::to_owned)
        .collect())
}

/// Whether the file at `path` starts with the Git LFS pointer header.
fn is_pointer(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut head = [0; LFS_POINTER_PREFIX.len()];
    let Ok(read) = file.read(&mut head) else {
        return false;
    };
    &head[..read] == LFS_POINTER_PREFIX
}

/// Run `git` in `dir`, and return its standard output. When it fails, its
/// standard error, without the secrets of the clone, is the error.
fn run(setup: &CliSetup, command: &mut Command, dir: Option<&Path>) -> Result<String, InfraError> {
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    let what = setup.redact(&command_words(command));
    let output = command.output().map_err(|error| {
        if error.kind() == ErrorKind::NotFound {
            InfraError::OperationFailed(
                "the git CLI is not installed on this host; cloning a Git LFS repository needs it"
                    .to_owned(),
            )
        } else {
            InfraError::Io(error)
        }
    })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let stderr = setup.redact(&String::from_utf8_lossy(&output.stderr));
    Err(InfraError::OperationFailed(format!(
        "git {what} failed ({}) in {}: {}",
        output.status,
        dir.unwrap_or_else(|| Path::new(".")).display(),
        tail(&stderr)
    )))
}

/// The `git` arguments of `command` that say what it does: its subcommand
/// and operands, without the `-c` settings.
fn command_words(command: &Command) -> String {
    let mut words = Vec::new();
    let mut args = command.get_args();
    while let Some(arg) = args.next() {
        if arg == "-c" {
            args.next();
            continue;
        }
        words.push(arg.to_string_lossy());
    }
    words.join(" ")
}

/// The end of `text`, at most [`STDERR_TAIL_CHARS`] characters of it.
fn tail(text: &str) -> String {
    let start = text.char_indices().rev().nth(STDERR_TAIL_CHARS - 1).map_or(0, |(i, _)| i);
    text[start..].trim().to_owned()
}

/// `text` with every password written into a URL cut down to `***`.
fn redact_url_passwords(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(scheme_end) = rest.find("://") {
        let (before, after) = rest.split_at(scheme_end + "://".len());
        out.push_str(before);
        let authority_end = after.find(['/', '?', '#']).unwrap_or(after.len());
        let (authority, behind) = after.split_at(authority_end);
        match (authority.rfind('@'), authority.find(':')) {
            (Some(at), Some(colon)) if colon < at => {
                out.push_str(&authority[..colon]);
                out.push_str(":***");
                out.push_str(&authority[at..]);
            }
            _ => out.push_str(authority),
        }
        rest = behind;
    }
    out.push_str(rest);
    out
}

/// The user a `http://` or `https://` URL names, and whether the URL also
/// carries a password.
fn http_url_userinfo(url: &str) -> Option<(&str, bool)> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let (userinfo, _host) = authority.rsplit_once('@')?;
    match userinfo.split_once(':') {
        Some((user, _)) => Some((user, true)),
        None => Some((userinfo, false)),
    }
}

/// `text` in single quotes, for a shell command line.
fn single_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Write a key given as content to a file under the temp dir that only its
/// owner can read, from the moment it exists.
fn write_temp_key(content: &str) -> Result<PathBuf, InfraError> {
    use std::os::unix::fs::OpenOptionsExt;

    let nanos =
        SystemTime::now().duration_since(UNIX_EPOCH).map_err(std::io::Error::other)?.as_nanos();
    let path = std::env::temp_dir().join(format!("oxploy-git-key-{}-{nanos}", std::process::id()));
    let mut file =
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?;
    if let Err(error) = file.write_all(content.as_bytes()) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(error.into());
    }
    Ok(path)
}
