//! Docker Swarm secret and config management.
//!
//! Provides CRUD operations for Docker Swarm secrets and configs, which are
//! used to store sensitive data and configuration files that are injected
//! into Swarm services at runtime.
//!
//! Maps to:
//! - `dokploy/apps/dokploy/server/api/routers/swarm.ts` — service listing and stats
//! - Docker CLI: `docker secret create/inspect/ls/rm`, `docker config create/inspect/ls/rm`

#![allow(
    clippy::missing_errors_doc,
    clippy::redundant_closure,
    clippy::result_large_err,
    clippy::needless_pass_by_value
)]

use std::collections::HashMap;
use tracing::instrument;

use crate::error::InfraError;
use crate::docker::DockerClient;

impl DockerClient {
    // ---------------------------------------------------------------------------
    // Swarm secrets
    // ---------------------------------------------------------------------------

    /// List Docker Swarm secrets.
    ///
    /// Returns all secrets visible to the current Swarm node. Optional label
    /// filters can narrow the results.
    ///
    /// Maps to: `docker secret ls`
    #[instrument(skip(self))]
    pub async fn list_secrets(
        &self,
        filters: Option<HashMap<String, Vec<String>>>,
    ) -> Result<Vec<bollard::models::Secret>, InfraError> {
        use bollard::query_parameters::ListSecretsOptionsBuilder;
        let mut builder = ListSecretsOptionsBuilder::default();
        if let Some(f) = filters {
            builder = builder.filters(&f);
        }
        let options = builder.build();
        self.raw().list_secrets(Some(options)).await.map_err(InfraError::Docker)
    }

    /// Create a new Docker Swarm secret.
    ///
    /// The `data` field in the spec must be **base64-encoded** (the Docker API
    /// expects it raw; bollard does not encode it for you). The maximum payload
    /// is 500 KiB before encoding.
    ///
    /// Maps to: `docker secret create`
    #[instrument(skip(self))]
    pub async fn create_secret(
        &self,
        spec: bollard::models::SecretSpec,
    ) -> Result<bollard::models::IdResponse, InfraError> {
        self.raw().create_secret(spec).await.map_err(InfraError::Docker)
    }

    /// Inspect a Docker Swarm secret by ID or name.
    ///
    /// Maps to: `docker secret inspect <id>`
    #[instrument(skip(self))]
    pub async fn inspect_secret(
        &self,
        id: &str,
    ) -> Result<bollard::models::Secret, InfraError> {
        self.raw().inspect_secret(id).await.map_err(InfraError::Docker)
    }

    /// Delete a Docker Swarm secret by ID or name.
    ///
    /// Fails if the secret is in use by one or more services.
    ///
    /// Maps to: `docker secret rm <id>`
    #[instrument(skip(self))]
    pub async fn delete_secret(&self, id: &str) -> Result<(), InfraError> {
        self.raw().delete_secret(id).await.map_err(InfraError::Docker)
    }

    /// Update a Docker Swarm secret (labels only; data is immutable).
    ///
    /// The `version` must match the current secret version index (obtained via
    /// [`Self::inspect_secret`]). Docker does **not** allow changing the data
    /// payload of an existing secret; to rotate data, create a new secret and
    /// update the services that reference it.
    ///
    /// Maps to: `docker secret update <id>`
    #[instrument(skip(self))]
    pub async fn update_secret(
        &self,
        id: &str,
        spec: bollard::models::SecretSpec,
        version: i64,
    ) -> Result<(), InfraError> {
        use bollard::query_parameters::UpdateSecretOptionsBuilder;
        let options = UpdateSecretOptionsBuilder::default().version(version).build();
        self.raw().update_secret(id, spec, options).await.map_err(InfraError::Docker)
    }

    // ---------------------------------------------------------------------------
    // Swarm configs
    // ---------------------------------------------------------------------------

    /// List Docker Swarm configs.
    ///
    /// Returns all configs visible to the current Swarm node. Optional label
    /// filters can narrow the results.
    ///
    /// Maps to: `docker config ls`
    #[instrument(skip(self))]
    pub async fn list_configs(
        &self,
        filters: Option<HashMap<String, Vec<String>>>,
    ) -> Result<Vec<bollard::models::Config>, InfraError> {
        use bollard::query_parameters::ListConfigsOptionsBuilder;
        let mut builder = ListConfigsOptionsBuilder::default();
        if let Some(f) = filters {
            builder = builder.filters(&f);
        }
        let options = builder.build();
        self.raw().list_configs(Some(options)).await.map_err(InfraError::Docker)
    }

    /// Create a new Docker Swarm config.
    ///
    /// The `data` field in the spec must be **base64-encoded** (the Docker API
    /// expects it raw; bollard does not encode it for you). The maximum payload
    /// is 1000 KiB before encoding.
    ///
    /// Maps to: `docker config create`
    #[instrument(skip(self))]
    pub async fn create_config(
        &self,
        spec: bollard::models::ConfigSpec,
    ) -> Result<bollard::models::IdResponse, InfraError> {
        self.raw().create_config(spec).await.map_err(InfraError::Docker)
    }

    /// Inspect a Docker Swarm config by ID or name.
    ///
    /// Maps to: `docker config inspect <id>`
    #[instrument(skip(self))]
    pub async fn inspect_config(
        &self,
        id: &str,
    ) -> Result<bollard::models::Config, InfraError> {
        self.raw().inspect_config(id).await.map_err(InfraError::Docker)
    }

    /// Delete a Docker Swarm config by ID or name.
    ///
    /// Fails if the config is in use by one or more services.
    ///
    /// Maps to: `docker config rm <id>`
    #[instrument(skip(self))]
    pub async fn delete_config(&self, id: &str) -> Result<(), InfraError> {
        self.raw().delete_config(id).await.map_err(InfraError::Docker)
    }

    /// Update a Docker Swarm config (labels only; data is immutable).
    ///
    /// The `version` must match the current config version index (obtained via
    /// [`Self::inspect_config`]). Docker does **not** allow changing the data
    /// payload of an existing config; to rotate data, create a new config and
    /// update the services that reference it.
    ///
    /// Maps to: `docker config update <id>`
    #[instrument(skip(self))]
    pub async fn update_config(
        &self,
        id: &str,
        spec: bollard::models::ConfigSpec,
        version: i64,
    ) -> Result<(), InfraError> {
        use bollard::query_parameters::UpdateConfigOptionsBuilder;
        let options = UpdateConfigOptionsBuilder::default().version(version).build();
        self.raw().update_config(id, spec, options).await.map_err(InfraError::Docker)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- SecretSpec construction tests ----

    #[test]
    fn secret_spec_minimal() {
        let spec = bollard::models::SecretSpec {
            name: Some("my-secret".to_string()),
            data: Some(base64_encode("secret-value")),
            labels: None,
            driver: None,
            templating: None,
        };
        assert_eq!(spec.name.as_deref(), Some("my-secret"));
        assert!(spec.data.is_some());
    }

    #[test]
    fn secret_spec_with_labels() {
        let mut labels = HashMap::new();
        labels.insert("app".to_string(), "web".to_string());

        let spec = bollard::models::SecretSpec {
            name: Some("labeled-secret".to_string()),
            data: Some(base64_encode("data")),
            labels: Some(labels),
            driver: None,
            templating: None,
        };
        assert_eq!(spec.labels.as_ref().unwrap().len(), 1);
        assert_eq!(spec.labels.as_ref().unwrap().get("app").unwrap(), "web");
    }

    // ---- ConfigSpec construction tests ----

    #[test]
    fn config_spec_minimal() {
        let spec = bollard::models::ConfigSpec {
            name: Some("my-config".to_string()),
            data: Some(base64_encode("config-data")),
            labels: None,
            templating: None,
        };
        assert_eq!(spec.name.as_deref(), Some("my-config"));
        assert!(spec.data.is_some());
    }

    #[test]
    fn config_spec_with_labels() {
        let mut labels = HashMap::new();
        labels.insert("environment".to_string(), "production".to_string());

        let spec = bollard::models::ConfigSpec {
            name: Some("prod-config".to_string()),
            data: Some(base64_encode("production-config")),
            labels: Some(labels),
            templating: None,
        };
        assert_eq!(spec.labels.as_ref().unwrap().len(), 1);
    }

    // ---- IdResponse test ----

    #[test]
    fn id_response_construction() {
        let resp = bollard::models::IdResponse {
            id: Some("secret-abc123".to_string()),
        };
        assert_eq!(resp.id.as_deref(), Some("secret-abc123"));
    }

    fn base64_encode(input: &str) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(input.as_bytes())
    }
}
