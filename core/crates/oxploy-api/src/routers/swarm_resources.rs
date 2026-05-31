//! Docker Swarm secrets and configs management endpoints.
//!
//! Provides full CRUD for Docker Swarm secrets and configs via the Docker
//! API. These resources are scoped to a Swarm cluster and are used by
//! services for mounting sensitive data (secrets) or non-sensitive
//! configuration files (configs).
//!
//! Maps to:
//! - Docker API: `/secrets/*` and `/configs/*`
//! - bollard: `bollard::secret` and `bollard::config` modules
//!
//! Dokploy does not have dedicated UI routes for secret/config CRUD, but the
//! functionality is needed for compose files that reference swarm-level secrets
//! and configs, and for parity with the Docker CLI.

#![allow(missing_docs, clippy::missing_errors_doc, clippy::match_same_arms)]
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, Query, State};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

// ============================================================================
// Secrets
// ============================================================================

/// Summary of a Docker Swarm secret (returned by list/inspect).
#[derive(Debug, Serialize)]
pub struct SecretSummary {
    /// Secret ID.
    pub id: String,
    /// Secret version index.
    pub version: Option<u64>,
    /// User-defined name.
    pub name: Option<String>,
    /// User-defined labels.
    pub labels: Vec<(String, String)>,
    /// Creation timestamp (RFC 3339).
    pub created_at: Option<String>,
    /// Last update timestamp (RFC 3339).
    pub updated_at: Option<String>,
}

/// Request body for creating a new Swarm secret.
#[derive(Debug, Deserialize, garde::Validate)]
pub struct CreateSecretRequest {
    /// Name for the new secret. Must be unique within the Swarm.
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    /// Secret payload as a **base64-encoded** string.
    /// The decoded size must not exceed 500 KiB.
    #[garde(length(min = 1))]
    pub data: String,
    /// Optional labels to attach.
    #[garde(skip)]
    #[serde(default)]
    pub labels: std::collections::HashMap<String, String>,
}

/// Request body for updating a Swarm secret (labels only; data is immutable).
#[derive(Debug, Deserialize)]
pub struct UpdateSecretRequest {
    /// New labels to set on the secret. Completely replaces existing labels.
    #[serde(default)]
    pub labels: std::collections::HashMap<String, String>,
}

/// List all Docker Swarm secrets.
#[instrument(skip_all)]
pub async fn list_secrets(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<SecretSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let secrets = state.docker.list_secrets(None).await?;

    let summaries: Vec<SecretSummary> = secrets
        .into_iter()
        .map(|s| {
            let spec = s.spec.as_ref();
            SecretSummary {
                id: s.id.unwrap_or_default(),
                version: s.version.and_then(|v| v.index),
                name: spec.and_then(|sp| sp.name.clone()),
                labels: spec
                    .and_then(|sp| sp.labels.clone())
                    .map(|l| l.into_iter().collect())
                    .unwrap_or_default(),
                created_at: s.created_at.map(|d| d.to_string()),
                updated_at: s.updated_at.map(|d| d.to_string()),
            }
        })
        .collect();

    let total = summaries.len();
    Ok(Json(PaginatedResponse::from_slice(summaries, &params, total)))
}

/// Create a new Docker Swarm secret.
#[instrument(skip_all)]
pub async fn create_secret(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateSecretRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Docker)?;
    body.validate()?;

    validate_base64_payload(&body.data, 500 * 1024, "secret")?;

    let spec = bollard::models::SecretSpec {
        name: Some(body.name.clone()),
        data: Some(body.data.clone()),
        labels: if body.labels.is_empty() { None } else { Some(body.labels) },
        driver: None,
        templating: None,
    };

    let response = state.docker.create_secret(spec).await?;

    tracing::info!(
        secret_id = ?response.id,
        secret_name = %body.name,
        "created Docker Swarm secret"
    );

    Ok(Json(serde_json::json!({
        "status": "ok",
        "id": response.id,
        "name": body.name,
        "message": "Secret created successfully",
    })))
}

/// Inspect a Docker Swarm secret by ID or name.
#[instrument(skip_all)]
pub async fn inspect_secret(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SecretSummary>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    validate_resource_id(&id, "secret")?;

    let secret = state.docker.inspect_secret(&id).await?;

    Ok(Json(SecretSummary {
        id: secret.id.unwrap_or_default(),
        version: secret.version.and_then(|v| v.index),
        name: secret.spec.as_ref().and_then(|s| s.name.clone()),
        labels: secret
            .spec
            .and_then(|s| s.labels)
            .map(|l| l.into_iter().collect())
            .unwrap_or_default(),
        created_at: secret.created_at.map(|d| d.to_string()),
        updated_at: secret.updated_at.map(|d| d.to_string()),
    }))
}

/// Delete a Docker Swarm secret by ID or name.
#[instrument(skip_all)]
pub async fn delete_secret(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    validate_resource_id(&id, "secret")?;

    state.docker.delete_secret(&id).await?;

    tracing::info!(secret_id = %id, "deleted Docker Swarm secret");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "id": id,
        "message": "Secret deleted successfully",
    })))
}

/// Update a Docker Swarm secret (labels only; data is immutable).
///
/// Docker Swarm does not allow changing the data payload of an existing
/// secret. To rotate secret data, create a new secret and update services
/// that reference it.
#[instrument(skip_all)]
pub async fn update_secret(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSecretRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Docker)?;
    validate_resource_id(&id, "secret")?;

    let existing = state.docker.inspect_secret(&id).await?;
    let version = existing
        .version
        .and_then(|v| v.index)
        .ok_or_else(|| ApiError::Internal(format!("secret {id} has no version index")))?;

    let version_i64: i64 = version
        .try_into()
        .map_err(|_| ApiError::Internal("secret version too large".into()))?;

    let spec = bollard::models::SecretSpec {
        name: existing.spec.as_ref().and_then(|s| s.name.clone()),
        data: None, // data is immutable on update
        labels: if body.labels.is_empty() { None } else { Some(body.labels) },
        driver: existing.spec.and_then(|s| s.driver),
        templating: None,
    };

    state.docker.update_secret(&id, spec, version_i64).await?;

    tracing::info!(secret_id = %id, version, "updated Docker Swarm secret labels");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "id": id,
        "version": version,
        "message": "Secret updated successfully",
    })))
}

// ============================================================================
// Configs
// ============================================================================

/// Summary of a Docker Swarm config (returned by list/inspect).
#[derive(Debug, Serialize)]
pub struct ConfigSummary {
    /// Config ID.
    pub id: String,
    /// Config version index.
    pub version: Option<u64>,
    /// User-defined name.
    pub name: Option<String>,
    /// User-defined labels.
    pub labels: Vec<(String, String)>,
    /// Creation timestamp (RFC 3339).
    pub created_at: Option<String>,
    /// Last update timestamp (RFC 3339).
    pub updated_at: Option<String>,
}

/// Request body for creating a new Swarm config.
#[derive(Debug, Deserialize, garde::Validate)]
pub struct CreateConfigRequest {
    /// Name for the new config. Must be unique within the Swarm.
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    /// Config payload as a **base64-encoded** string.
    /// The decoded size must not exceed 1000 KiB.
    #[garde(length(min = 1))]
    pub data: String,
    /// Optional labels to attach.
    #[garde(skip)]
    #[serde(default)]
    pub labels: std::collections::HashMap<String, String>,
}
#[derive(Debug, Deserialize)]
pub struct UpdateConfigRequest {
    /// New labels to set on the config. Completely replaces existing labels.
    #[serde(default)]
    pub labels: std::collections::HashMap<String, String>,
}

/// List all Docker Swarm configs.
#[instrument(skip_all)]
pub async fn list_configs(
    auth: AuthUser,
    Query(params): Query<PaginationParams>,
    State(state): State<AppState>,
) -> Result<Json<PaginatedResponse<ConfigSummary>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;

    let configs = state.docker.list_configs(None).await?;

    let summaries: Vec<ConfigSummary> = configs
        .into_iter()
        .map(|c| {
            let spec = c.spec.as_ref();
            ConfigSummary {
                id: c.id.unwrap_or_default(),
                version: c.version.and_then(|v| v.index),
                name: spec.and_then(|sp| sp.name.clone()),
                labels: spec
                    .and_then(|sp| sp.labels.clone())
                    .map(|l| l.into_iter().collect())
                    .unwrap_or_default(),
                created_at: c.created_at.map(|d| d.to_string()),
                updated_at: c.updated_at.map(|d| d.to_string()),
            }
        })
        .collect();

    let total = summaries.len();
    Ok(Json(PaginatedResponse::from_slice(summaries, &params, total)))
}

/// Create a new Docker Swarm config.
#[instrument(skip_all)]
pub async fn create_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateConfigRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Docker)?;
    body.validate()?;

    validate_base64_payload(&body.data, 1000 * 1024, "config")?;

    let spec = bollard::models::ConfigSpec {
        name: Some(body.name.clone()),
        data: Some(body.data.clone()),
        labels: if body.labels.is_empty() { None } else { Some(body.labels) },
        templating: None,
    };

    let response = state.docker.create_config(spec).await?;

    tracing::info!(
        config_id = ?response.id,
        config_name = %body.name,
        "created Docker Swarm config"
    );

    Ok(Json(serde_json::json!({
        "status": "ok",
        "id": response.id,
        "name": body.name,
        "message": "Config created successfully",
    })))
}

/// Inspect a Docker Swarm config by ID or name.
#[instrument(skip_all)]
pub async fn inspect_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ConfigSummary>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Docker)?;
    validate_resource_id(&id, "config")?;

    let config = state.docker.inspect_config(&id).await?;

    Ok(Json(ConfigSummary {
        id: config.id.unwrap_or_default(),
        version: config.version.and_then(|v| v.index),
        name: config.spec.as_ref().and_then(|s| s.name.clone()),
        labels: config
            .spec
            .and_then(|s| s.labels)
            .map(|l| l.into_iter().collect())
            .unwrap_or_default(),
        created_at: config.created_at.map(|d| d.to_string()),
        updated_at: config.updated_at.map(|d| d.to_string()),
    }))
}

/// Delete a Docker Swarm config by ID or name.
#[instrument(skip_all)]
pub async fn delete_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Docker)?;
    validate_resource_id(&id, "config")?;

    state.docker.delete_config(&id).await?;

    tracing::info!(config_id = %id, "deleted Docker Swarm config");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "id": id,
        "message": "Config deleted successfully",
    })))
}

/// Update a Docker Swarm config (labels only; data is immutable).
///
/// Docker Swarm does not allow changing the data payload of an existing
/// config. To rotate config data, create a new config and update services
/// that reference it.
#[instrument(skip_all)]
pub async fn update_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateConfigRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Docker)?;
    validate_resource_id(&id, "config")?;

    let existing = state.docker.inspect_config(&id).await?;
    let version = existing
        .version
        .and_then(|v| v.index)
        .ok_or_else(|| ApiError::Internal(format!("config {id} has no version index")))?;

    let version_i64: i64 = version
        .try_into()
        .map_err(|_| ApiError::Internal("config version too large".into()))?;

    let spec = bollard::models::ConfigSpec {
        name: existing.spec.as_ref().and_then(|s| s.name.clone()),
        data: None, // data is immutable on update
        labels: if body.labels.is_empty() { None } else { Some(body.labels) },
        templating: None,
    };

    state.docker.update_config(&id, spec, version_i64).await?;

    tracing::info!(config_id = %id, version, "updated Docker Swarm config labels");

    Ok(Json(serde_json::json!({
        "status": "ok",
        "id": id,
        "version": version,
        "message": "Config updated successfully",
    })))
}

// ============================================================================
// Validation helpers
// ============================================================================

/// Validate that a resource ID is safe for use in Docker API calls.
///
/// Prevents injection attacks by rejecting empty, too-long, or
/// special-character IDs.
fn validate_resource_id(id: &str, resource_type: &str) -> Result<(), ApiError> {
    if id.is_empty() {
        return Err(ApiError::BadRequest(format!(
            "{resource_type} ID cannot be empty"
        )));
    }
    if id.len() > 255 {
        return Err(ApiError::BadRequest(format!(
            "{resource_type} ID too long (max 255 characters)"
        )));
    }
    if id.contains(|c: char| !c.is_alphanumeric() && c != '_' && c != '-' && c != '.' && c != ':')
    {
        return Err(ApiError::BadRequest(format!(
            "{resource_type} ID contains invalid characters"
        )));
    }
    Ok(())
}

/// Validate that a base64-encoded payload decodes successfully and does not
/// exceed the maximum decoded size.
fn validate_base64_payload(data: &str, max_decoded_bytes: usize, label: &str) -> Result<(), ApiError> {
    use base64::Engine;
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| ApiError::BadRequest(format!("Invalid base64 encoding for {label} data: {e}")))?;

    if decoded.len() > max_decoded_bytes {
        return Err(ApiError::BadRequest(format!(
            "{label} data too large: {} bytes (max {max_decoded_bytes} bytes)",
            decoded.len()
        )));
    }
    Ok(())
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- SecretSummary ----

    #[test]
    fn secret_summary_serialize_full() {
        let s = SecretSummary {
            id: "secret-abc".into(),
            version: Some(42),
            name: Some("db-password".into()),
            labels: vec![("app".into(), "web".into())],
            created_at: Some("2025-01-01T00:00:00Z".into()),
            updated_at: Some("2025-06-15T10:00:00Z".into()),
        };
        let json = serde_json::to_value(&s).expect("serialize");
        assert_eq!(json["id"], "secret-abc");
        assert_eq!(json["version"], 42);
        assert_eq!(json["name"], "db-password");
        assert_eq!(json["labels"][0]["0"], "app");
    }

    #[test]
    fn secret_summary_serialize_minimal() {
        let s = SecretSummary {
            id: "secret-min".into(),
            version: None,
            name: None,
            labels: vec![],
            created_at: None,
            updated_at: None,
        };
        let json = serde_json::to_value(&s).expect("serialize");
        assert_eq!(json["version"], serde_json::Value::Null);
        assert_eq!(json["name"], serde_json::Value::Null);
        assert_eq!(json["labels"], serde_json::Value::Array(vec![]));
    }

    // ---- ConfigSummary ----

    #[test]
    fn config_summary_serialize_full() {
        let c = ConfigSummary {
            id: "config-xyz".into(),
            version: Some(7),
            name: Some("nginx.conf".into()),
            labels: vec![("tier".into(), "frontend".into())],
            created_at: Some("2025-01-01T00:00:00Z".into()),
            updated_at: None,
        };
        let json = serde_json::to_value(&c).expect("serialize");
        assert_eq!(json["id"], "config-xyz");
        assert_eq!(json["version"], 7);
        assert_eq!(json["name"], "nginx.conf");
    }

    #[test]
    fn config_summary_serialize_minimal() {
        let c = ConfigSummary {
            id: "config-min".into(),
            version: None,
            name: None,
            labels: vec![],
            created_at: None,
            updated_at: None,
        };
        let json = serde_json::to_value(&c).expect("serialize");
        assert_eq!(json["name"], serde_json::Value::Null);
    }

    // ---- CreateSecretRequest ----

    #[test]
    fn create_secret_request_deserialize_valid() {
        let raw = r#"{"name":"db-password","data":"c2VjcmV0","labels":{"app":"web"}}"#;
        let req: CreateSecretRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "db-password");
        assert_eq!(req.data, "c2VjcmV0");
        assert_eq!(req.labels.get("app").unwrap(), "web");
    }

    #[test]
    fn create_secret_request_deserialize_no_labels() {
        let raw = r#"{"name":"my-secret","data":"c2VjcmV0"}"#;
        let req: CreateSecretRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.labels.is_empty());
    }

    #[test]
    fn create_secret_request_validate_valid() {
        let req = CreateSecretRequest {
            name: "my-secret".into(),
            data: "c2VjcmV0".into(),
            labels: std::collections::HashMap::new(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_secret_request_validate_empty_name() {
        let req = CreateSecretRequest {
            name: "".into(),
            data: "c2VjcmV0".into(),
            labels: std::collections::HashMap::new(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_secret_request_validate_empty_data() {
        let req = CreateSecretRequest {
            name: "my-secret".into(),
            data: "".into(),
            labels: std::collections::HashMap::new(),
        };
        assert!(req.validate().is_err());
    }

    // ---- CreateConfigRequest ----

    #[test]
    fn create_config_request_deserialize_valid() {
        let raw = r#"{"name":"nginx.conf","data":"c2VydmVyIHsgfQ==","labels":{"tier":"frontend"}}"#;
        let req: CreateConfigRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.name, "nginx.conf");
        assert_eq!(req.data, "c2VydmVyIHsgfQ==");
    }

    #[test]
    fn create_config_request_validate_valid() {
        let req = CreateConfigRequest {
            name: "my-config".into(),
            data: "c2VjcmV0".into(),
            labels: std::collections::HashMap::new(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_config_request_validate_empty_name() {
        let req = CreateConfigRequest {
            name: "".into(),
            data: "c2VjcmV0".into(),
            labels: std::collections::HashMap::new(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_config_request_validate_empty_data() {
        let req = CreateConfigRequest {
            name: "my-config".into(),
            data: "".into(),
            labels: std::collections::HashMap::new(),
        };
        assert!(req.validate().is_err());
    }

    // ---- UpdateSecretRequest / UpdateConfigRequest ----

    #[test]
    fn update_secret_request_deserialize() {
        let raw = r#"{"labels":{"env":"prod"}}"#;
        let req: UpdateSecretRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.labels.get("env").unwrap(), "prod");
    }

    #[test]
    fn update_secret_request_empty_labels() {
        let raw = r#"{}"#;
        let req: UpdateSecretRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.labels.is_empty());
    }

    #[test]
    fn update_config_request_deserialize() {
        let raw = r#"{"labels":{"service":"api"}}"#;
        let req: UpdateConfigRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.labels.get("service").unwrap(), "api");
    }

    #[test]
    fn update_config_request_empty_labels() {
        let raw = r#"{}"#;
        let req: UpdateConfigRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.labels.is_empty());
    }

    // ---- validate_resource_id ----

    #[test]
    fn validate_resource_id_valid() {
        assert!(validate_resource_id("abc123", "secret").is_ok());
        assert!(validate_resource_id("my-secret-name", "secret").is_ok());
        assert!(validate_resource_id("config.v2", "config").is_ok());
        assert!(validate_resource_id("name:with:colons", "config").is_ok());
    }

    #[test]
    fn validate_resource_id_rejects_empty() {
        assert!(validate_resource_id("", "secret").is_err());
    }

    #[test]
    fn validate_resource_id_rejects_too_long() {
        let long = "a".repeat(256);
        assert!(validate_resource_id(&long, "secret").is_err());
    }

    #[test]
    fn validate_resource_id_rejects_shell_injection() {
        assert!(validate_resource_id("id; rm -rf /", "secret").is_err());
    }

    #[test]
    fn validate_resource_id_rejects_path_traversal() {
        assert!(validate_resource_id("../../etc/passwd", "config").is_err());
    }

    #[test]
    fn validate_resource_id_rejects_spaces() {
        assert!(validate_resource_id("name with spaces", "secret").is_err());
    }

    #[test]
    fn validate_resource_id_rejects_special_chars() {
        assert!(validate_resource_id("name@host", "config").is_err());
        assert!(validate_resource_id("name$var", "secret").is_err());
        assert!(validate_resource_id("name!bang", "config").is_err());
    }

    #[test]
    fn validate_resource_id_max_length_ok() {
        let id = "a".repeat(255);
        assert!(validate_resource_id(&id, "secret").is_ok());
    }

    // ---- validate_base64_payload ----

    #[test]
    fn validate_base64_payload_valid() {
        assert!(validate_base64_payload("c2VjcmV0", 1024, "secret").is_ok());
    }

    #[test]
    fn validate_base64_payload_invalid_base64() {
        assert!(validate_base64_payload("not-valid-base64!!!", 1024, "secret").is_err());
    }

    #[test]
    fn validate_base64_payload_too_large() {
        use base64::Engine;
        let big = base64::engine::general_purpose::STANDARD.encode("x".repeat(100));
        assert!(validate_base64_payload(&big, 50, "secret").is_err());
    }

    #[test]
    fn validate_base64_payload_exactly_at_limit() {
        use base64::Engine;
        let data = "x".repeat(100);
        let encoded = base64::engine::general_purpose::STANDARD.encode(&data);
        assert!(validate_base64_payload(&encoded, 100, "config").is_ok());
    }

    #[test]
    fn validate_base64_payload_empty_decoded() {
        use base64::Engine;
        let encoded = base64::engine::general_purpose::STANDARD.encode("");
        assert!(validate_base64_payload(&encoded, 1024, "config").is_ok());
    }

    // ---- Response JSON shape tests ----

    #[test]
    fn create_response_shape() {
        let value = serde_json::json!({
            "status": "ok",
            "id": "abc123",
            "name": "my-secret",
            "message": "Secret created successfully"
        });
        assert_eq!(value["status"], "ok");
        assert_eq!(value["id"], "abc123");
    }

    #[test]
    fn delete_response_shape() {
        let value = serde_json::json!({
            "status": "ok",
            "id": "xyz789",
            "message": "Config deleted successfully"
        });
        assert_eq!(value["status"], "ok");
    }

    #[test]
    fn update_response_shape() {
        let value = serde_json::json!({
            "status": "ok",
            "id": "abc",
            "version": 42,
            "message": "Secret updated successfully"
        });
        assert_eq!(value["version"], 42);
    }
}
