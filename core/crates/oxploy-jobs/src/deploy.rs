//! Deployment job logic.

use crate::{JobError, JobResult};

/// Deployment configuration.
#[derive(Debug, Clone)]
pub struct DeployConfig {
    /// Application ID.
    pub app_id: String,
    /// Source type (git, docker, compose).
    pub source_type: String,
    /// Repository URL (for git source).
    pub repo_url: Option<String>,
    /// Branch (for git source).
    pub branch: Option<String>,
    /// Docker image (for docker source).
    pub image: Option<String>,
    /// Build path relative to repo root.
    pub build_path: Option<String>,
    /// Dockerfile path relative to build path.
    pub dockerfile: Option<String>,
    /// Environment variables.
    pub env_vars: Vec<(String, String)>,
}

/// Execute a deployment.
pub async fn run_deploy(config: DeployConfig) -> JobResult<String> {
    match config.source_type.as_str() {
        "git" => deploy_git(config).await,
        "docker" => deploy_docker(config).await,
        _ => Err(JobError::Other(format!(
            "unknown source type: {}",
            config.source_type
        ))),
    }
}

async fn deploy_git(config: DeployConfig) -> JobResult<String> {
    // TODO: Clone repo, build Docker image, push to local registry, create container
    Ok(format!("deployed git app {}", config.app_id))
}

async fn deploy_docker(config: DeployConfig) -> JobResult<String> {
    // TODO: Pull image, create container with env vars
    Ok(format!("deployed docker app {}", config.app_id))
}
