//! Cloning through the `git` CLI, for the one thing git2 cannot do: Git LFS
//! (SRC-008).
//!
//! Only [`clone_repository`](super::clone_repository) with
//! `git_lfs_enabled` comes here; every other clone stays on git2. The CLI
//! runs from an argument vector and never through a shell, and a credential
//! reaches it only through the child's environment, where the user running
//! Oxploy alone can read it. The credential helper answers the host of the
//! clone alone, and a submodule on another host is refused before anything
//! is fetched from it (SRC-013). The LFS filter is set on the command line,
//! so the clone does not depend on `git lfs install` having run for this
//! user.

use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use super::operations::{Endpoint, check_submodule_host};
use super::{CloneOptions, CloneResult, GitAuth};
use crate::error::InfraError;

/// Where the credential helper reads the username from.
const ENV_GIT_USER: &str = "OXPLOY_GIT_USER";

/// Where the credential helper reads the password or token from.
const ENV_GIT_PASSWORD: &str = "OXPLOY_GIT_PASSWORD";

/// Where the credential helper reads the host it may answer for from: the
/// host of the clone's URL, as the URL writes it.
const ENV_GIT_HOST: &str = "OXPLOY_GIT_HOST";

/// Set when the clone is over HTTPS. The helper then answers over HTTPS
/// alone.
const ENV_GIT_HTTPS: &str = "OXPLOY_GIT_HTTPS";

/// The user git2 falls back to when neither the URL nor the auth names one.
const DEFAULT_GIT_USER: &str = "git";

/// A git credential helper that answers from its environment, to the host of
/// the clone alone. git describes the connection it asks for on the helper's
/// input, with `host=` and `protocol=` lines, and the helper answers only
/// when they are the clone's own. Its text holds no secret: the fixed names
/// above are all it reads.
const CREDENTIAL_HELPER: &str = "!f() { if test \"$1\" = get; then h=; p=; while IFS= read -r line; do case \"$line\" in host=*) h=\"${line#host=}\";; protocol=*) p=\"${line#protocol=}\";; esac; done; if test \"$h\" = \"$OXPLOY_GIT_HOST\" && { test -z \"$OXPLOY_GIT_HTTPS\" || test \"$p\" = https; }; then printf 'username=%s\\npassword=%s\\n' \"$OXPLOY_GIT_USER\" \"$OXPLOY_GIT_PASSWORD\"; fi; fi; }; f";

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
    /// What the credential helper answers, for the clone's host alone.
    helper: Option<Helper>,
}

/// What the credential helper of a clone answers, and to whom.
struct Helper {
    /// The username for the credential helper.
    user: String,
    /// The password or token for the credential helper.
    password: String,
    /// The host of the clone's URL, as the URL writes it: the only host the
    /// helper answers.
    host: String,
    /// Whether the clone is over HTTPS, which the helper then answers alone.
    https_only: bool,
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
        let mut helper = None;
        if let Some(secret) = auth.password.as_deref().filter(|secret| !secret.is_empty()) {
            // A user and a password written into the URL are used as they
            // are; git does not ask a helper for them. The helper is bound to
            // the host of the clone, so it is set up for an HTTP(S) URL that
            // names one alone.
            let url_userinfo = http_url_userinfo(url);
            if !url_userinfo.is_some_and(|(_, has_password)| has_password)
                && let Some(endpoint) = Endpoint::parse(url).filter(|endpoint| endpoint.is_http())
            {
                let user = url_userinfo
                    .map(|(user, _)| user)
                    .or(auth.username.as_deref())
                    .unwrap_or(DEFAULT_GIT_USER)
                    .to_owned();
                // An empty helper first, so whatever the host has configured
                // is not asked.
                config.push("credential.helper=".to_owned());
                config.push(format!("credential.helper={CREDENTIAL_HELPER}"));
                let https_only = endpoint.is_https();
                helper = Some(Helper {
                    user,
                    password: secret.to_owned(),
                    host: endpoint.host,
                    https_only,
                });
            }
        }
        config.extend(LFS_FILTER.iter().map(|setting| (*setting).to_owned()));

        Ok(Self { ssh_command, config, helper })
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
        if let Some(helper) = &self.helper {
            command.env(ENV_GIT_USER, &helper.user);
            command.env(ENV_GIT_PASSWORD, &helper.password);
            command.env(ENV_GIT_HOST, &helper.host);
            if helper.https_only {
                command.env(ENV_GIT_HTTPS, "1");
            }
        }
        command
    }

    /// `text` with the secrets of this clone taken out.
    fn redact(&self, text: &str) -> String {
        let text = redact_url_passwords(text);
        match &self.helper {
            Some(helper) => text.replace(helper.password.as_str(), "***"),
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
    // The head of a pull request from a fork is on no branch of the
    // repository, and its branch is in the fork alone: the clone takes none.
    if let Some(branch) = &options.branch
        && options.commit_ref.is_none()
    {
        command.arg("-b").arg(branch);
    }
    run(&setup, command.arg("--").arg(url).arg(target_path), None)?;

    let checked_out =
        run(&setup, setup.git().args(["rev-parse", "--abbrev-ref", "HEAD"]), in_clone)?;
    let mut branch = checked_out.trim().to_owned();
    if branch == "HEAD" {
        branch = options.branch.clone().unwrap_or_else(|| "unknown".to_owned());
    }

    if let Some(sha) = options.commit_sha.as_deref() {
        pin(&setup, target_path, sha, options.commit_ref.as_deref(), options.shallow)?;
    }
    if options.enable_submodules {
        update_submodules(&setup, target_path, url, options.shallow)?;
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

/// Check out the pinned commit `sha` of the clone in `target_path`.
///
/// What the clone lacks is fetched first: `commit_ref`, where GitHub keeps the
/// head of a pull request from a fork, then the commit by its SHA.
fn pin(
    setup: &CliSetup,
    target_path: &Path,
    sha: &str,
    commit_ref: Option<&str>,
    shallow: bool,
) -> Result<(), InfraError> {
    let in_clone = Some(target_path);
    let holds = || {
        let object = format!("{sha}^{{commit}}");
        run(setup, setup.git().args(["cat-file", "-e", &object]), in_clone).is_ok()
    };

    if !holds()
        && let Some(commit_ref) = commit_ref
    {
        // One commit, as the clone took of its branch, when it is shallow.
        let mut by_ref = setup.git();
        by_ref.arg("fetch");
        if shallow {
            by_ref.arg("--depth=1");
        }
        let _ = run(setup, by_ref.arg("origin").arg(commit_ref), in_clone);
    }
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

    Ok(())
}

/// Bring in the submodules of the clone in `target_path`, whose URL is
/// `url`, one level at a time: `git submodule update --recursive` in
/// everything but the order. At each level the submodules are refused when
/// one of them is on another host than the clone, before anything is
/// fetched from any of them (SRC-013). The submodules follow the commit the
/// clone has checked out, so they are brought in once, after a pinned
/// checkout.
fn update_submodules(
    setup: &CliSetup,
    target_path: &Path,
    url: &str,
    shallow: bool,
) -> Result<(), InfraError> {
    let mut level = vec![target_path.to_path_buf()];
    while let Some(dir) = level.pop() {
        let in_dir = Some(dir.as_path());
        // `git submodule init` writes the URL of every submodule this level
        // holds to the repository's config, as an absolute one.
        run(setup, setup.git().args(["submodule", "init"]), in_dir)?;
        let submodules: Vec<(String, String)> = config_entries(setup, &dir, None)?
            .into_iter()
            .filter_map(|(key, value)| Some((submodule_name(&key, ".url")?.to_owned(), value)))
            .collect();
        if submodules.is_empty() {
            continue;
        }
        let paths: Vec<(String, String)> = config_entries(setup, &dir, Some(".gitmodules"))?
            .into_iter()
            .filter_map(|(key, value)| Some((submodule_name(&key, ".path")?.to_owned(), value)))
            .collect();

        for (name, sub_url) in &submodules {
            check_submodule_host(name, url, sub_url)?;
        }
        let mut update = setup.git();
        update.args(["submodule", "update", "--init"]);
        if shallow {
            update.arg("--depth=1");
        }
        run(setup, &mut update, in_dir)?;

        for (name, _) in submodules {
            // A submodule whose `.gitmodules` entry names no path sits at its name.
            let path = paths
                .iter()
                .find_map(|(other, path)| (other == &name).then_some(path.as_str()))
                .unwrap_or(name.as_str());
            level.push(dir.join(path));
        }
    }
    Ok(())
}

/// The entries of a repository's own config in `dir`, or of the file `file`
/// in it, as `(key, value)`.
fn config_entries(
    setup: &CliSetup,
    dir: &Path,
    file: Option<&str>,
) -> Result<Vec<(String, String)>, InfraError> {
    let mut command = setup.git();
    command.args(["config", "--list", "-z"]);
    match file {
        Some(file) => {
            command.arg("--file").arg(file);
        }
        None => {
            command.arg("--local");
        }
    }
    let listed = run(setup, &mut command, Some(dir))?;
    Ok(listed
        .split('\0')
        .filter_map(|entry| entry.split_once('\n'))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect())
}

/// The name of the submodule a `submodule.<name>.<key>` entry is about.
fn submodule_name<'a>(key: &'a str, with: &str) -> Option<&'a str> {
    key.strip_prefix("submodule.")?.strip_suffix(with)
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

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    /// SRC-002 (P05.S05): a deploy key given as content reaches the git
    /// CLI as `GIT_SSH_COMMAND`'s `-i` key, from the private temp file
    /// the clone writes it to; a key path is used as it stands.
    #[test]
    fn git_options_cli_clone_uses_the_deploy_key() {
        let key_file = write_temp_key(
            "-----BEGIN OPENSSH PRIVATE KEY-----\nfake\n-----END OPENSSH PRIVATE KEY-----\n",
        )
        .expect("key file");
        let auth = GitAuth {
            ssh_key_path: None,
            ssh_key_content: Some("inline".to_owned()),
            username: None,
            password: None,
        };
        let setup =
            CliSetup::prepare(&auth, "ssh://git@git.example.com/acme/api.git", Some(&key_file))
                .expect("setup");
        let expected = format!("-i '{}'", key_file.display());
        assert!(
            setup.ssh_command.contains(&expected),
            "ssh command names the deploy key: {}",
            setup.ssh_command
        );
        assert!(setup.ssh_command.contains("IdentitiesOnly=yes"));
        let _ = std::fs::remove_file(&key_file);

        let auth = GitAuth {
            ssh_key_path: Some("/keys/deploy".to_owned()),
            ssh_key_content: None,
            username: None,
            password: None,
        };
        let setup = CliSetup::prepare(&auth, "ssh://git@git.example.com/acme/api.git", None)
            .expect("setup");
        assert!(setup.ssh_command.contains("-i '/keys/deploy'"), "{}", setup.ssh_command);

        // A passphrase-protected key cannot be handed to the CLI: refuse.
        let auth = GitAuth {
            ssh_key_path: Some("/keys/deploy".to_owned()),
            ssh_key_content: None,
            username: None,
            password: Some("secret".to_owned()),
        };
        assert!(CliSetup::prepare(&auth, "ssh://git@git.example.com/acme/api.git", None).is_err());
    }
}
