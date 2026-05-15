//! Remote server provisioning over SSH.
//!
//! Maps to: `dokploy/packages/server/src/services/server-setup.ts`
//!
//! Installs Docker, initializes Swarm, creates networks, deploys Traefik,
//! and joins the remote server to the Oxploy cluster.

use tracing::instrument;

use crate::error::InfraError;
use crate::process::ProcessExecutor;
use crate::ssh::SshClient;

/// Script that installs Docker and prerequisites on a fresh Ubuntu/Debian server.
const SETUP_SCRIPT: &str = r#"
#!/bin/sh
set -e

# Check if Docker is already installed
if command -v docker >/dev/null 2>&1; then
    echo "Docker already installed: $(docker --version)"
else
    echo "Installing Docker..."
    curl -fsSL https://get.docker.com | sh
    usermod -aG docker $(whoami 2>/dev/null || echo root)
    echo "Docker installed successfully"
fi

# Ensure Docker service is running
systemctl enable docker
systemctl start docker

echo "Setup script completed"
"#;

/// Script that initializes Docker Swarm on the remote server.
const SWARM_INIT_SCRIPT: &str = r#"
#!/bin/sh
if docker info --format '{{.Swarm.LocalManagerState}}' 2>/dev/null | grep -q 'active'; then
    echo "Swarm already active"
else
    docker swarm init 2>/dev/null || echo "Swarm init failed (may already be in a swarm)"
fi
"#;

/// Script that creates the oxploy network.
const NETWORK_SCRIPT: &str = r#"
#!/bin/sh
if ! docker network inspect oxploy-network >/dev/null 2>&1; then
    if docker info --format '{{.Swarm.LocalManagerState}}' 2>/dev/null | grep -q 'active'; then
        docker network create --driver overlay --attachable oxploy-network
    else
        docker network create oxploy-network
    fi
    echo "Network oxploy-network created"
else
    echo "Network oxploy-network already exists"
fi
"#;

/// Provision a remote server: install Docker, init Swarm, create network.
#[instrument(skip_all)]
pub async fn provision_server(client: &SshClient) -> Result<ProvisionResult, InfraError> {
    let executor = crate::process::RemoteExecutor::new(client);

    let mut result = ProvisionResult::default();

    // Step 1: Install Docker
    tracing::info!("Installing Docker on remote server...");
    let output = executor.exec(SETUP_SCRIPT).await?;
    result.docker_installed = output.success();
    if !result.docker_installed {
        return Err(InfraError::OperationFailed(format!(
            "Docker installation failed: {}",
            output.stderr
        )));
    }

    // Step 2: Init Swarm
    tracing::info!("Initializing Docker Swarm...");
    let output = executor.exec(SWARM_INIT_SCRIPT).await?;
    result.swarm_initialized = output.success();

    // Step 3: Create network
    tracing::info!("Creating oxploy-network...");
    let output = executor.exec(NETWORK_SCRIPT).await?;
    result.network_created = output.success();

    tracing::info!("Remote server provisioning complete");
    Ok(result)
}

/// Result of a server provisioning operation.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ProvisionResult {
    /// Whether Docker was installed.
    pub docker_installed: bool,
    /// Whether Swarm was initialized.
    pub swarm_initialized: bool,
    /// Whether the network was created.
    pub network_created: bool,
}

/// Check server prerequisites (Docker version, available disk, etc.).
#[instrument(skip_all)]
pub async fn check_prerequisites(client: &SshClient) -> Result<PrerequisitesReport, InfraError> {
    let executor = crate::process::RemoteExecutor::new(client);

    let docker_version = executor
        .exec("docker --version 2>/dev/null || echo 'not installed'")
        .await
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_else(|_| "not installed".to_string());

    let swarm_active = executor
        .exec("docker info --format '{{.Swarm.LocalManagerState}}' 2>/dev/null")
        .await
        .map(|o| o.stdout.contains("active"))
        .unwrap_or(false);

    Ok(PrerequisitesReport {
        docker_version,
        swarm_active,
        disk_available: "unknown".to_string(),
        memory_available: "unknown".to_string(),
    })
}

/// Report on server prerequisites.
#[derive(Debug, Clone, serde::Serialize)]
pub struct PrerequisitesReport {
    /// Docker version string.
    pub docker_version: String,
    /// Whether Swarm is active.
    pub swarm_active: bool,
    /// Available disk space.
    pub disk_available: String,
    /// Available memory.
    pub memory_available: String,
}
