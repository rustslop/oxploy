//! Security pins for the git clone boundary (P18.S01 / REL-001).
//!
//! A repository URL or branch name that reaches git as an argument must
//! never be readable as an option (`-b` aside, a leading `-` is one
//! anywhere), as a transport command (`ext::...`), or as a ref path
//! outside `refs/heads` (`..`). These tests drive the public
//! `clone_repository` entry every clone crosses, git2 and CLI alike, and
//! check the refusal happens before anything is fetched or run.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::Command;

use oxploy_infra::git::{CloneOptions, GitAuth, clone_repository};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("oxploy-p18-git-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir");
    dir
}

fn no_auth() -> GitAuth {
    GitAuth { ssh_key_path: None, ssh_key_content: None, username: None, password: None }
}

fn clone_err(url: &str, options: &CloneOptions, target: &Path) -> String {
    match clone_repository(url, target, &no_auth(), options) {
        Ok(_) => panic!("clone of {url:?} must be refused"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn security_git_url_ext_transport_is_refused_and_runs_nothing() {
    let dir = scratch("ext");
    let marker = dir.join("pwned");
    let url = format!("ext::touch%{}", marker.display());
    let error = clone_err(&url, &CloneOptions::default(), &dir.join("target"));
    assert!(error.contains("invalid repository URL"), "refused as a URL, got: {error}");
    assert!(!marker.exists(), "the transport command did not run");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn security_git_url_option_shaped_and_unknown_scheme_are_refused() {
    let dir = scratch("option");
    let target = dir.join("target");
    for url in ["--upload-pack=touch-pwned", "-c", "gopher://example.com/repo", "fd::17"] {
        let error = clone_err(url, &CloneOptions::default(), &target);
        assert!(error.contains("invalid repository URL"), "{url:?} refused, got: {error}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn security_git_branch_cannot_be_an_option_or_shell_syntax() {
    let dir = scratch("branch");
    let target = dir.join("target");
    for branch in ["--upload-pack=touch", "-x", "main;touch pwned", "$(touch pwned)", "a b"] {
        let options = CloneOptions { branch: Some(branch.to_owned()), ..CloneOptions::default() };
        let error = clone_err("https://example.com/acme/repo.git", &options, &target);
        assert!(error.contains("branch"), "branch {branch:?} refused, got: {error}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn security_git_branch_cannot_traverse_refs() {
    let dir = scratch("traverse");
    let target = dir.join("target");
    for branch in ["../escape", "a/../../escape", "/absolute"] {
        let options = CloneOptions { branch: Some(branch.to_owned()), ..CloneOptions::default() };
        let error = clone_err("https://example.com/acme/repo.git", &options, &target);
        assert!(error.contains("branch"), "branch {branch:?} refused, got: {error}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn security_git_valid_local_clone_still_works() {
    let dir = scratch("valid");
    let source = dir.join("source");
    std::fs::create_dir_all(&source).expect("source dir");
    let git = |args: &[&str]| {
        let status = Command::new("git")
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
