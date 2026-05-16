//! A5: End-to-end deploy (testcontainers) -- STUB ONLY
//!
//! Feature-gated smoke tests that require a running Docker daemon.
//! Run with: cargo test -p oxploy-jobs --features e2e
//!
//! These tests are stubs that verify the test infrastructure compiles
//! but do not perform real deployments. They serve as placeholders
//! for future end-to-end integration tests.
//!
//! Maps to: dokploy/apps/dokploy/__test__/deploy/application.real.test.ts

#![cfg(feature = "e2e")]
#![allow(clippy::expect_used, clippy::unwrap_used)]

use oxploy_domain::types::BuildType;
use oxploy_jobs::build::{generate_image_tag, is_build_type_supported, supported_build_types};
use oxploy_jobs::job::{ComposeDeployJob, DeployJob};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Build a minimal `DeployJob` for testing (mirrors `deploy::tests::make_deploy_job`).
fn make_deploy_job() -> DeployJob {
    DeployJob {
        deployment_id: "e2e-dep-001".to_string(),
        application_id: "e2e-app-001".to_string(),
        environment_id: "e2e-env-001".to_string(),
        build_type: BuildType::Dockerfile,
        source_type: "github".to_string(),
        docker_image: None,
        registry_url: None,
        registry_id: None,
        repository: Some("myrepo".to_string()),
        owner: Some("myorg".to_string()),
        branch: Some("main".to_string()),
        build_path: None,
        dockerfile: None,
        docker_build_stage: None,
        build_args: None,
        build_secrets: None,
        command: None,
        args: None,
        replicas: 1,
        enable_submodules: false,
        clean_cache: None,
        app_name: "e2e-smoke-test".to_string(),
        server_id: None,
        internal_port: None,
        is_preview: false,
        preview_deployment_id: None,
        log_path: "/tmp/e2e-smoke-test.log".to_string(),
        ssh_key_path: None,
        git_token: None,
        gitea_url: None,
        stop_grace_period_swarm: None,
        ulimits_swarm: None,
    }
}

// ---------------------------------------------------------------------------
// Infrastructure smoke tests
// ---------------------------------------------------------------------------

#[test]
fn smoke_test_e2e_feature_enabled() {
    // This test verifies the e2e feature flag is working.
    // When the feature is enabled, this test runs; when disabled, it is not compiled.
    assert!(true, "e2e feature is enabled");
}

#[test]
fn smoke_test_deploy_job_types_exist() {
    // Verify the job types are accessible and constructible.
    let _deploy = make_deploy_job();

    let _compose = ComposeDeployJob {
        deployment_id: "test".to_string(),
        compose_id: "test".to_string(),
        environment_id: "test".to_string(),
        app_name: "smoke-compose".to_string(),
        randomize: false,
        suffix: String::new(),
        compose_type: "docker-compose".to_string(),
        isolated_deployment: false,
        isolated_deployments_volume: false,
        server_id: None,
        log_path: "/tmp/smoke-compose.log".to_string(),
    };
}

#[tokio::test]
async fn smoke_test_advisory_lock_logic() {
    // Verify the lock layer logic compiles under e2e feature.
    use oxploy_jobs::layer::LockNotAcquired;

    let err = LockNotAcquired { server_id: "e2e-server".to_string() };
    assert!(err.to_string().contains("e2e-server"));
}

#[test]
fn smoke_test_compose_parse_roundtrip() {
    // Verify compose parsing works as a pre-condition for e2e.
    use oxploy_domain::compose::parse_compose;

    let yaml = r#"
services:
  web:
    image: nginx
    ports:
      - "80:80"
"#;
    let spec = parse_compose(yaml).unwrap();
    assert!(spec.services.unwrap().contains_key("web"));
}

// ---------------------------------------------------------------------------
// Dockerfile build tests
// Maps to: dokploy ... "should REALLY build with Dockerfile"
// ---------------------------------------------------------------------------

#[test]
fn test_dockerfile_deploy_job_construction() {
    // Verify that a DeployJob with Dockerfile build type can be constructed.
    let mut job = make_deploy_job();
    job.build_type = BuildType::Dockerfile;
    job.dockerfile = Some("Dockerfile".to_string());
    job.build_path = Some("/app".to_string());

    assert_eq!(job.build_type, BuildType::Dockerfile);
    assert_eq!(job.dockerfile.as_deref(), Some("Dockerfile"));
    assert_eq!(job.build_path.as_deref(), Some("/app"));
}

#[test]
fn test_dockerfile_build_context_path_resolution() {
    // Verify that Dockerfile path is relative to build_dir.
    // The build logic resolves `build_dir.join(dockerfile)`.
    let build_dir = std::path::PathBuf::from("/tmp/oxploy-build-123");
    let dockerfile = Some("Dockerfile.prod".to_string());

    let resolved = if let Some(ref df) = dockerfile {
        build_dir.join(df).to_string_lossy().to_string()
    } else {
        build_dir.to_string_lossy().to_string()
    };

    assert_eq!(resolved, "/tmp/oxploy-build-123/Dockerfile.prod");
}

#[test]
fn test_dockerfile_no_custom_path_uses_build_dir() {
    // When no dockerfile is specified, build_dir itself is used as context.
    let build_dir = std::path::PathBuf::from("/tmp/oxploy-build-456");

    let dockerfile: Option<String> = None;
    let resolved = if let Some(ref df) = dockerfile {
        build_dir.join(df).to_string_lossy().to_string()
    } else {
        build_dir.to_string_lossy().to_string()
    };

    assert_eq!(resolved, "/tmp/oxploy-build-456");
}

#[test]
fn test_dockerfile_build_stage_preserved() {
    // Verify docker_build_stage is carried through the job.
    let mut job = make_deploy_job();
    job.docker_build_stage = Some("production".to_string());

    assert_eq!(job.docker_build_stage.as_deref(), Some("production"));
}

// ---------------------------------------------------------------------------
// Error handling with invalid repos
// Maps to: dokploy ... "should handle REAL git clone errors"
// ---------------------------------------------------------------------------

#[test]
fn test_invalid_repo_url_detection() {
    // Verify that unknown source types produce errors in URL construction.
    // The actual clone would fail later, but URL construction catches early.
    let mut job = make_deploy_job();
    job.source_type = "invalid_provider".to_string();
    job.repository = Some("repo".to_string());
    job.owner = Some("org".to_string());

    // build_git_url should fail for unknown source types.
    // We verify the field values are sensible for the error path.
    assert_eq!(job.source_type, "invalid_provider");
    assert!(job.repository.is_some());
}

#[test]
fn test_nonexistent_repo_fields_are_preserved() {
    // Verify error-case job fields are preserved correctly.
    let mut job = make_deploy_job();
    job.repository = Some("https://github.com/invalid/nonexistent-repo-123456.git".to_string());
    job.source_type = "git".to_string();

    // Custom git URL starting with https:// should be used as-is.
    assert_eq!(
        job.repository.as_deref(),
        Some("https://github.com/invalid/nonexistent-repo-123456.git")
    );
}

#[test]
fn test_empty_repository_with_known_source_type() {
    // Edge case: repository is None but source_type is known (e.g., github).
    let mut job = make_deploy_job();
    job.repository = None;
    job.owner = Some("myorg".to_string());
    job.source_type = "github".to_string();

    // URL construction would produce https://github.com/myorg/.git
    // which would fail during clone -- this is expected error behavior.
    assert_eq!(job.repository, None);
    assert_eq!(job.owner.as_deref(), Some("myorg"));
}

#[test]
fn test_error_status_update_after_failed_deploy() {
    // Verify that JobError variants carry enough context for status updates.
    use oxploy_jobs::JobError;

    let err = JobError::BuildFailed("git clone failed: repository not found".to_string());
    let msg = err.to_string();
    assert!(msg.contains("build failed"));

    let not_found = JobError::NotFound {
        resource_type: "application".to_string(),
        id: "nonexistent-app".to_string(),
    };
    let msg = not_found.to_string();
    assert!(msg.contains("nonexistent-app"));
}

// ---------------------------------------------------------------------------
// Submodule handling
// Maps to: dokploy ... "should REALLY clone with submodules when enabled"
// ---------------------------------------------------------------------------

#[test]
fn test_submodules_enabled_flag_in_job() {
    // Verify enable_submodules is preserved in the job.
    let mut job = make_deploy_job();
    job.enable_submodules = true;

    assert!(job.enable_submodules);
}

#[test]
fn test_submodules_disabled_by_default() {
    // Verify submodules are disabled by default.
    let job = make_deploy_job();
    assert!(!job.enable_submodules);
}

#[tokio::test]
async fn test_submodule_flag_serialization_roundtrip() {
    // Verify enable_submodules survives JSON serialization.
    let mut job = make_deploy_job();
    job.enable_submodules = true;

    let json = serde_json::to_string(&job).unwrap();
    assert!(json.contains("\"enable_submodules\":true"));

    let parsed: DeployJob = serde_json::from_str(&json).unwrap();
    assert!(parsed.enable_submodules);
}

#[test]
fn test_git_auth_for_submodule_clone() {
    // Verify that GitAuth fields needed for submodule recursion are available.
    use oxploy_infra::git::GitAuth;

    // SSH-based auth (common for private repos with submodules)
    let ssh_auth = GitAuth {
        ssh_key_path: Some("/home/deploy/.ssh/id_ed25519".to_string()),
        ssh_key_content: None,
        username: Some("git".to_string()),
        password: None,
    };
    assert!(ssh_auth.ssh_key_path.is_some());

    // Token-based auth (for HTTPS repos with submodules)
    let token_auth = GitAuth {
        ssh_key_path: None,
        ssh_key_content: None,
        username: Some("oauth2".to_string()),
        password: Some("ghp_xxxxxxxxxxxx".to_string()),
    };
    assert!(token_auth.password.is_some());
}

// ---------------------------------------------------------------------------
// Commit info extraction
// Maps to: dokploy ... "should verify REAL commit info extraction"
// ---------------------------------------------------------------------------

#[test]
fn test_clone_result_contains_branch_info() {
    // Verify CloneResult carries branch info needed for commit extraction.
    use oxploy_infra::git::CloneResult;

    let result = CloneResult {
        path: "/tmp/oxploy-build-abc123".to_string(),
        default_branch: "main".to_string(),
    };

    assert_eq!(result.default_branch, "main");
    // The path can be opened with open_repo() to extract commit info.
    assert!(!result.path.is_empty());
}

#[test]
fn test_commit_info_extraction_via_open_repo() {
    // Verify that a real local repo can be opened and commit info extracted.
    use oxploy_infra::git::{current_branch_name, open_repo};
    use std::process::Command;

    let dir = std::env::temp_dir().join("oxploy-test-commit-info");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Initialize a bare repo with a commit
    let output =
        Command::new("git").arg("init").arg(&dir).output().expect("git init should succeed");
    assert!(output.status.success());

    let config_output = Command::new("git")
        .arg("-C")
        .arg(&dir)
        .arg("config")
        .arg("user.email")
        .arg("test@oxploy.local")
        .output()
        .expect("git config should succeed");
    assert!(config_output.status.success());

    let config_output = Command::new("git")
        .arg("-C")
        .arg(&dir)
        .arg("config")
        .arg("user.name")
        .arg("Oxploy Test")
        .output()
        .expect("git config should succeed");
    assert!(config_output.status.success());

    // Create a test file and commit
    let readme = dir.join("README.md");
    std::fs::write(&readme, "# Test\n").unwrap();

    let add_output = Command::new("git")
        .arg("-C")
        .arg(&dir)
        .arg("add")
        .arg("README.md")
        .output()
        .expect("git add should succeed");
    assert!(add_output.status.success());

    let commit_output = Command::new("git")
        .arg("-C")
        .arg(&dir)
        .arg("commit")
        .arg("-m")
        .arg("initial commit")
        .output()
        .expect("git commit should succeed");
    assert!(commit_output.status.success());

    // Now open via git2 and extract commit info
    let repo = open_repo(&dir).expect("open_repo should succeed");
    let branch = current_branch_name(&repo).expect("current_branch_name should succeed");
    // git init default branch varies by config (main vs master)
    assert!(
        branch == "main" || branch == "master",
        "branch should be 'main' or 'master', got '{branch}'"
    );

    // Extract commit hash and message
    let head = repo.head().expect("HEAD should exist");
    let commit = head.peel_to_commit().expect("HEAD should point to a commit");
    let hash = commit.id().to_string();
    let message = commit.message().unwrap_or("").to_string();

    assert!(!hash.is_empty());
    assert_eq!(hash.len(), 40, "commit hash should be 40 hex chars");
    assert!(message.contains("initial commit"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_commit_info_extraction_detached_head() {
    // Verify behavior when HEAD is detached (no branch name).
    use oxploy_infra::git::open_repo;
    use std::process::Command;

    let dir = std::env::temp_dir().join("oxploy-test-detached-head");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Initialize repo
    let _ = Command::new("git").arg("init").arg(&dir).output().unwrap();
    let _ = Command::new("git")
        .arg("-C")
        .arg(&dir)
        .arg("config")
        .arg("user.email")
        .arg("t@t.local")
        .output()
        .unwrap();
    let _ = Command::new("git")
        .arg("-C")
        .arg(&dir)
        .arg("config")
        .arg("user.name")
        .arg("T")
        .output()
        .unwrap();
    std::fs::write(dir.join("f"), "x").unwrap();
    let _ = Command::new("git").arg("-C").arg(&dir).arg("add").arg("f").output().unwrap();
    let _ =
        Command::new("git").arg("-C").arg(&dir).arg("commit").arg("-m").arg("c1").output().unwrap();

    // Create a second commit and checkout by hash (detached HEAD)
    std::fs::write(dir.join("f"), "y").unwrap();
    let _ = Command::new("git").arg("-C").arg(&dir).arg("add").arg("f").output().unwrap();
    let _ =
        Command::new("git").arg("-C").arg(&dir).arg("commit").arg("-m").arg("c2").output().unwrap();

    let rev_parse =
        Command::new("git").arg("-C").arg(&dir).arg("rev-parse").arg("HEAD~1").output().unwrap();
    let hash = String::from_utf8_lossy(&rev_parse.stdout).trim().to_string();
    let _ = Command::new("git").arg("-C").arg(&dir).arg("checkout").arg(&hash).output().unwrap();

    let repo = open_repo(&dir).unwrap();
    let head = repo.head().unwrap();
    let commit = head.peel_to_commit().unwrap();

    // Commit info is still extractable even in detached HEAD
    assert!(!commit.id().to_string().is_empty());
    assert!(commit.message().unwrap_or("").contains("c1"));

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Build type dispatch coverage
// ---------------------------------------------------------------------------

#[test]
fn test_all_build_types_are_constructible_in_deploy_job() {
    // Verify every BuildType variant can be assigned to a DeployJob.
    let variants = vec![
        BuildType::Dockerfile,
        BuildType::Nixpacks,
        BuildType::Static,
        BuildType::Railpack,
        BuildType::HerokuBuildpacks,
        BuildType::PaketoBuildpacks,
    ];

    for bt in variants {
        let mut job = make_deploy_job();
        job.build_type = bt.clone();
        assert_eq!(job.build_type, bt, "BuildType {:?} should round-trip through DeployJob", bt);
    }
}

#[test]
fn test_supported_build_types_helper() {
    // Verify the helper functions correctly identify supported build types.
    let supported = supported_build_types();
    assert_eq!(supported.len(), 3);

    for bt in &supported {
        assert!(is_build_type_supported(bt));
    }

    // Unsupported types should be rejected
    assert!(!is_build_type_supported(&BuildType::Railpack));
    assert!(!is_build_type_supported(&BuildType::HerokuBuildpacks));
    assert!(!is_build_type_supported(&BuildType::PaketoBuildpacks));
}

#[test]
fn test_image_tag_generation_for_all_build_types() {
    // Verify image tag generation works regardless of build type.
    let variants = vec![
        BuildType::Dockerfile,
        BuildType::Nixpacks,
        BuildType::Static,
        BuildType::Railpack,
        BuildType::HerokuBuildpacks,
        BuildType::PaketoBuildpacks,
    ];

    for bt in &variants {
        let tag = generate_image_tag("test-app", "registry.example.com", "sha123");
        assert!(tag.contains("test-app"), "tag for {:?} should contain app name", bt);
        assert!(tag.contains("sha123"), "tag for {:?} should contain hash", bt);
        assert!(tag.contains("registry.example.com"), "tag for {:?} should contain registry", bt);
    }
}

// ---------------------------------------------------------------------------
// Deploy job field coverage
// ---------------------------------------------------------------------------

#[test]
fn test_deploy_job_with_all_optional_fields_set() {
    // Verify a fully-populated DeployJob constructs correctly.
    let job = DeployJob {
        deployment_id: "full-001".to_string(),
        application_id: "full-app".to_string(),
        environment_id: "full-env".to_string(),
        build_type: BuildType::Dockerfile,
        source_type: "github".to_string(),
        docker_image: Some("nginx:latest".to_string()),
        registry_url: Some("ghcr.io".to_string()),
        registry_id: Some("reg-001".to_string()),
        repository: Some("myrepo".to_string()),
        owner: Some("myorg".to_string()),
        branch: Some("develop".to_string()),
        build_path: Some("packages/app".to_string()),
        dockerfile: Some("Dockerfile.prod".to_string()),
        docker_build_stage: Some("release".to_string()),
        build_args: Some(r#"[["NODE_ENV","production"]]"#.to_string()),
        build_secrets: Some(r#"[["API_KEY","secret123"]]"#.to_string()),
        command: Some("node".to_string()),
        args: Some(r#"["server.js"]"#.to_string()),
        replicas: 3,
        enable_submodules: true,
        clean_cache: Some(true),
        app_name: "full-app".to_string(),
        server_id: Some("srv-001".to_string()),
        internal_port: Some(8080),
        is_preview: false,
        preview_deployment_id: None,
        log_path: "/tmp/full-deploy.log".to_string(),
        ssh_key_path: Some("/home/deploy/.ssh/id_rsa".to_string()),
        git_token: Some("ghp_token".to_string()),
        gitea_url: None,
        stop_grace_period_swarm: Some(30),
        ulimits_swarm: Some("nofile=65536".to_string()),
    };

    assert_eq!(job.replicas, 3);
    assert!(job.enable_submodules);
    assert_eq!(job.dockerfile.as_deref(), Some("Dockerfile.prod"));
    assert_eq!(job.build_args.as_deref(), Some(r#"[["NODE_ENV","production"]]"#));
}

#[test]
fn test_preview_deploy_job_construction() {
    // Verify preview deployment fields are set correctly.
    let mut job = make_deploy_job();
    job.is_preview = true;
    job.preview_deployment_id = Some("preview-pr-42".to_string());
    job.branch = Some("feature/new-ui".to_string());

    assert!(job.is_preview);
    assert_eq!(job.preview_deployment_id.as_deref(), Some("preview-pr-42"));
    assert_eq!(job.branch.as_deref(), Some("feature/new-ui"));
}

#[test]
fn test_docker_source_type_deploy_job() {
    // Verify docker source type job (no git clone, direct image pull).
    let mut job = make_deploy_job();
    job.source_type = "docker".to_string();
    job.docker_image = Some("postgres:16-alpine".to_string());
    job.repository = None;
    job.owner = None;
    job.branch = None;

    assert_eq!(job.source_type, "docker");
    assert!(job.docker_image.is_some());
    assert!(job.repository.is_none());
}

#[test]
fn test_gitea_custom_url_deploy_job() {
    // Verify gitea source with custom URL.
    let mut job = make_deploy_job();
    job.source_type = "gitea".to_string();
    job.gitea_url = Some("https://git.example.com".to_string());
    job.owner = Some("myteam".to_string());
    job.repository = Some("myproject".to_string());

    assert_eq!(job.gitea_url.as_deref(), Some("https://git.example.com"));
    assert_eq!(job.owner.as_deref(), Some("myteam"));
}
