//! SSH key management endpoints.

#![allow(missing_docs)]

use crate::crypto;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use crate::tenancy;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SshKeyResponse {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub public_key: String,
    pub last_used_at: Option<String>,
    pub created_at: String,
}

impl From<oxploy_infra::db::entities::ssh_key::Model> for SshKeyResponse {
    fn from(m: oxploy_infra::db::entities::ssh_key::Model) -> Self {
        Self {
            id: m.ssh_key_id,
            name: m.name,
            description: m.description,
            public_key: m.public_key,
            last_used_at: m.last_used_at,
            created_at: m.created_at,
        }
    }
}

#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListSshKeysQuery {
    pub organization_id: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

impl ListSshKeysQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/ssh-keys",
    operation_id = "ssh_key_list_ssh_keys",
    tag = "ssh_key",
    params(ListSshKeysQuery),
    responses((status = OK, body = PaginatedResponse<SshKeyResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_ssh_keys(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListSshKeysQuery>,
) -> Result<Json<PaginatedResponse<SshKeyResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::SshKey)?;
    let params = query.pagination();
    let org_id = match query.organization_id {
        Some(requested) => Some(tenancy::target_org(&auth, &state.db, Some(&requested)).await?),
        None => auth.organization_id(),
    };
    if let Some(org_id) = org_id {
        let keys =
            oxploy_infra::db::services::infra::find_ssh_keys_by_organization(&state.db, &org_id)
                .await?;
        let items: Vec<SshKeyResponse> = keys.into_iter().map(SshKeyResponse::from).collect();
        let total = items.len();
        Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
    } else {
        let result = oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::ssh_key::Entity,
        >(&state.db, params.page as u64, params.limit())
        .await?;
        let items: Vec<SshKeyResponse> =
            result.data.into_iter().map(SshKeyResponse::from).collect();
        Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
    }
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/ssh-keys/{id}",
    operation_id = "ssh_key_get_ssh_key",
    tag = "ssh_key",
    params(("id" = String, Path)),
    responses((status = OK, body = SshKeyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_ssh_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SshKeyResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::SshKey)?;
    let key = oxploy_infra::db::services::infra::find_ssh_key_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("ssh_key {id} not found")))?;
    Ok(Json(SshKeyResponse::from(key)))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/ssh-keys/{id}",
    operation_id = "ssh_key_delete_ssh_key",
    tag = "ssh_key",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_ssh_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::SshKey)?;
    let res = oxploy_infra::db::services::infra::delete_ssh_key(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("ssh key {id} not found")));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateSshKeyRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    #[garde(length(min = 1))]
    pub private_key: String,
    #[garde(skip)]
    pub public_key: Option<String>,
    #[garde(skip)]
    pub organization_id: Option<String>,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/ssh-keys",
    operation_id = "ssh_key_create_ssh_key",
    tag = "ssh_key",
    request_body = CreateSshKeyRequest,
    responses((status = OK, body = SshKeyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_ssh_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateSshKeyRequest>,
) -> Result<Json<SshKeyResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::SshKey)?;
    body.validate()?;
    let derived_public_key = oxploy_infra::ssh::SshClient::validate_private_key(&body.private_key)
        .map_err(|e| ApiError::BadRequest(format!("invalid SSH private key: {e}")))?;
    let public_key = body
        .public_key
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty())
        .unwrap_or(derived_public_key);
    let org_id = tenancy::target_org(&auth, &state.db, body.organization_id.as_deref()).await?;
    let enc_private_key = crypto::encrypt_value(state.encryption_key.as_deref(), &body.private_key)
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let key = oxploy_infra::db::services::infra::create_ssh_key(
        &state.db,
        body.name,
        enc_private_key,
        public_key,
        org_id,
    )
    .await?;
    Ok(Json(SshKeyResponse::from(key)))
}

/// Request body for generating an SSH keypair server-side.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct GenerateSshKeyRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: String,
    #[garde(length(max = 500))]
    pub description: Option<String>,
    #[garde(skip)]
    pub organization_id: Option<String>,
}

/// Generate an ed25519 SSH keypair via `ssh-keygen` (proxy-domains task 10).
///
/// The private key is encrypted (AES-256-GCM) before storage and never
/// appears in responses; the public key is returned. `ssh-keygen` is invoked
/// with `Command::arg` only — no shell.
#[instrument(skip_all, fields(key_name = %body.name))]
#[utoipa::path(
    post,
    path = "/ssh-keys/generate",
    operation_id = "ssh_key_generate_ssh_key",
    tag = "ssh_key",
    request_body = GenerateSshKeyRequest,
    responses((status = OK, body = SshKeyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn generate_ssh_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GenerateSshKeyRequest>,
) -> Result<Json<SshKeyResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::SshKey)?;
    body.validate()?;
    let org_id = tenancy::target_org(&auth, &state.db, body.organization_id.as_deref()).await?;

    let dir = tempfile::tempdir().map_err(|e| ApiError::Internal(format!("tempdir: {e}")))?;
    let key_path = dir.path().join("id_ed25519");

    let output = tokio::process::Command::new("ssh-keygen")
        .arg("-t")
        .arg("ed25519")
        .arg("-f")
        .arg(&key_path)
        .arg("-N")
        .arg("")
        .arg("-q")
        .output()
        .await
        .map_err(|e| ApiError::Internal(format!("ssh-keygen failed to start: {e}")))?;
    if !output.status.success() {
        return Err(ApiError::Internal("ssh-keygen failed".into()));
    }

    let private_key = std::fs::read_to_string(&key_path)
        .map_err(|e| ApiError::Internal(format!("failed to read generated key: {e}")))?;
    let public_key = std::fs::read_to_string(dir.path().join("id_ed25519.pub"))
        .map_err(|e| ApiError::Internal(format!("failed to read generated public key: {e}")))?;

    let enc_private_key = crypto::encrypt_value(state.encryption_key.as_deref(), &private_key)
        .map_err(|e| ApiError::Internal(e.to_string()))?;

    let key = oxploy_infra::db::services::infra::create_ssh_key(
        &state.db,
        body.name,
        enc_private_key,
        public_key.trim().to_owned(),
        org_id,
    )
    .await?;

    // Persist description when provided.
    if let Some(description) = body.description.filter(|d| !d.is_empty()) {
        use sea_orm::ActiveModelTrait as _;
        let mut active: oxploy_infra::db::entities::ssh_key::ActiveModel = key.clone().into();
        active.description = sea_orm::Set(Some(description));
        let updated = active.update(&state.db).await?;
        return Ok(Json(SshKeyResponse::from(updated)));
    }
    Ok(Json(SshKeyResponse::from(key)))
}

/// Request body for updating an SSH key entry.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateSshKeyRequest {
    #[garde(length(min = 1, max = 100))]
    pub name: Option<String>,
    #[garde(length(max = 500))]
    pub description: Option<String>,
}

/// Update an SSH key's name/description by ID.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/ssh-keys/{id}",
    operation_id = "ssh_key_update_ssh_key",
    tag = "ssh_key",
    params(("id" = String, Path)),
    request_body = UpdateSshKeyRequest,
    responses((status = OK, body = SshKeyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_ssh_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateSshKeyRequest>,
) -> Result<Json<SshKeyResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::SshKey)?;
    body.validate()?;
    let existing = oxploy_infra::db::services::infra::find_ssh_key_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("ssh_key {id} not found")))?;

    use sea_orm::ActiveModelTrait as _;
    let mut active: oxploy_infra::db::entities::ssh_key::ActiveModel = existing.into();
    if let Some(name) = body.name {
        active.name = sea_orm::Set(name);
    }
    if let Some(description) = body.description {
        active.description = sea_orm::Set(crate::routers::proxy_sync::non_empty(description));
    }
    let updated = active.update(&state.db).await?;
    Ok(Json(SshKeyResponse::from(updated)))
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- SshKeyResponse (Serialize) ----

    #[test]
    fn test_ssh_key_response_serialize_full() {
        let resp = SshKeyResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            name: "deploy-key".into(),
            description: Some("Production deploy key".into()),
            public_key: "ssh-ed25519 AAAAC3N... user@host".into(),
            last_used_at: Some("2025-06-15T10:00:00Z".into()),
            created_at: "2025-06-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize SshKeyResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["name"], "deploy-key");
        assert_eq!(json["description"], "Production deploy key");
        assert!(json["public_key"].as_str().unwrap().starts_with("ssh-ed25519"));
        assert_eq!(json["last_used_at"], "2025-06-15T10:00:00Z");
        assert_eq!(json["created_at"], "2025-06-01T00:00:00Z");
    }

    #[test]
    fn test_ssh_key_response_serialize_optional_none() {
        let resp = SshKeyResponse {
            id: "01J0000000000000000000001".into(),
            name: "key".into(),
            description: None,
            public_key: "ssh-rsa AAAAB3... user".into(),
            last_used_at: None,
            created_at: "2025-01-01T00:00:00Z".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["description"], serde_json::Value::Null);
        assert_eq!(json["last_used_at"], serde_json::Value::Null);
    }

    // ---- ListSshKeysQuery (Deserialize) ----

    #[test]
    fn test_list_ssh_keys_query_deserialize_empty() {
        let raw = r#"{}"#;
        let req: ListSshKeysQuery = serde_json::from_str(raw).expect("deserialize empty query");
        assert!(req.organization_id.is_none());
        assert!(req.page.is_none());
        assert!(req.per_page.is_none());
    }

    #[test]
    fn test_list_ssh_keys_query_deserialize_with_filters() {
        let raw = r#"{"organization_id":"org-1","page":3,"per_page":20}"#;
        let req: ListSshKeysQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.organization_id.as_deref(), Some("org-1"));
        assert_eq!(req.page, Some(3));
        assert_eq!(req.per_page, Some(20));
    }

    #[test]
    fn test_list_ssh_keys_query_pagination_defaults() {
        let req = ListSshKeysQuery { organization_id: None, page: None, per_page: None };
        let params = req.pagination();
        assert_eq!(params.page, 1);
        assert_eq!(params.per_page, 50);

        let req2 = ListSshKeysQuery { organization_id: None, page: Some(0), per_page: Some(500) };
        let params2 = req2.pagination();
        assert_eq!(params2.page, 1);
        assert_eq!(params2.per_page, 200);
    }

    // ---- CreateSshKeyRequest (Deserialize) ----

    #[test]
    fn test_create_ssh_key_request_deserialize_minimal() {
        let raw = r#"{"name":"my-key","private_key":"-----BEGIN OPENSSH PRIVATE KEY-----\n...","public_key":"ssh-ed25519 AAAAC3... user@host"}"#;
        let req: CreateSshKeyRequest = serde_json::from_str(raw).expect("deserialize minimal");
        assert_eq!(req.name, "my-key");
        assert_eq!(req.public_key.as_deref(), Some("ssh-ed25519 AAAAC3... user@host"));
        assert!(req.description.is_none());
        assert!(req.organization_id.is_none());
    }

    #[test]
    fn test_create_ssh_key_request_deserialize_full() {
        let raw = r#"{
            "name":"my-key",
            "description":"A deploy key for staging",
            "private_key":"-----BEGIN OPENSSH PRIVATE KEY-----\n...",
            "public_key":"ssh-rsa AAAAB3NzaC1yc2E... user@host",
            "organization_id":"org-abc"
        }"#;
        let req: CreateSshKeyRequest = serde_json::from_str(raw).expect("deserialize full");
        assert_eq!(req.name, "my-key");
        assert_eq!(req.description.as_deref(), Some("A deploy key for staging"));
        assert_eq!(req.public_key.as_deref(), Some("ssh-rsa AAAAB3NzaC1yc2E... user@host"));
        assert_eq!(req.organization_id.as_deref(), Some("org-abc"));
    }

    #[test]
    fn test_create_ssh_key_request_deserialize_null_optionals() {
        let raw = r#"{"name":"key","private_key":"-----BEGIN OPENSSH PRIVATE KEY-----\n...","public_key":"ssh-ed25519 AAAA... u@h","description":null,"organization_id":null}"#;
        let req: CreateSshKeyRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.description.is_none());
        assert!(req.organization_id.is_none());
    }

    #[test]
    fn test_create_ssh_key_request_deserialize_empty_string_name_fails_validation() {
        let raw = r#"{"name":"","private_key":"-----BEGIN OPENSSH PRIVATE KEY-----\n...","public_key":"ssh-ed25519 AAAA... u@h"}"#;
        let req: CreateSshKeyRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.validate().is_err());
    }
}
