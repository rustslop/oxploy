//! Git operations using `git2`.
//!
//! Provides async wrappers around `git2` for cloning, pulling, and
//! inspecting Git repositories.

use std::path::{Path, PathBuf};

use git2::{BranchType, FetchOptions, RemoteCallbacks, Repository};
use tokio::task;

use crate::error::InfraError;

/// Information about the last commit in a repository.
#[derive(Debug, Clone)]
pub struct CommitInfo {
    /// Commit SHA (full 40-character hex string).
    pub id: String,
    /// Commit short SHA (7 characters).
    pub short_id: String,
    /// Author name.
    pub author_name: String,
    /// Author email.
    pub author_email: String,
    /// Commit message summary (first line).
    pub message: String,
    /// Commit timestamp as Unix epoch seconds.
    pub timestamp: i64,
    /// Reference branch name (e.g. "refs/heads/main").
    pub reference: Option<String>,
}

/// Authentication credentials for Git operations.
#[derive(Debug, Clone)]
pub enum GitAuth {
    /// SSH authentication with a private key.
    Ssh {
        /// Path to the SSH private key file.
        private_key_path: PathBuf,
        /// SSH passphrase (if the key is encrypted).
        passphrase: Option<String>,
    },
    /// Token-based authentication (GitHub/GitLab/Bitbucket personal access token).
    Token {
        /// Personal access token.
        token: String,
    },
    /// Basic username/password authentication.
    Basic {
        /// Username.
        username: String,
        /// Password.
        password: String,
    },
}

/// Clone a Git repository.
///
/// # Arguments
///
/// * `url` - Remote repository URL.
/// * `path` - Local directory to clone into (will be created).
/// * `branch` - Branch to checkout (e.g. "main"). Uses default if `None`.
/// * `auth` - Optional authentication credentials.
///
/// # Errors
///
/// Returns [`InfraError::GitClone`] if the clone operation fails.
pub async fn clone_repo(
    url: &str,
    path: &Path,
    branch: Option<&str>,
    auth: Option<&GitAuth>,
) -> Result<(), InfraError> {
    let url = url.to_owned();
    let path = path.to_owned();
    let branch = branch.map(|b| b.to_owned());
    let auth = auth.cloned();

    task::spawn_blocking(move || clone_repo_inner(&url, &path, branch.as_deref(), auth.as_ref()))
        .await
        .map_err(|e| InfraError::GitClone {
            url: url.clone(),
            reason: format!("task join error: {e}"),
        })?
}

fn clone_repo_inner(
    url: &str,
    path: &Path,
    branch: Option<&str>,
    auth: Option<&GitAuth>,
) -> Result<(), InfraError> {
    // Create parent directories
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let mut builder = git2::Repository::clone_builder();
    builder.fetch_options(fetch_options(auth));

    if let Some(branch_name) = branch {
        builder.branch(branch_name);
    }

    let _repo = builder.clone(url, path).map_err(|e| InfraError::GitClone {
        url: url.to_owned(),
        reason: e.message().to_owned(),
    })?;

    Ok(())
}

/// Pull the latest changes for a repository.
///
/// # Arguments
///
/// * `path` - Path to the local repository.
/// * `branch` - Branch to pull (e.g. "main"). Uses current branch if `None`.
///
/// # Errors
///
/// Returns [`InfraError::GitPull`] if the pull operation fails.
pub async fn pull_repo(path: &Path, branch: Option<&str>) -> Result<(), InfraError> {
    let path = path.to_owned();
    let branch = branch.map(|b| b.to_owned());

    task::spawn_blocking(move || pull_repo_inner(&path, branch.as_deref())).await.map_err(|e| {
        InfraError::GitPull { path: path.clone(), reason: format!("task join error: {e}") }
    })?
}

fn pull_repo_inner(path: &Path, branch: Option<&str>) -> Result<(), InfraError> {
    let repo = Repository::open(path).map_err(|e| InfraError::GitPull {
        path: path.to_owned(),
        reason: format!("failed to open repository: {e}"),
    })?;

    // Determine which branch to pull
    let refname = if let Some(branch_name) = branch {
        format!("refs/heads/{branch_name}")
    } else {
        let head = repo.head().map_err(|e| InfraError::GitPull {
            path: path.to_owned(),
            reason: format!("failed to get HEAD: {e}"),
        })?;
        let shorthand = head.shorthand().ok_or_else(|| InfraError::GitPull {
            path: path.to_owned(),
            reason: "HEAD is detached, cannot pull".to_owned(),
        })?;
        format!("refs/heads/{shorthand}")
    };

    // Find the remote (default to "origin")
    let remote_name = "origin";
    let mut remote = repo.find_remote(remote_name).map_err(|e| InfraError::GitPull {
        path: path.to_owned(),
        reason: format!("failed to find remote '{remote_name}': {e}"),
    })?;

    let refspec = format!("{refname}:{refname}");
    let mut fetch_opts = git2::FetchOptions::new();
    let mut cbs = RemoteCallbacks::new();
    cbs.credentials(|_url, username_from_url, _allowed_types| git2::Cred::default());
    fetch_opts.remote_callbacks(cbs);

    remote.fetch(&[&refspec], Some(&mut fetch_opts), None).map_err(|e| InfraError::GitPull {
        path: path.to_owned(),
        reason: format!("fetch failed: {e}"),
    })?;

    // Fast-forward merge
    let fetch_head = repo.find_reference("FETCH_HEAD").map_err(|e| InfraError::GitPull {
        path: path.to_owned(),
        reason: format!("failed to find FETCH_HEAD: {e}"),
    })?;
    let fetch_commit = fetch_head.peel_to_commit().map_err(|e| InfraError::GitPull {
        path: path.to_owned(),
        reason: format!("failed to peel FETCH_HEAD to commit: {e}"),
    })?;

    let head_ref = repo.find_reference(&refname).map_err(|e| InfraError::GitPull {
        path: path.to_owned(),
        reason: format!("failed to find reference '{refname}': {e}"),
    })?;

    let head_commit = head_ref.peel_to_commit().map_err(|e| InfraError::GitPull {
        path: path.to_owned(),
        reason: format!("failed to peel HEAD to commit: {e}"),
    })?;

    // Check if already up to date
    if head_commit.id() == fetch_commit.id() {
        tracing::debug!("repository is already up to date");
        return Ok(());
    }

    // Fast-forward
    head_ref.set_target(fetch_commit.id(), "fast-forward pull").map_err(|e| {
        InfraError::GitPull {
            path: path.to_owned(),
            reason: format!("failed to fast-forward: {e}"),
        }
    })?;

    // Update working tree
    repo.checkout_head(Some(git2::build::CheckoutBuilder::default().force())).map_err(|e| {
        InfraError::GitPull { path: path.to_owned(), reason: format!("failed to checkout: {e}") }
    })?;

    Ok(())
}

/// Get information about the last (HEAD) commit in a repository.
///
/// # Errors
///
/// Returns [`InfraError::Git`] if the repository cannot be opened or HEAD is not available.
pub async fn get_last_commit(path: &Path) -> Result<CommitInfo, InfraError> {
    let path = path.to_owned();

    task::spawn_blocking(move || {
        let repo = Repository::open(&path)?;

        let head = repo.head()?;
        let commit = head.peel_to_commit()?;
        let author = commit.author();
        let time = commit.time();

        let reference = head.name().map(|s| s.to_owned());

        Ok(CommitInfo {
            id: commit.id().to_string(),
            short_id: commit.id().to_string()[..7].to_owned(),
            author_name: author.name().unwrap_or("<unknown>").to_owned(),
            author_email: author.email().unwrap_or("<unknown>").to_owned(),
            message: commit
                .message()
                .unwrap_or("<no message>")
                .lines()
                .next()
                .unwrap_or("<no message>")
                .to_owned(),
            timestamp: time.seconds(),
            reference,
        })
    })
    .await
    .map_err(|e| InfraError::Git(e.to_string()))?
}

/// Get the current branch name of a repository.
///
/// # Errors
///
/// Returns [`InfraError::Git`] if the repository cannot be opened or HEAD is detached.
pub async fn get_current_branch(path: &Path) -> Result<String, InfraError> {
    let path = path.to_owned();

    task::spawn_blocking(move || {
        let repo = Repository::open(&path)?;
        let head = repo.head()?;

        head.shorthand()
            .ok_or_else(|| InfraError::Git("HEAD is detached, no current branch".to_owned()))
            .map(|s| s.to_owned())
    })
    .await
    .map_err(|e| InfraError::Git(e.to_string()))?
}

/// Check if a path contains a valid Git repository.
///
/// # Errors
///
/// Returns [`InfraError::Git`] if the check fails.
pub async fn is_git_repository(path: &Path) -> Result<bool, InfraError> {
    let path = path.to_owned();

    task::spawn_blocking(move || Repository::open(&path).is_ok())
        .await
        .map_err(|e| InfraError::Git(e.to_string()))
}

/// Build fetch options from optional authentication.
fn fetch_options(auth: Option<&GitAuth>) -> FetchOptions<'static> {
    let mut cbs = RemoteCallbacks::new();

    if let Some(auth_config) = auth {
        let auth_config = auth_config.clone();
        cbs.credentials(move |_url, username_from_url, _allowed_types| match &auth_config {
            GitAuth::Ssh { private_key_path, passphrase } => git2::Cred::ssh_key(
                username_from_url.unwrap_or("git"),
                None,
                private_key_path,
                passphrase.as_deref(),
            ),
            GitAuth::Token { token } => git2::Cred::userpass_plaintext(token, "x-oauth-basic"),
            GitAuth::Basic { username, password } => {
                git2::Cred::userpass_plaintext(username, password)
            }
        });
    } else {
        cbs.credentials(|_url, _username_from_url, _allowed_types| git2::Cred::default());
    }

    let mut fetch_opts = FetchOptions::new();
    fetch_opts.remote_callbacks(cbs);
    fetch_opts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_info_fields() {
        let info = CommitInfo {
            id: "abc123".repeat(7).to_owned(),
            short_id: "abc1234".to_owned(),
            author_name: "Test".to_owned(),
            author_email: "test@example.com".to_owned(),
            message: "Initial commit".to_owned(),
            timestamp: 1_700_000_000,
            reference: Some("refs/heads/main".to_owned()),
        };
        assert_eq!(info.short_id.len(), 7);
        assert_eq!(info.author_name, "Test");
    }

    #[test]
    fn git_auth_ssh_variant() {
        let auth = GitAuth::Ssh { private_key_path: PathBuf::from("/tmp/key"), passphrase: None };
        match auth {
            GitAuth::Ssh { private_key_path, .. } => {
                assert_eq!(private_key_path, PathBuf::from("/tmp/key"));
            }
            _ => panic!("expected Ssh variant"),
        }
    }

    #[test]
    fn git_auth_token_variant() {
        let auth = GitAuth::Token { token: "ghp_xxx".to_owned() };
        match auth {
            GitAuth::Token { token } => {
                assert_eq!(token, "ghp_xxx");
            }
            _ => panic!("expected Token variant"),
        }
    }
}
