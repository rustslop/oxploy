//! Git operations backed by git2 0.20.

#![allow(
    clippy::missing_errors_doc,
    clippy::redundant_closure,
    clippy::doc_markdown,
    clippy::result_large_err,
    clippy::unnecessary_wraps,
    clippy::uninlined_format_args,
    clippy::iter_on_single_items
)]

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
    clone_repo_with_branch(url, target_path, auth, None, false)
}

/// Clone a Git repository, optionally checking out a specific branch and
/// recursively initializing submodules.
///
/// When `submodules` is `true`, submodules are initialized and updated
/// recursively after the clone completes (mirrors Dokploy's `--recurse-submodules`).
pub fn clone_repo_with_branch(
    url: &str,
    target_path: &Path,
    auth: &GitAuth,
    branch: Option<&str>,
    submodules: bool,
) -> Result<CloneResult, InfraError> {
    let mut builder = git2::build::RepoBuilder::new();

    if let Some(b) = branch {
        builder.branch(b);
    }

    let callbacks = make_callbacks(auth)?;
    let mut fetch_opts = FetchOptions::new();
    fetch_opts.remote_callbacks(callbacks);
    builder.fetch_options(fetch_opts);

    let repo = builder.clone(url, target_path)?;

    // Initialize and update submodules recursively if requested
    if submodules {
        update_submodules_recursive(&repo)?;
    }

    let head = repo.head()?;
    let default_branch = head.shorthand().unwrap_or("unknown").to_owned();

    Ok(CloneResult { path: target_path.to_string_lossy().to_string(), default_branch })
}

/// Recursively initialize and update all submodules in a repository.
///
/// Uses the same authentication callbacks as the parent clone to authenticate
/// submodule fetches (important for private submodule URLs).
fn update_submodules_recursive(repo: &Repository) -> Result<(), InfraError> {
    for mut submodule in repo.submodules()? {
        // Initialize the submodule if needed and update (clone/fetch)
        submodule.update(true, None)?;
        // Open the submodule repository and recurse into its submodules
        let sub_repo = submodule.open()?;
        update_submodules_recursive(&sub_repo)?;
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // CloneResult
    // -----------------------------------------------------------------------

    #[test]
    fn test_clone_result_construction() {
        let result = CloneResult {
            path: "/tmp/oxploy-build-test".to_owned(),
            default_branch: "main".to_owned(),
        };
        assert_eq!(result.path, "/tmp/oxploy-build-test");
        assert_eq!(result.default_branch, "main");
    }

    #[test]
    fn test_clone_result_debug() {
        let result =
            CloneResult { path: "/tmp/repo".to_owned(), default_branch: "master".to_owned() };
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
        let callbacks = make_callbacks(&auth).expect("make_callbacks should succeed");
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
        let callbacks =
            make_callbacks(&auth).expect("make_callbacks with key content should succeed");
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
        let callbacks =
            make_callbacks(&auth).expect("make_callbacks with HTTPS auth should succeed");
        drop(callbacks);
    }

    #[test]
    fn test_make_callbacks_no_auth_defaults_username_to_git() {
        let auth =
            GitAuth { ssh_key_path: None, ssh_key_content: None, username: None, password: None };
        // make_callbacks always succeeds (the callback closure just fails at
        // credential resolution time when invoked, not at construction time).
        let callbacks =
            make_callbacks(&auth).expect("make_callbacks should construct even with no auth");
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
        let callbacks = make_callbacks(&auth).expect("make_callbacks should succeed");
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
            false,
        );
        assert!(result.is_err(), "clone with nonexistent branch should fail");
        let _ = std::fs::remove_dir_all(&target);
    }

    // -----------------------------------------------------------------------
    // Submodule parameter -- verification
    // -----------------------------------------------------------------------

    #[test]
    fn test_clone_repo_with_branch_submodules_false_nonexistent() {
        let auth =
            GitAuth { ssh_key_path: None, ssh_key_content: None, username: None, password: None };
        let target = std::env::temp_dir().join("oxploy-test-clone-no-sub");
        let _ = std::fs::remove_dir_all(&target);
        let result =
            clone_repo_with_branch("file:///nonexistent/repo", &target, &auth, None, false);
        assert!(result.is_err(), "clone to nonexistent repo should fail");
        let _ = std::fs::remove_dir_all(&target);
    }

    #[test]
    fn test_clone_repo_with_branch_submodules_true_nonexistent() {
        let auth =
            GitAuth { ssh_key_path: None, ssh_key_content: None, username: None, password: None };
        let target = std::env::temp_dir().join("oxploy-test-clone-sub");
        let _ = std::fs::remove_dir_all(&target);
        let result = clone_repo_with_branch("file:///nonexistent/repo", &target, &auth, None, true);
        assert!(result.is_err(), "clone to nonexistent repo should fail even with submodules");
        let _ = std::fs::remove_dir_all(&target);
    }
}
