//! Git operations backed by git2 0.20.

#![allow(clippy::missing_errors_doc, clippy::redundant_closure, clippy::doc_markdown, clippy::result_large_err, clippy::unnecessary_wraps, clippy::uninlined_format_args, clippy::iter_on_single_items)]

use std::path::Path;

use git2::{BranchType, Cred, FetchOptions, PushOptions, RemoteCallbacks, Repository, Signature};

use crate::error::InfraError;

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
}

/// Clone a Git repository.
pub fn clone_repo(
    url: &str,
    target_path: &Path,
    auth: &GitAuth,
) -> Result<CloneResult, InfraError> {
    let mut builder = git2::build::RepoBuilder::new();

    let callbacks = make_callbacks(auth)?;
    let mut fetch_opts = FetchOptions::new();
    fetch_opts.remote_callbacks(callbacks);
    builder.fetch_options(fetch_opts);

    let repo = builder.clone(url, target_path)?;

    let head = repo.head()?;
    let default_branch = head.shorthand().unwrap_or("unknown").to_owned();

    Ok(CloneResult { path: target_path.to_string_lossy().to_string(), default_branch })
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

    let callbacks = make_callbacks(auth)?;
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

    let callbacks = make_callbacks(auth)?;
    let mut push_opts = PushOptions::new();
    push_opts.remote_callbacks(callbacks);

    let mut remote = repo.find_remote("origin")?;
    let refspec = format!("refs/heads/{}:refs/heads/{}", branch_name, branch_name);
    remote.push(&[&refspec], Some(&mut push_opts))?;

    Ok(())
}

/// Get the current branch name of a repository.
pub fn current_branch_name(repo: &Repository) -> Result<String, InfraError> {
    let head = repo.head()?;
    let name = head
        .shorthand()
        .ok_or_else(|| InfraError::OperationFailed("Detached HEAD, no branch name".to_owned()))?;
    Ok(name.to_owned())
}

/// List all branches in a repository.
pub fn list_branches(repo: &Repository) -> Result<Vec<String>, InfraError> {
    let branches = repo.branches(Some(BranchType::Local))?;
    let names: Vec<String> = branches
        .filter_map(|r| r.ok())
        .map(|(branch, _)| branch.name().unwrap_or(None).unwrap_or("unknown").to_owned())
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

/// Create git2 RemoteCallbacks from GitAuth.
fn make_callbacks(auth: &GitAuth) -> Result<RemoteCallbacks<'static>, InfraError> {
    let key_path = auth.ssh_key_path.clone();
    let key_content = auth.ssh_key_content.clone();
    let username = auth.username.clone().unwrap_or_else(|| "git".to_owned());
    let password = auth.password.clone();

    let mut callbacks = RemoteCallbacks::new();

    callbacks.credentials(move |_url, username_from_url, _allowed_types| {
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
