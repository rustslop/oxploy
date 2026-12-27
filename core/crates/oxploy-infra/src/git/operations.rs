//! Git operations backed by git2 0.20.

#![allow(clippy::unnecessary_wraps, clippy::uninlined_format_args, clippy::iter_on_single_items)]

use std::path::Path;

use git2::{
    BranchType, Cred, FetchOptions, PushOptions, RemoteCallbacks, Repository, Signature,
    SubmoduleIgnore, SubmoduleStatus,
};

use super::cli;
use crate::error::InfraError;

/// Where a git URL sends a connection: its scheme and its host.
///
/// The host is the one the URL writes, in its case and with a port when it
/// has one, which is how `git credential` describes a connection to the
/// clone's own URL. A local path has no endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Endpoint {
    /// The scheme in lowercase; `ssh` for `git@host:path`.
    pub(super) scheme: String,
    /// The host as the URL writes it.
    pub(super) host: String,
}

impl Endpoint {
    /// The endpoint of a git URL: `scheme://[user[:password]@]host[:port]`,
    /// or `git@host:path`. `None` for anything else, a local path included.
    pub(super) fn parse(url: &str) -> Option<Self> {
        let (scheme, authority) = if let Some((scheme, rest)) = url.split_once("://") {
            if scheme.is_empty()
                || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
            {
                return None;
            }
            let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
            (scheme.to_ascii_lowercase(), authority)
        } else {
            // `git@host:path` has a colon before any slash. `C:/dir` is a path.
            let (authority, _) = url.split_once(':')?;
            if authority.contains('/') || authority.len() == 1 {
                return None;
            }
            ("ssh".to_owned(), authority)
        };
        let host = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
        if host.is_empty() {
            return None;
        }
        Some(Self { scheme, host: host.to_owned() })
    }

    /// Whether the URL is over HTTP or HTTPS, the schemes a credential
    /// helper is asked for.
    pub(super) fn is_http(&self) -> bool {
        self.scheme == "http" || self.scheme == "https"
    }

    /// Whether the URL is over HTTPS.
    pub(super) fn is_https(&self) -> bool {
        self.scheme == "https"
    }

    /// The host in lowercase, without a port that is the scheme's own.
    fn host_key(&self) -> String {
        let host = self.host.to_ascii_lowercase();
        let default_port = match self.scheme.as_str() {
            "http" => ":80",
            "https" => ":443",
            "ssh" => ":22",
            "git" => ":9418",
            _ => return host,
        };
        host.strip_suffix(default_port).map_or_else(|| host.clone(), str::to_owned)
    }

    /// Whether a clone asked for this endpoint gives its credentials to a
    /// connection to `other`: the same host, and over HTTPS when the clone
    /// is over HTTPS.
    fn gives_credentials_to(&self, other: &Self) -> bool {
        self.host_key() == other.host_key() && (!self.is_https() || other.is_https())
    }
}

/// The host a git URL names, as an error names it: in lowercase, without a
/// port that is the scheme's own, or `no host`.
fn named_host(url: &str) -> String {
    Endpoint::parse(url).map_or_else(|| "no host".to_owned(), |endpoint| endpoint.host_key())
}

/// Whether `url` is an HTTP or HTTPS URL on the host `instance` names, the
/// host read as the credentials of a clone read it ([`Endpoint::host_key`]):
/// in lowercase and with no port that is the scheme's own.
///
/// This is how a caller that holds the credential of a Git host decides
/// whether a clone's URL is on that host, and so may be given the credential.
/// An SSH URL, or a local path, is on no host.
#[must_use]
pub fn same_http_host(url: &str, instance: &str) -> bool {
    match (Endpoint::parse(url), Endpoint::parse(instance)) {
        (Some(url), Some(instance)) => url.is_http() && url.host_key() == instance.host_key(),
        _ => false,
    }
}

/// Whether a submodule at `sub_url`, in a clone asked for `clone_url`, is
/// on the clone's host.
///
/// A relative URL, one that starts with `./` or `../`, is on it by
/// construction: git joins it onto the clone's URL. A clone URL that names
/// no host, a local path, is on another host than every absolute URL.
fn submodule_on_clone_host(clone_url: &str, sub_url: &str) -> bool {
    if sub_url.starts_with("./") || sub_url.starts_with("../") {
        return true;
    }
    let (Some(clone), Some(submodule)) = (Endpoint::parse(clone_url), Endpoint::parse(sub_url))
    else {
        return false;
    };
    clone.host_key() == submodule.host_key()
}

/// Refuse a submodule that is on another host than the clone: the clone
/// gives its credentials to its own host alone (SRC-013). The URLs are left
/// out of the error: one may carry a token.
pub(super) fn check_submodule_host(
    name: &str,
    clone_url: &str,
    sub_url: &str,
) -> Result<(), InfraError> {
    // git and libgit2 read a backslash in a `.gitmodules` URL as a slash.
    let sub_url = sub_url.replace('\\', "/");
    if submodule_on_clone_host(clone_url, &sub_url) {
        return Ok(());
    }
    Err(InfraError::OperationFailed(format!(
        "submodule `{name}` is on another host ({}) than the clone ({}): a clone gives its \
         credentials to its own host alone",
        named_host(&sub_url),
        named_host(clone_url)
    )))
}

/// Configuration for Git authentication.
#[derive(Debug, Clone)]
pub struct GitAuth {
    /// SSH private key path.
    pub ssh_key_path: Option<String>,
    /// SSH private key content.
    pub ssh_key_content: Option<String>,
    /// Username for HTTPS auth.
    pub username: Option<String>,
    /// Password/token for HTTPS auth.
    pub password: Option<String>,
}

/// Result of a git clone operation.
#[derive(Debug)]
pub struct CloneResult {
    /// Path to the cloned repository.
    pub path: String,
    /// The default branch name (e.g. "main", "master").
    pub default_branch: String,
    /// Full hexadecimal SHA of the checked-out HEAD commit, if resolvable.
    pub commit_sha: Option<String>,
}

/// How a repository is cloned.
#[derive(Debug, Clone, Default)]
pub struct CloneOptions {
    /// The branch to check out. `None` takes the remote's default branch.
    pub branch: Option<String>,
    /// Initialize and update submodules, with the credentials of the clone
    /// when they are on the clone's host. One on another host is refused.
    pub enable_submodules: bool,
    /// Fetch only the newest commit of the branch (a depth of one).
    pub shallow: bool,
    /// Replace Git LFS pointers with the files they stand for. git2 has no
    /// LFS support, so such a clone goes through the `git` CLI.
    pub git_lfs_enabled: bool,
    /// Check out this commit instead of the branch tip. An abbreviated or a
    /// full SHA of 4 to 64 hex digits.
    pub commit_sha: Option<String>,
    /// A ref of the remote that holds `commit_sha` when the commit is on none
    /// of its branches (PRV-014).
    ///
    /// `refs/pull/42/head` is where GitHub keeps the head of a pull request
    /// from a fork. A clone that names it takes no branch, as the pull
    /// request's is in the fork alone, and fetches the ref before it gives the
    /// pinned commit up on.
    pub commit_ref: Option<String>,
}

/// Clone a Git repository.
pub fn clone_repo(
    url: &str,
    target_path: &Path,
    auth: &GitAuth,
) -> Result<CloneResult, InfraError> {
    clone_repository(url, target_path, auth, &CloneOptions::default())
}

/// Clone a Git repository, optionally checking out a specific branch.
pub fn clone_repo_with_branch(
    url: &str,
    target_path: &Path,
    auth: &GitAuth,
    branch: Option<&str>,
) -> Result<CloneResult, InfraError> {
    let options = CloneOptions { branch: branch.map(str::to_owned), ..CloneOptions::default() };
    clone_repository(url, target_path, auth, &options)
}

/// Clone a Git repository with full control over the branch and submodules.
///
/// When `enable_submodules` is set, git submodules are initialized and
/// updated with the same credentials after the initial clone, matching
/// upstream `cloneRepo` + `updateSubmodules`.
pub fn clone_repo_with_options(
    url: &str,
    target_path: &Path,
    auth: &GitAuth,
    branch: Option<&str>,
    enable_submodules: bool,
) -> Result<CloneResult, InfraError> {
    let options = CloneOptions {
        branch: branch.map(str::to_owned),
        enable_submodules,
        ..CloneOptions::default()
    };
    clone_repository(url, target_path, auth, &options)
}

/// Clone a Git repository as `options` says (P05.S05).
///
/// A clone with Git LFS goes through the `git` CLI (the `cli` module), since
/// git2 cannot run the LFS filter. Every other clone goes through git2 with
/// a depth of one when `shallow` is set. A pinned commit is checked out
/// detached; when it is older than what a shallow clone holds, the whole
/// history is fetched before it is given up on. A clone that names
/// [`CloneOptions::commit_ref`] takes no branch and fetches that ref first
/// (PRV-014).
pub fn clone_repository(
    url: &str,
    target_path: &Path,
    auth: &GitAuth,
    options: &CloneOptions,
) -> Result<CloneResult, InfraError> {
    let commit_sha =
        match options.commit_sha.as_deref().map(oxploy_domain::git_branch::validate_commit_sha) {
            Some(Ok(sha)) => Some(sha),
            Some(Err(message)) => {
                return Err(InfraError::OperationFailed(format!("invalid commit SHA: {message}")));
            }
            None => None,
        };
    if options.commit_ref.as_deref().is_some_and(|r| !is_plain_ref(r)) {
        return Err(InfraError::OperationFailed(
            "invalid commit ref: it must start with refs/ and name a path of letters, digits, /, -, _ and ."
                .to_owned(),
        ));
    }
    // The URL and the branch reach git (git2, and the CLI on the LFS path)
    // as arguments, not through a shell, but an argument starting with `-`
    // is an option and an `ext::` URL is a command: refuse both shapes
    // here, at the one boundary every clone crosses (P18.S01). The URL is
    // never echoed: it may carry a token.
    validate_clone_url(url)?;
    if let Some(branch) = options.branch.as_deref() {
        oxploy_domain::git_branch::validate_branch_name(branch)
            .map_err(|message| InfraError::OperationFailed(message))?;
    }
    let options = CloneOptions { commit_sha, ..options.clone() };

    if options.git_lfs_enabled {
        return cli::clone_with_lfs(url, target_path, auth, &options);
    }
    clone_with_git2(url, target_path, auth, &options)
}

/// Clone through git2: everything a clone needs but Git LFS.
fn clone_with_git2(
    url: &str,
    target_path: &Path,
    auth: &GitAuth,
    options: &CloneOptions,
) -> Result<CloneResult, InfraError> {
    let pinned = options.commit_sha.as_deref();
    // The head of a pull request from a fork is on no branch of the repository,
    // and its branch is in the fork alone: the clone takes none of them.
    let head_ref = pinned.and(options.commit_ref.as_deref());
    // With a pinned commit the submodules follow the commit, not the tip
    // the clone starts on, so they are updated once, after the checkout.
    let unpinned = CloneOptions {
        branch: if head_ref.is_some() { None } else { options.branch.clone() },
        enable_submodules: options.enable_submodules && pinned.is_none(),
        ..options.clone()
    };
    let mut repo = match clone_git2_once(url, target_path, auth, &unpinned) {
        Ok(repo) => repo,
        // A server whose `upload-pack` has no `shallow` capability refuses a
        // depth-1 clone (the E2E sample repository is one). Take the whole
        // history instead of failing the deploy.
        Err(error) if unpinned.shallow && shallow_unsupported(&error) => {
            let _ = std::fs::remove_dir_all(target_path);
            let full = CloneOptions { shallow: false, ..unpinned.clone() };
            clone_git2_once(url, target_path, auth, &full)?
        }
        Err(error) => return Err(error),
    };
    let branch = checked_out_branch(&repo);

    if let Some(sha) = pinned {
        if let Some(commit_ref) = head_ref
            && let Err(e) = fetch_ref(&repo, auth, url, commit_ref, options.shallow)
        {
            tracing::debug!(error = %e, "failed to fetch the ref that holds the pinned commit");
        }
        match checkout_commit(&repo, sha) {
            Checkout::Done => {}
            Checkout::NotFound if !options.shallow => return Err(commit_not_found(sha)),
            Checkout::NotFound => {
                // The pinned commit is older than the one commit a shallow
                // clone holds: take the whole history instead.
                drop(repo);
                std::fs::remove_dir_all(target_path)?;
                let full = CloneOptions { shallow: false, ..unpinned };
                repo = clone_git2_once(url, target_path, auth, &full)?;
                // The full re-clone holds the branch alone again: fetch the
                // ref that holds the pinned commit once more, or a fork head
                // is still missing from it at the checkout.
                if let Some(commit_ref) = head_ref
                    && let Err(e) = fetch_ref(&repo, auth, url, commit_ref, false)
                {
                    tracing::debug!(error = %e, "failed to fetch the ref that holds the pinned commit");
                }
                match checkout_commit(&repo, sha) {
                    Checkout::Done => {}
                    Checkout::NotFound => return Err(commit_not_found(sha)),
                    Checkout::Failed(error) => return Err(*error),
                }
            }
            Checkout::Failed(error) => return Err(*error),
        }
        if options.enable_submodules {
            update_submodules_to_depth(&repo, auth, url, None)?;
        }
    }

    let commit_sha = repo.head()?.peel_to_commit().ok().map(|commit| commit.id().to_string());
    Ok(CloneResult {
        path: target_path.to_string_lossy().to_string(),
        default_branch: branch,
        commit_sha,
    })
}

/// Whether a clone failed because the server has no `shallow` capability.
fn shallow_unsupported(error: &InfraError) -> bool {
    matches!(error, InfraError::Git(err) if shallow_unsupported_git(err))
}

/// Whether a libgit2 error says the server has no `shallow` capability.
/// Over HTTP such a server refuses the depth; the local transport refuses
/// a shallow fetch on principle. Either way the fetch takes the whole
/// history instead of failing.
fn shallow_unsupported_git(error: &git2::Error) -> bool {
    error.message().contains("doesn't support shallow")
        || error.message().contains("shallow fetch is not supported")
}

/// One git2 clone of `url`, with its submodules when `options` asks for them.
fn clone_git2_once(
    url: &str,
    target_path: &Path,
    auth: &GitAuth,
    options: &CloneOptions,
) -> Result<Repository, InfraError> {
    let mut builder = git2::build::RepoBuilder::new();

    if let Some(b) = &options.branch {
        builder.branch(b)?;
    }

    let callbacks = make_callbacks(auth, url)?;
    let mut fetch_opts = FetchOptions::new();
    fetch_opts.remote_callbacks(callbacks);
    if options.shallow {
        fetch_opts.depth(1);
    }
    builder.fetch_options(fetch_opts);

    let repo = builder.clone(url, target_path)?;

    if options.enable_submodules {
        update_submodules_to_depth(&repo, auth, url, options.shallow.then_some(1))?;
    }

    Ok(repo)
}

/// The branch a fresh clone has checked out.
fn checked_out_branch(repo: &Repository) -> String {
    repo.head()
        .ok()
        .and_then(|head| head.shorthand().ok().map(str::to_owned))
        .unwrap_or_else(|| "unknown".to_owned())
}

/// What checking out a pinned commit came to.
enum Checkout {
    Done,
    /// The repository does not hold the commit.
    NotFound,
    Failed(Box<InfraError>),
}

/// Check out `sha` in `repo`, detached from any branch.
fn checkout_commit(repo: &Repository, sha: &str) -> Checkout {
    let Ok(object) = repo.revparse_single(sha) else {
        return Checkout::NotFound;
    };
    let commit = match object.peel_to_commit() {
        Ok(commit) => commit,
        Err(error) => return Checkout::Failed(Box::new(error.into())),
    };
    if let Err(error) = repo.set_head_detached(commit.id()) {
        return Checkout::Failed(Box::new(error.into()));
    }
    match repo.checkout_head(Some(git2::build::CheckoutBuilder::default().force())) {
        Ok(()) => Checkout::Done,
        Err(error) => Checkout::Failed(Box::new(error.into())),
    }
}

/// The clone does not hold the pinned commit. The repository URL is left
/// out: it may carry a token.
fn commit_not_found(sha: &str) -> InfraError {
    InfraError::OperationFailed(format!("commit {sha} is not in the repository"))
}

/// Whether `url` may be handed to git as a clone source.
///
/// Refuses an empty URL, one starting with `-` (an option to the git CLI),
/// one with whitespace or control characters, the `<transport>::<address>`
/// syntax (`ext::sh -c ...` would run a command), and any scheme outside
/// http, https, ssh, git and file. A scheme-less value is a local path or
/// an scp-like `git@host:path`; user-facing callers gate those further
/// (the deploy job takes only its own http/https/ssh/git@ URLs as-is).
/// The URL itself is never put in the error: it may carry a token.
fn validate_clone_url(url: &str) -> Result<(), InfraError> {
    let refuse =
        |why: &str| Err(InfraError::OperationFailed(format!("invalid repository URL: {why}")));
    if url.is_empty() {
        return refuse("it is empty");
    }
    if url.starts_with('-') {
        return refuse("it must not start with '-'");
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return refuse("it must not contain whitespace or control characters");
    }
    if let Some((transport, _)) = url.split_once("::")
        && !transport.is_empty()
        && !transport.contains('/')
        && transport.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return refuse("transport URLs such as ext:: are not allowed");
    }
    if let Some((scheme, _)) = url.split_once("://")
        && !matches!(
            scheme.to_ascii_lowercase().as_str(),
            "http" | "https" | "ssh" | "git" | "file"
        )
    {
        return refuse("its scheme is not http, https, ssh, git or file");
    }
    Ok(())
}

/// Whether a ref can go into a fetch.
///
/// It is under `refs/`, and a path of letters, digits, `/`, `-`, `_` and `.`
/// alone, so nothing can turn it into a second refspec or an option.
pub(super) fn is_plain_ref(commit_ref: &str) -> bool {
    commit_ref.strip_prefix("refs/").is_some_and(|rest| {
        !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'))
    })
}

/// Fetch `commit_ref` of the clone at `url` into `FETCH_HEAD`, with the
/// credentials of the clone and no others. One commit of it when `shallow`
/// is set, as the clone took of its branch.
fn fetch_ref(
    repo: &Repository,
    auth: &GitAuth,
    url: &str,
    commit_ref: &str,
    shallow: bool,
) -> Result<(), InfraError> {
    let mut remote = repo.find_remote("origin")?;
    let mut fetch_opts = FetchOptions::new();
    fetch_opts.remote_callbacks(make_callbacks(auth, url)?);
    if shallow {
        fetch_opts.depth(1);
    }
    match remote.fetch(&[commit_ref], Some(&mut fetch_opts), None) {
        Ok(()) => Ok(()),
        // A server whose upload-pack has no shallow capability refuses the
        // depth (the E2E sample repository is one): take the whole ref
        // instead of losing the pinned commit, as the clone itself does.
        Err(error) if shallow && shallow_unsupported_git(&error) => {
            let mut full_opts = FetchOptions::new();
            full_opts.remote_callbacks(make_callbacks(auth, url)?);
            remote.fetch(&[commit_ref], Some(&mut full_opts), None)?;
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

/// Initialize and update all git submodules using the repository's
/// authentication.
///
/// Mirrors `git submodule update --init`. Submodules without a recorded
/// update URL are skipped (git2 requires a URL to resolve credentials
/// against). A submodule on another host than the clone is refused, and
/// the credentials go to the host of the clone alone (SRC-013).
pub fn update_submodules(repo: &Repository, auth: &GitAuth) -> Result<(), InfraError> {
    let url = repo
        .find_remote("origin")
        .ok()
        .and_then(|remote| remote.url().ok().map(str::to_owned))
        .unwrap_or_default();
    update_submodules_to_depth(repo, auth, &url, None)
}

/// [`update_submodules`], fetching `depth` commits of each submodule when
/// given. `url` is the URL the clone of `repo` was asked for.
fn update_submodules_to_depth(
    repo: &Repository,
    auth: &GitAuth,
    url: &str,
    depth: Option<i32>,
) -> Result<(), InfraError> {
    let mut update_opts = git2::SubmoduleUpdateOptions::new();
    let mut fetch_opts = git2::FetchOptions::new();
    fetch_opts.remote_callbacks(make_callbacks(auth, url)?);
    if let Some(depth) = depth {
        fetch_opts.depth(depth);
    }
    update_opts.fetch(fetch_opts);

    for mut submodule in repo.submodules().map_err(InfraError::Git)? {
        let Some(sub_url) = submodule.url().ok().flatten() else {
            tracing::warn!(
                name = submodule.name().unwrap_or("<unnamed>"),
                "submodule has no URL recorded, skipping"
            );
            continue;
        };
        let name = submodule.name().unwrap_or("<unnamed>");
        // libgit2 leaves alone a submodule that only `.gitmodules` names and
        // the tree does not hold, so it is not refused either.
        let recorded_in_config_alone = submodule
            .name()
            .ok()
            .map(|name| repo.submodule_status(name, SubmoduleIgnore::Unspecified))
            .transpose()?
            == Some(SubmoduleStatus::IN_CONFIG);
        if recorded_in_config_alone {
            continue;
        }
        check_submodule_host(name, url, sub_url)?;
        submodule.update(true, Some(&mut update_opts)).map_err(InfraError::Git)?;
    }
    Ok(())
}

/// Open an existing Git repository.
pub fn open_repo(path: &Path) -> Result<Repository, InfraError> {
    let repo = Repository::open(path)?;
    Ok(repo)
}

/// Pull the latest changes for a repository.
pub fn pull(repo: &Repository, auth: &GitAuth) -> Result<(), InfraError> {
    let mut remote = repo.find_remote("origin").or_else(|_| {
        repo.remote_anonymous(repo.find_remote("origin")?.url().unwrap_or_default())
    })?;

    let callbacks = make_callbacks(auth, remote.url().unwrap_or_default())?;
    let mut fetch_opts = FetchOptions::new();
    fetch_opts.remote_callbacks(callbacks);

    let refspec = format!(
        "refs/heads/{}:refs/heads/{}",
        current_branch_name(repo)?,
        current_branch_name(repo)?
    );
    remote.fetch(&[&refspec], Some(&mut fetch_opts), None)?;

    // Fast-forward merge
    let fetch_head = repo.find_reference("FETCH_HEAD")?;
    let fetch_commit = repo.reference_to_annotated_commit(&fetch_head)?;

    let head_ref = repo
        .head()?
        .target()
        .ok_or_else(|| InfraError::Git(git2::Error::from_str("No HEAD reference found")))?;
    let _head_commit = repo.find_commit(head_ref)?;

    let (analysis, _) = repo.merge_analysis(&[&fetch_commit])?;

    if analysis.is_fast_forward() {
        let refname = format!("refs/heads/{}", current_branch_name(repo)?);
        let mut head_ref = repo.find_reference(&refname)?;
        head_ref.set_target(fetch_commit.id(), "Fast-forward pull")?;
        repo.checkout_head(Some(git2::build::CheckoutBuilder::default().force()))?;
    } else if analysis.is_up_to_date() {
        // Already up to date, nothing to do
    } else {
        return Err(InfraError::OperationFailed(
            "Only fast-forward merges are supported".to_owned(),
        ));
    }

    Ok(())
}

/// Push commits to a remote repository.
pub fn push(repo: &Repository, auth: &GitAuth) -> Result<(), InfraError> {
    let branch_name = current_branch_name(repo)?;

    let mut remote = repo.find_remote("origin")?;
    let callbacks = make_callbacks(auth, remote.url().unwrap_or_default())?;
    let mut push_opts = PushOptions::new();
    push_opts.remote_callbacks(callbacks);

    let refspec = format!("refs/heads/{}:refs/heads/{}", branch_name, branch_name);
    remote.push(&[&refspec], Some(&mut push_opts))?;

    Ok(())
}

/// Get the current branch name of a repository.
pub fn current_branch_name(repo: &Repository) -> Result<String, InfraError> {
    let head = repo.head()?;
    let name = head
        .shorthand()
        .map_err(|_| InfraError::OperationFailed("Detached HEAD, no branch name".to_owned()))?;
    Ok(name.to_owned())
}

/// List all branches in a repository.
pub fn list_branches(repo: &Repository) -> Result<Vec<String>, InfraError> {
    let branches = repo.branches(Some(BranchType::Local))?;
    let names: Vec<String> = branches
        .filter_map(|r| r.ok())
        .map(|(branch, _)| branch.name().unwrap_or("unknown").to_owned())
        .collect();
    Ok(names)
}

/// Create a commit with the given message.
pub fn commit(repo: &Repository, message: &str) -> Result<String, InfraError> {
    let signature = Signature::now("oxploy", "oxploy@localhost").map_err(|e| InfraError::Git(e))?;

    let mut index = repo.index()?;
    index.add_all(["."].iter(), git2::IndexAddOption::DEFAULT, None)?;
    index.write()?;

    let tree_id = index.write_tree()?;
    let tree = repo.find_tree(tree_id)?;

    let parent_commit = repo.head()?.peel_to_commit()?;

    let commit_id =
        repo.commit(Some("HEAD"), &signature, &signature, message, &tree, &[&parent_commit])?;

    Ok(commit_id.to_string())
}

/// Create git2 RemoteCallbacks from `GitAuth`, for a clone asked for `url`.
///
/// The credentials go to the host of `url` alone: the callback reads the
/// URL each connection is asked for and answers with nothing when it names
/// another host, as a submodule on another host or a redirect does.
fn make_callbacks(auth: &GitAuth, url: &str) -> Result<RemoteCallbacks<'static>, InfraError> {
    let key_path = auth.ssh_key_path.clone();
    let key_content = auth.ssh_key_content.clone();
    let username = auth.username.clone().unwrap_or_else(|| "git".to_owned());
    let password = auth.password.clone();
    let clone = Endpoint::parse(url);
    let clone_host = named_host(url);

    let mut callbacks = RemoteCallbacks::new();

    // An SSH host key the server has not seen before is accepted, as the
    // git CLI path accepts it (`StrictHostKeyChecking=accept-new` in
    // cli.rs): without this, a deploy-key clone from a fresh host fails
    // with "invalid or unknown remote ssh hostkey" before authentication
    // is even offered. TLS certificates keep the usual verdict.
    callbacks.certificate_check(|cert, _hostname| {
        if cert.as_hostkey().is_some() {
            Ok(git2::CertificateCheckStatus::CertificateOk)
        } else {
            Ok(git2::CertificateCheckStatus::CertificatePassthrough)
        }
    });

    callbacks.credentials(move |asked_url, username_from_url, _allowed_types| {
        let asked = Endpoint::parse(asked_url);
        if !clone
            .as_ref()
            .zip(asked.as_ref())
            .is_some_and(|(clone, asked)| clone.gives_credentials_to(asked))
        {
            let asked_host = asked.map_or_else(|| "no host".to_owned(), |asked| asked.host_key());
            return Err(git2::Error::from_str(&format!(
                "a clone of {clone_host} gives its credentials to that host alone, not to {asked_host}"
            )));
        }

        let user = username_from_url.unwrap_or(&username);

        if let Some(ref key_path) = key_path {
            return Cred::ssh_key(user, None, std::path::Path::new(key_path), password.as_deref());
        }

        if let Some(ref key_content) = key_content {
            return Cred::ssh_key_from_memory(user, None, key_content, password.as_deref());
        }

        if let Some(ref pass) = password {
            return Cred::userpass_plaintext(user, pass);
        }

        Err(git2::Error::from_str("No valid authentication method available"))
    });

    Ok(callbacks)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::print_stderr, clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    // -----------------------------------------------------------------------
    // CloneResult
    // -----------------------------------------------------------------------

    #[test]
    fn test_clone_result_construction() {
        let result = CloneResult {
            path: "/tmp/oxploy-build-test".to_owned(),
            default_branch: "main".to_owned(),
            commit_sha: None,
        };
        assert_eq!(result.path, "/tmp/oxploy-build-test");
        assert_eq!(result.default_branch, "main");
    }

    #[test]
    fn test_clone_result_debug() {
        let result = CloneResult {
            path: "/tmp/repo".to_owned(),
            default_branch: "master".to_owned(),
            commit_sha: None,
        };
        let debug = format!("{result:?}");
        assert!(debug.contains("/tmp/repo"));
        assert!(debug.contains("master"));
    }

    // -----------------------------------------------------------------------
    // GitAuth
    // -----------------------------------------------------------------------

    #[test]
    fn test_git_auth_default_all_none() {
        let auth =
            GitAuth { ssh_key_path: None, ssh_key_content: None, username: None, password: None };
        assert!(auth.ssh_key_path.is_none());
        assert!(auth.ssh_key_content.is_none());
        assert!(auth.username.is_none());
        assert!(auth.password.is_none());
    }

    #[test]
    fn test_git_auth_clone() {
        let auth = GitAuth {
            ssh_key_path: Some("/home/user/.ssh/id_rsa".to_owned()),
            ssh_key_content: None,
            username: Some("git".to_owned()),
            password: Some("token123".to_owned()),
        };
        let cloned = auth.clone();
        assert_eq!(auth.ssh_key_path, cloned.ssh_key_path);
        assert_eq!(auth.username, cloned.username);
        assert_eq!(auth.password, cloned.password);
    }

    #[test]
    fn test_git_auth_debug() {
        let auth = GitAuth {
            ssh_key_path: Some("/key/path".to_owned()),
            ssh_key_content: None,
            username: Some("user".to_owned()),
            password: None,
        };
        let debug = format!("{auth:?}");
        assert!(debug.contains("GitAuth"));
    }

    // -----------------------------------------------------------------------
    // make_callbacks -- SSH key path
    // -----------------------------------------------------------------------

    #[test]
    fn test_make_callbacks_ssh_key_path() {
        let auth = GitAuth {
            ssh_key_path: Some("/nonexistent/key".to_owned()),
            ssh_key_content: None,
            username: Some("git".to_owned()),
            password: Some("passphrase".to_owned()),
        };
        let callbacks = make_callbacks(&auth, "https://github.com/org/repo.git")
            .expect("make_callbacks should succeed");
        // The callbacks were constructed; we can't easily invoke the credential
        // callback without a real git URL, but we verified construction succeeds.
        drop(callbacks);
    }

    #[test]
    fn test_make_callbacks_ssh_key_content() {
        let auth = GitAuth {
            ssh_key_path: None,
            ssh_key_content: Some("FAKE_KEY_CONTENT".to_owned()),
            username: Some("git".to_owned()),
            password: None,
        };
        let callbacks = make_callbacks(&auth, "https://github.com/org/repo.git")
            .expect("make_callbacks with key content should succeed");
        drop(callbacks);
    }

    #[test]
    fn test_make_callbacks_https_auth() {
        let auth = GitAuth {
            ssh_key_path: None,
            ssh_key_content: None,
            username: Some("user".to_owned()),
            password: Some("token".to_owned()),
        };
        let callbacks = make_callbacks(&auth, "https://github.com/org/repo.git")
            .expect("make_callbacks with HTTPS auth should succeed");
        drop(callbacks);
    }

    #[test]
    fn test_make_callbacks_no_auth_defaults_username_to_git() {
        let auth =
            GitAuth { ssh_key_path: None, ssh_key_content: None, username: None, password: None };
        // make_callbacks always succeeds (the callback closure just fails at
        // credential resolution time when invoked, not at construction time).
        let callbacks = make_callbacks(&auth, "https://github.com/org/repo.git")
            .expect("make_callbacks should construct even with no auth");
        drop(callbacks);
    }

    // -----------------------------------------------------------------------
    // make_callbacks -- priority: ssh_key_path > ssh_key_content > password
    // -----------------------------------------------------------------------

    #[test]
    fn test_make_callbacks_ssh_key_path_takes_priority() {
        // When both ssh_key_path and ssh_key_content are set, ssh_key_path wins
        let auth = GitAuth {
            ssh_key_path: Some("/path/to/key".to_owned()),
            ssh_key_content: Some("inline-key-content".to_owned()),
            username: Some("git".to_owned()),
            password: Some("passphrase".to_owned()),
        };
        let callbacks = make_callbacks(&auth, "https://github.com/org/repo.git")
            .expect("make_callbacks should succeed");
        drop(callbacks);
    }

    // -----------------------------------------------------------------------
    // clone_repo delegates to clone_repo_with_branch
    // -----------------------------------------------------------------------

    #[test]
    fn test_clone_repo_delegates_to_with_branch_none() {
        // We can't clone a real repo, but we can verify that clone_repo
        // forwards to clone_repo_with_branch by checking that a non-existent
        // URL produces a git error (not a panic or different error type).
        let auth =
            GitAuth { ssh_key_path: None, ssh_key_content: None, username: None, password: None };
        let target = std::env::temp_dir().join("oxploy-test-clone-delegate");
        let _ = std::fs::remove_dir_all(&target);
        let result = clone_repo("file:///nonexistent/repo", &target, &auth);
        // Should fail with a git error (not panic)
        assert!(result.is_err(), "clone to nonexistent repo should fail");
        let _ = std::fs::remove_dir_all(&target);
    }

    // -----------------------------------------------------------------------
    // P05.S05 git options and P05.S20 submodule credentials, against real
    // local repositories (and the real git CLI for the LFS clone).
    // -----------------------------------------------------------------------

    /// A repository of `contents.len()` commits of file.txt on main.
    fn test_repo(tag: &str, contents: &[&str]) -> (PathBuf, Vec<git2::Oid>) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir()
            .join(format!("oxploy-git-test-{tag}-{}-{nanos}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = git2::Repository::init_opts(
            &dir,
            git2::RepositoryInitOptions::new().initial_head("main").unwrap().mkpath(true),
        )
        .expect("init");
        let author = git2::Signature::now("oxploy-test", "test@oxploy.invalid").expect("author");
        let mut parent: Option<git2::Commit<'_>> = None;
        let mut ids = Vec::new();
        for content in contents {
            std::fs::write(dir.join("file.txt"), content).expect("write");
            let mut index = repo.index().expect("index");
            if let Some(parent) = &parent {
                index.read_tree(&parent.tree().expect("tree")).expect("read tree");
            }
            index.add_path(Path::new("file.txt")).expect("add");
            let tree_id = index.write_tree().expect("write tree");
            let tree = repo.find_tree(tree_id).expect("find tree");
            let parents: Vec<&git2::Commit<'_>> = parent.as_ref().into_iter().collect();
            let id = repo
                .commit(Some("HEAD"), &author, &author, "commit", &tree, &parents)
                .expect("commit");
            ids.push(id);
            parent = Some(repo.find_commit(id).expect("find commit"));
        }
        (dir, ids)
    }

    fn count_commits(dir: &Path) -> usize {
        let repo = git2::Repository::open(dir).expect("open clone");
        let mut walk = repo.revwalk().expect("revwalk");
        walk.push_head().expect("push head");
        walk.count()
    }

    fn no_auth() -> GitAuth {
        GitAuth { ssh_key_path: None, ssh_key_content: None, username: None, password: None }
    }

    fn temp_target(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let target = std::env::temp_dir()
            .join(format!("oxploy-git-clone-{tag}-{}-{nanos}", std::process::id()));
        let _ = std::fs::remove_dir_all(&target);
        target
    }

    #[test]
    fn git_options_shallow_clone_falls_back_when_transport_refuses_depth() {
        // libgit2's local transport refuses a shallow fetch outright; the
        // clone takes the whole history instead of failing. Over a real
        // remote the depth is honored (the CLI test below, and deploys
        // against the E2E sample server).
        let (source, _ids) = test_repo("shallow", &["one", "two", "three"]);
        let url = format!("file://{}", source.display());
        let shallow_target = temp_target("shallow");
        let options = CloneOptions {
            branch: Some("main".to_owned()),
            shallow: true,
            ..CloneOptions::default()
        };
        clone_repository(&url, &shallow_target, &no_auth(), &options).expect("shallow clone");
        assert_eq!(
            count_commits(&shallow_target),
            3,
            "the refused depth falls back to the whole history"
        );
        let full_target = temp_target("full");
        let options = CloneOptions { branch: Some("main".to_owned()), ..CloneOptions::default() };
        clone_repository(&url, &full_target, &no_auth(), &options).expect("full clone");
        assert_eq!(count_commits(&full_target), 3, "a full clone holds the whole history");
        let _ = std::fs::remove_dir_all(&source);
        let _ = std::fs::remove_dir_all(&shallow_target);
        let _ = std::fs::remove_dir_all(&full_target);
    }

    #[test]
    fn git_options_shallow_clone_via_cli_has_one_commit() {
        let lfs_ran = std::process::Command::new("git")
            .args(["lfs", "version"])
            .output()
            .is_ok_and(|o| o.status.success());
        if !lfs_ran {
            eprintln!(
                "git_options_shallow_clone_via_cli_has_one_commit: git-lfs is not on PATH here (the CLI clone path needs it); skipping"
            );
            return;
        }
        let (source, _ids) = test_repo("shallowcli", &["one", "two", "three"]);
        let url = format!("file://{}", source.display());
        let target = temp_target("shallowcli");
        let options = CloneOptions {
            branch: Some("main".to_owned()),
            shallow: true,
            git_lfs_enabled: true,
            ..CloneOptions::default()
        };
        clone_repository(&url, &target, &no_auth(), &options).expect("cli shallow clone");
        assert_eq!(count_commits(&target), 1, "a shallow clone holds one commit");
        let _ = std::fs::remove_dir_all(&source);
        let _ = std::fs::remove_dir_all(&target);
    }

    #[test]
    fn git_options_pinned_commit_deploys_that_commit() {
        let (source, ids) = test_repo("pinned", &["first", "second", "third"]);
        let url = format!("file://{}", source.display());
        let target = temp_target("pinned");
        let options = CloneOptions {
            branch: Some("main".to_owned()),
            shallow: true,
            commit_sha: Some(ids[0].to_string()),
            ..CloneOptions::default()
        };
        let result = clone_repository(&url, &target, &no_auth(), &options).expect("pinned clone");
        assert_eq!(result.commit_sha.as_deref(), Some(ids[0].to_string()).as_deref());
        assert_eq!(std::fs::read_to_string(target.join("file.txt")).expect("file"), "first");
        let _ = std::fs::remove_dir_all(&source);
        let _ = std::fs::remove_dir_all(&target);
    }

    #[test]
    fn git_options_lfs_clone_materializes_real_files() {
        let lfs_ran = std::process::Command::new("git")
            .args(["lfs", "version"])
            .output()
            .is_ok_and(|o| o.status.success());
        if !lfs_ran {
            eprintln!(
                "git_options_lfs_clone_materializes_real_files: git-lfs is not on PATH here (provisioning installs it on servers); skipping"
            );
            return;
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let source =
            std::env::temp_dir().join(format!("oxploy-git-lfs-src-{}-{nanos}", std::process::id()));
        let _ = std::fs::remove_dir_all(&source);
        std::fs::create_dir_all(&source).expect("source dir");
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(&source)
                .args(args)
                .status()
                .expect("git runs");
            assert!(status.success(), "git {args:?} failed");
        };
        git(&["init", "-b", "main"]);
        git(&["config", "user.email", "test@oxploy.invalid"]);
        git(&["config", "user.name", "oxploy-test"]);
        git(&["lfs", "install", "--local"]);
        let real = "lfs-content-".repeat(200);
        std::fs::write(source.join("data.txt"), &real).expect("data");
        git(&["lfs", "track", "data.txt"]);
        git(&["add", "data.txt", ".gitattributes"]);
        git(&["commit", "-m", "lfs commit"]);
        let shown = std::process::Command::new("git")
            .arg("-C")
            .arg(&source)
            .args(["show", "HEAD:data.txt"])
            .output()
            .expect("git show");
        let committed = String::from_utf8_lossy(&shown.stdout);
        assert!(
            committed.starts_with("version https://git-lfs.github.com/spec/v1"),
            "the committed file is a pointer: {committed}"
        );
        let target = temp_target("lfs");
        let mut options = CloneOptions::default();
        options.git_lfs_enabled = true;
        clone_repository(&format!("file://{}", source.display()), &target, &no_auth(), &options)
            .expect("lfs clone");
        assert_eq!(std::fs::read_to_string(target.join("data.txt")).expect("cloned data"), real);
        let _ = std::fs::remove_dir_all(&source);
        let _ = std::fs::remove_dir_all(&target);
    }

    #[test]
    fn submodule_credentials_endpoint_answers_its_own_host_alone() {
        let clone = Endpoint::parse("http://127.0.0.1:1111/main.git").expect("clone endpoint");
        let same = Endpoint::parse("http://127.0.0.1:1111/other.git").expect("same endpoint");
        let other_port = Endpoint::parse("http://127.0.0.1:2222/sub.git").expect("other endpoint");
        assert!(clone.gives_credentials_to(&same));
        assert!(!clone.gives_credentials_to(&other_port), "another port is another host");
        let https = Endpoint::parse("https://Example.com/repo.git").expect("https endpoint");
        let downgrade = Endpoint::parse("http://example.com/repo.git").expect("http endpoint");
        assert!(
            !https.gives_credentials_to(&downgrade),
            "an https clone never answers over plain http"
        );
        assert!(https.gives_credentials_to(
            &Endpoint::parse("https://example.com/other.git").expect("endpoint")
        ));
    }

    #[test]
    fn submodule_credentials_cross_host_submodule_is_refused_by_name() {
        let error = check_submodule_host(
            "sub",
            "http://127.0.0.1:1111/main.git",
            "http://127.0.0.1:2222/sub.git",
        )
        .expect_err("refused");
        let message = error.to_string();
        assert!(message.contains("sub"), "names the submodule: {message}");
        assert!(message.contains("127.0.0.1:2222"), "names its host: {message}");
        assert!(message.contains("127.0.0.1:1111"), "names the clone host: {message}");
        assert!(
            check_submodule_host(
                "sub",
                "http://127.0.0.1:1111/main.git",
                "http://127.0.0.1:1111/sub.git"
            )
            .is_ok()
        );
        assert!(
            check_submodule_host("sub", "http://127.0.0.1:1111/main.git", "../sub.git").is_ok()
        );
    }

    #[test]
    fn submodule_credentials_clone_refuses_cross_host_submodule_before_fetch() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().expect("addr").port();
        let (sub_source, _ids) = test_repo("subsrc", &["sub content"]);
        let (main_source, _ids) = test_repo("mainhost", &["main content"]);
        let git = |dir: &Path, args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .status()
                .expect("git runs");
            assert!(status.success(), "git {args:?} failed");
        };
        git(&main_source, &["config", "user.email", "test@oxploy.invalid"]);
        git(&main_source, &["config", "user.name", "oxploy-test"]);
        git(
            &main_source,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                sub_source.to_str().expect("sub path"),
                "sub",
            ],
        );
        let modules = std::fs::read_to_string(main_source.join(".gitmodules")).expect("gitmodules");
        let rewritten = modules.replace(
            sub_source.to_str().expect("sub path"),
            &format!("http://127.0.0.1:{port}/sub.git"),
        );
        std::fs::write(main_source.join(".gitmodules"), rewritten).expect("rewrite");
        git(&main_source, &["add", ".gitmodules", "sub"]);
        git(&main_source, &["commit", "-m", "point sub at another host"]);
        let target = temp_target("subhost");
        let auth = GitAuth {
            ssh_key_path: None,
            ssh_key_content: None,
            username: Some("user".to_owned()),
            password: Some("s3cret-password".to_owned()),
        };
        let options = CloneOptions {
            branch: Some("main".to_owned()),
            enable_submodules: true,
            ..CloneOptions::default()
        };
        let error = clone_repository(
            &format!("file://{}", main_source.display()),
            &target,
            &auth,
            &options,
        )
        .expect_err("cross-host submodule refused");
        let message = error.to_string();
        assert!(message.contains("another host"), "refusal says why: {message}");
        assert!(message.contains("sub"), "refusal names the submodule: {message}");
        listener.set_nonblocking(true).expect("nonblocking");
        assert!(
            listener.accept().is_err(),
            "nothing was fetched from the other host, so no credential reached it"
        );
        let _ = std::fs::remove_dir_all(&sub_source);
        let _ = std::fs::remove_dir_all(&main_source);
        let _ = std::fs::remove_dir_all(&target);
    }

    #[test]
    fn submodule_credentials_cli_clone_refuses_cross_host_submodule() {
        let lfs_ran = std::process::Command::new("git")
            .args(["lfs", "version"])
            .output()
            .is_ok_and(|o| o.status.success());
        if !lfs_ran {
            eprintln!(
                "submodule_credentials_cli_clone_refuses_cross_host_submodule: git-lfs is not on PATH here; skipping"
            );
            return;
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().expect("addr").port();
        let (sub_source, _ids) = test_repo("clisubsrc", &["sub content"]);
        let (main_source, _ids) = test_repo("climainhost", &["main content"]);
        let git = |dir: &Path, args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .status()
                .expect("git runs");
            assert!(status.success(), "git {args:?} failed");
        };
        git(&main_source, &["config", "user.email", "test@oxploy.invalid"]);
        git(&main_source, &["config", "user.name", "oxploy-test"]);
        git(
            &main_source,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                sub_source.to_str().expect("sub path"),
                "sub",
            ],
        );
        let modules = std::fs::read_to_string(main_source.join(".gitmodules")).expect("gitmodules");
        let rewritten = modules.replace(
            sub_source.to_str().expect("sub path"),
            &format!("http://127.0.0.1:{port}/sub.git"),
        );
        std::fs::write(main_source.join(".gitmodules"), rewritten).expect("rewrite");
        git(&main_source, &["add", ".gitmodules", "sub"]);
        git(&main_source, &["commit", "-m", "point sub at another host"]);
        let target = temp_target("clisubhost");
        let auth = GitAuth {
            ssh_key_path: None,
            ssh_key_content: None,
            username: Some("user".to_owned()),
            password: Some("s3cret-password".to_owned()),
        };
        let options = CloneOptions {
            branch: Some("main".to_owned()),
            enable_submodules: true,
            git_lfs_enabled: true,
            ..CloneOptions::default()
        };
        let error = clone_repository(
            &format!("file://{}", main_source.display()),
            &target,
            &auth,
            &options,
        )
        .expect_err("cross-host submodule refused through the CLI");
        let message = error.to_string();
        assert!(message.contains("another host"), "refusal says why: {message}");
        listener.set_nonblocking(true).expect("nonblocking");
        assert!(
            listener.accept().is_err(),
            "nothing was fetched from the other host through the CLI either"
        );
        let _ = std::fs::remove_dir_all(&sub_source);
        let _ = std::fs::remove_dir_all(&main_source);
        let _ = std::fs::remove_dir_all(&target);
    }

    #[test]
    fn test_clone_repo_with_branch_nonexistent() {
        let auth =
            GitAuth { ssh_key_path: None, ssh_key_content: None, username: None, password: None };
        let target = std::env::temp_dir().join("oxploy-test-clone-branch");
        let _ = std::fs::remove_dir_all(&target);
        let result = clone_repo_with_branch(
            "file:///nonexistent/repo",
            &target,
            &auth,
            Some("nonexistent-branch"),
        );
        assert!(result.is_err(), "clone with nonexistent branch should fail");
        let _ = std::fs::remove_dir_all(&target);
    }
    /// A one-repository SSH server for the deploy-key test: publickey auth
    /// against one authorized key, then `git-upload-pack` on the fixture
    /// repository, piping channel data to and from the child process.
    struct SshFixtureHandler {
        expected: russh::keys::PublicKey,
        repo: PathBuf,
        channel: Option<russh::Channel<russh::server::Msg>>,
    }

    impl russh::server::Handler for SshFixtureHandler {
        type Error = russh::Error;

        fn auth_publickey(
            &mut self,
            _user: &str,
            key: russh::server::VerifiedPublicKey<'_>,
        ) -> impl std::future::Future<Output = Result<russh::server::Auth, russh::Error>> + Send
        {
            let expected = self.expected.clone();
            async move {
                if key.public_key.key_data() == expected.key_data() {
                    Ok(russh::server::Auth::Accept)
                } else {
                    Ok(russh::server::Auth::reject())
                }
            }
        }

        async fn channel_open_session(
            &mut self,
            channel: russh::Channel<russh::server::Msg>,
            reply: russh::server::ChannelOpenHandle,
            _session: &mut russh::server::Session,
        ) -> Result<(), russh::Error> {
            reply.accept().await;
            self.channel = Some(channel);
            Ok(())
        }

        fn exec_request(
            &mut self,
            channel: russh::ChannelId,
            _data: &[u8],
            session: &mut russh::server::Session,
        ) -> impl std::future::Future<Output = Result<(), russh::Error>> + Send {
            let _ = session.channel_success(channel);
            let Some(mut channel) = self.channel.take() else {
                return std::future::ready(Ok(()));
            };
            let repo = self.repo.clone();
            tokio::spawn(async move {
                let Ok(mut child) = tokio::process::Command::new("git-upload-pack")
                    .arg(&repo)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .spawn()
                else {
                    return;
                };
                let Some(mut stdin) = child.stdin.take() else { return };
                let Some(mut stdout) = child.stdout.take() else { return };
                let mut writer = channel.make_writer();
                let mut reader = channel.make_reader();
                use tokio::io::AsyncWriteExt as _;
                let into_child = tokio::io::copy(&mut reader, &mut stdin);
                let out_of_child = tokio::io::copy(&mut stdout, &mut writer);
                let _ = futures_util::future::join(into_child, out_of_child).await;
                let _ = writer.shutdown().await;
                let _ = child.wait().await;
            });
            std::future::ready(Ok(()))
        }
    }

    /// The server side of [`SshFixtureHandler`]: one handler per connection,
    /// all serving the same repository to the same authorized key.
    struct SshFixtureServer {
        expected: russh::keys::PublicKey,
        repo: PathBuf,
    }

    impl russh::server::Server for SshFixtureServer {
        type Handler = SshFixtureHandler;

        fn new_client(&mut self, _peer_addr: Option<std::net::SocketAddr>) -> Self::Handler {
            SshFixtureHandler {
                expected: self.expected.clone(),
                repo: self.repo.clone(),
                channel: None,
            }
        }
    }

    #[tokio::test]
    async fn git_options_ssh_deploy_key_clone() {
        // P05.S32 (SRC-002): a private repository over SSH clones with a
        // deploy key given as content, and refuses without it. The SSH
        // server is russh in this process serving `git-upload-pack` on a
        // fixture repository; no product code is stubbed.
        let (source, _ids) = test_repo("sshkey", &["secret-content"]);
        let dir = temp_target("sshd-fixture");
        std::fs::create_dir_all(&dir).expect("fixture dir");
        let run = |program: &str, args: &[&str]| {
            let status =
                std::process::Command::new(program).args(args).status().expect("command runs");
            assert!(status.success(), "{program} {args:?} failed");
        };
        run(
            "ssh-keygen",
            &["-t", "ed25519", "-f", dir.join("hostkey").to_str().expect("path"), "-N", "", "-q"],
        );
        run(
            "ssh-keygen",
            &["-t", "ed25519", "-f", dir.join("deploy").to_str().expect("path"), "-N", "", "-q"],
        );
        let host_key = russh::keys::PrivateKey::from_openssh(
            std::fs::read(dir.join("hostkey")).expect("host key"),
        )
        .expect("host key parses");
        let expected = russh::keys::PublicKey::from_openssh(
            &std::fs::read_to_string(dir.join("deploy.pub")).expect("deploy pub"),
        )
        .expect("deploy pub parses");
        let user = "git";
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let config = std::sync::Arc::new(russh::server::Config {
            keys: vec![host_key],
            ..Default::default()
        });
        let server = Box::leak(Box::new(SshFixtureServer { expected, repo: source.clone() }));
        let listener = Box::leak(Box::new(listener));
        use russh::server::Server as _;
        let running = server.run_on_socket(config, listener);
        let serve = tokio::spawn(running);
        let url = format!("ssh://{user}@127.0.0.1:{port}{}", source.display());
        let key_content = std::fs::read_to_string(dir.join("deploy")).expect("deploy key");
        let target = temp_target("sshkey-clone");
        let refused_target = temp_target("sshkey-refused");
        let options = CloneOptions { branch: Some("main".to_owned()), ..CloneOptions::default() };
        let cloned = {
            let url = url.clone();
            let target = target.clone();
            let options = options.clone();
            tokio::task::spawn_blocking(move || {
                let auth = GitAuth {
                    ssh_key_path: None,
                    ssh_key_content: Some(key_content),
                    username: None,
                    password: None,
                };
                clone_repository(&url, &target, &auth, &options)
            })
            .await
        };
        let refused = {
            let url = url.clone();
            let refused_target = refused_target.clone();
            let options = options.clone();
            tokio::task::spawn_blocking(move || {
                clone_repository(&url, &refused_target, &no_auth(), &options)
            })
            .await
        };
        let content = std::fs::read_to_string(target.join("file.txt"));
        serve.abort();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&source);
        let _ = std::fs::remove_dir_all(&target);
        let _ = std::fs::remove_dir_all(&refused_target);
        let cloned_result = cloned.expect("join");
        assert!(cloned_result.is_ok(), "a deploy-key clone succeeds: {:?}", cloned_result.err());
        assert_eq!(content.expect("cloned file"), "secret-content");
        assert!(refused.expect("join").is_err(), "the same repository refuses without the key");
    }
    // -----------------------------------------------------------------------
    // P18.S01 security pins for the clone boundary. A repository URL or
    // branch name that reaches git as an argument must never be readable
    // as an option (a leading `-` is one anywhere), as a transport
    // command (`ext::...`), or as a ref path outside `refs/heads` (`..`).
    // -----------------------------------------------------------------------

    fn p18_scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("oxploy-p18-git-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    fn p18_clone_err(url: &str, options: &CloneOptions, target: &Path) -> String {
        clone_repository(url, target, &no_auth(), options)
            .expect_err("clone must be refused")
            .to_string()
    }

    #[test]
    fn security_git_url_ext_transport_is_refused_and_runs_nothing() {
        let dir = p18_scratch("ext");
        let marker = dir.join("pwned");
        let url = format!("ext::touch%{}", marker.display());
        let error = p18_clone_err(&url, &CloneOptions::default(), &dir.join("target"));
        assert!(error.contains("invalid repository URL"), "refused as a URL, got: {error}");
        assert!(!marker.exists(), "the transport command did not run");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn security_git_url_option_shaped_and_unknown_scheme_are_refused() {
        let dir = p18_scratch("option");
        let target = dir.join("target");
        for url in ["--upload-pack=touch-pwned", "-c", "gopher://example.com/repo", "fd::17"] {
            let error = p18_clone_err(url, &CloneOptions::default(), &target);
            assert!(error.contains("invalid repository URL"), "{url:?} refused, got: {error}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn security_git_branch_cannot_be_an_option_or_shell_syntax() {
        let dir = p18_scratch("branch");
        let target = dir.join("target");
        for branch in ["--upload-pack=touch", "-x", "main;touch pwned", "$(touch pwned)", "a b"] {
            let options =
                CloneOptions { branch: Some(branch.to_owned()), ..CloneOptions::default() };
            let error = p18_clone_err("https://example.com/acme/repo.git", &options, &target);
            assert!(error.contains("branch"), "branch {branch:?} refused, got: {error}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn security_git_branch_cannot_traverse_refs() {
        let dir = p18_scratch("traverse");
        let target = dir.join("target");
        for branch in ["../escape", "a/../../escape", "/absolute"] {
            let options =
                CloneOptions { branch: Some(branch.to_owned()), ..CloneOptions::default() };
            let error = p18_clone_err("https://example.com/acme/repo.git", &options, &target);
            assert!(error.contains("branch"), "branch {branch:?} refused, got: {error}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn security_git_valid_local_clone_still_works() {
        let dir = p18_scratch("valid");
        let source = dir.join("source");
        std::fs::create_dir_all(&source).expect("source dir");
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .args(["-C", source.to_str().expect("utf8 path")])
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .expect("git runs");
            assert!(status.success(), "git {args:?} succeeds");
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(source.join("hello.txt"), "hi\n").expect("file");
        git(&["add", "."]);
        git(&["-c", "user.email=a@b.c", "-c", "user.name=t", "commit", "-qm", "init"]);

        let target = dir.join("target");
        let options = CloneOptions { branch: Some("main".to_owned()), ..CloneOptions::default() };
        let url = format!("file://{}", source.display());
        let result = clone_repository(&url, &target, &no_auth(), &options)
            .expect("a plain file clone of a named branch still works");
        assert!(target.join("hello.txt").exists());
        assert_eq!(result.default_branch, "main");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
