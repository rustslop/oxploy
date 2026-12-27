//! Certificate management endpoints.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::routers::proxy_sync;
use crate::state::AppState;
use crate::tenancy;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::{ActiveModelTrait, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CertificateResponse {
    pub id: String,
    pub name: String,
    pub certificate_path: String,
    pub auto_renew: Option<bool>,
    pub organization_id: String,
    pub server_id: Option<String>,
}

impl From<oxploy_infra::db::entities::certificate::Model> for CertificateResponse {
    fn from(m: oxploy_infra::db::entities::certificate::Model) -> Self {
        Self {
            id: m.certificate_id,
            name: m.name,
            certificate_path: m.certificate_path,
            auto_renew: m.auto_renew,
            organization_id: m.organization_id,
            server_id: m.server_id,
        }
    }
}

#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListCertificatesQuery {
    pub organization_id: Option<String>,
    pub page: Option<usize>,
    pub per_page: Option<usize>,
}

impl ListCertificatesQuery {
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
    path = "/certificates",
    operation_id = "certificate_list_certificates",
    tag = "certificate",
    params(ListCertificatesQuery),
    responses((status = OK, body = PaginatedResponse<CertificateResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_certificates(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListCertificatesQuery>,
) -> Result<Json<PaginatedResponse<CertificateResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Certificate)?;
    let params = query.pagination();
    let org_id = match query.organization_id {
        Some(requested) => Some(tenancy::target_org(&auth, &state.db, Some(&requested)).await?),
        None => auth.organization_id(),
    };
    if let Some(org_id) = org_id {
        let certs = oxploy_infra::db::services::infra::find_certificates_by_organization(
            &state.db, &org_id,
        )
        .await?;
        let items: Vec<CertificateResponse> =
            certs.into_iter().map(CertificateResponse::from).collect();
        let total = items.len();
        Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
    } else {
        let result = oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::certificate::Entity,
        >(&state.db, params.page as u64, params.limit())
        .await?;
        let items: Vec<CertificateResponse> =
            result.data.into_iter().map(CertificateResponse::from).collect();
        Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
    }
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/certificates/{id}",
    operation_id = "certificate_get_certificate",
    tag = "certificate",
    params(("id" = String, Path)),
    responses((status = OK, body = CertificateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_certificate(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CertificateResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Certificate)?;
    let cert = oxploy_infra::db::services::infra::find_certificate_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("certificate {id} not found")))?;
    Ok(Json(CertificateResponse::from(cert)))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/certificates/{id}",
    operation_id = "certificate_delete_certificate",
    tag = "certificate",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_certificate(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Certificate)?;
    let cert = oxploy_infra::db::services::infra::find_certificate_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("certificate {id} not found")))?;
    // A domain that names the certificate is served with its files (PRX-023),
    // and so are the auth service of a server that names it (PRX-027) and the
    // panel of these settings (DOM-021): gone, they would leave the proxy
    // pointing at nothing.
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let named_by = oxploy_infra::db::entities::domain::Entity::find()
        .filter(oxploy_infra::db::entities::domain::Column::CertificateId.eq(&id))
        .all(&state.db)
        .await?
        .into_iter()
        .map(|domain| domain.host)
        .collect::<Vec<_>>();
    let auth_of = oxploy_infra::db::entities::forward_auth_settings::Entity::find()
        .filter(oxploy_infra::db::entities::forward_auth_settings::Column::CertificateId.eq(&id))
        .all(&state.db)
        .await?
        .into_iter()
        .map(|settings| settings.auth_domain)
        .collect::<Vec<_>>();
    let panel_of = oxploy_infra::db::entities::web_server_settings::Entity::find()
        .filter(oxploy_infra::db::entities::web_server_settings::Column::CertificateId.eq(&id))
        .all(&state.db)
        .await?
        .into_iter()
        .map(|settings| settings.host)
        .collect::<Vec<_>>();
    if !named_by.is_empty() || !auth_of.is_empty() || !panel_of.is_empty() {
        let mut namers = Vec::new();
        if !named_by.is_empty() {
            namers.push(format!("the domain(s) {}", named_by.join(", ")));
        }
        if !auth_of.is_empty() {
            namers.push(format!("the auth service(s) of {}", auth_of.join(", ")));
        }
        if !panel_of.is_empty() {
            let hosts =
                panel_of.iter().flatten().map(String::as_str).collect::<Vec<_>>().join(", ");
            namers.push(if hosts.is_empty() {
                "the panel".to_owned()
            } else {
                format!("the panel at {hosts}")
            });
        }
        return Err(ApiError::Conflict(format!(
            "certificate {} is named by {}: point them at another certificate first",
            cert.name,
            namers.join(" and ")
        )));
    }
    let res = oxploy_infra::db::services::infra::delete_certificate(&state.db, &id).await?;
    if res.rows_affected == 0 {
        return Err(ApiError::NotFound(format!("certificate {id} not found")));
    }
    proxy_sync::remove_certificate_files(
        &state.db,
        cert.server_id.as_deref(),
        &id,
        &state.config.data_dir,
    )
    .await;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Request body for uploading a custom certificate.
///
/// The PEM private key is written to disk (0600) and stored encrypted at
/// rest; it is never included in any response or log line.
// J-51 (run 6): `private_key` previously accepted the camelCase alias
// `privateKey` — the only camelCase request field on the wire. Renamed to
// plain snake_case (BE + the admin call site in the same commit) to match
// every sibling field (`certificate_chain`, `organization_id`).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UploadCertificateRequest {
    pub name: String,
    /// PEM certificate chain (`-----BEGIN CERTIFICATE-----`).
    pub certificate_chain: String,
    /// PEM private key (`-----BEGIN ... PRIVATE KEY-----`).
    pub private_key: String,
    pub organization_id: String,
    /// Optional server scope (remote servers are not yet wired for
    /// file materialization — the local proxy files are always written).
    pub server_id: Option<String>,
}

/// Upload a custom certificate: writes chain.crt/privkey.key plus a
/// certificate.yml dynamic config and registers the DB row
/// (proxy-domains task 4).
#[instrument(skip_all, fields(cert_name = %body.name))]
#[utoipa::path(
    post,
    path = "/certificates",
    operation_id = "certificate_upload_certificate",
    tag = "certificate",
    request_body = UploadCertificateRequest,
    responses((status = OK, body = CertificateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn upload_certificate(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UploadCertificateRequest>,
) -> Result<Json<CertificateResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Certificate)?;
    if body.name.trim().is_empty() {
        return Err(ApiError::BadRequest("name is required".into()));
    }

    let organization_id =
        tenancy::target_org(&auth, &state.db, Some(&body.organization_id)).await?;
    if let Some(server_id) = tenancy::named_server(body.server_id.as_deref()) {
        tenancy::require_server(&auth, &state.db, server_id).await?;
    }

    let cert_id = ulid::Ulid::new().to_string();
    let dir = proxy_sync::write_certificate_files(
        &state.db,
        body.server_id.as_deref(),
        &cert_id,
        &body.certificate_chain,
        &body.private_key,
        &state.config.data_dir,
    )
    .await?;

    let encrypted_key =
        crate::crypto::encrypt_value(state.encryption_key.as_deref(), &body.private_key)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    let encrypted_chain =
        crate::crypto::encrypt_value(state.encryption_key.as_deref(), &body.certificate_chain)
            .map_err(|e| ApiError::Internal(e.to_string()))?;

    // Insert directly with the pre-generated id so the DB row id matches
    // the on-disk certificate directory. (The previous pattern inserted and
    // then re-keyed the primary key via `update` — SeaORM's update matches
    // on the ActiveModel's PK value, i.e. the NEW id, found 0 rows and
    // failed with RecordNotFound; this path had never run before the
    // /etc/oxploy mkdir blockage was fixed.)
    let created = oxploy_infra::db::services::infra::create_certificate(
        &state.db,
        cert_id,
        body.name.trim().to_owned(),
        encrypted_chain,
        encrypted_key,
        dir.display().to_string(),
        organization_id,
        body.server_id,
    )
    .await?;

    Ok(Json(CertificateResponse::from(created)))
}

/// Request body for replacing a certificate, or renaming it (DOM-005).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateCertificateRequest {
    /// New name.
    pub name: Option<String>,
    /// Replacement PEM certificate chain. It goes together with
    /// `private_key`: one without the other is refused.
    pub certificate_chain: Option<String>,
    /// Replacement PEM private key, stored encrypted at rest and never
    /// included in any answer or log line.
    pub private_key: Option<String>,
    pub auto_renew: Option<bool>,
}

/// `PATCH /certificates/{id}`: replace a certificate, or change its name or
/// `auto_renew` (DOM-005).
///
/// A new chain and key replace the files of the certificate on its server and
/// the dynamic config file that registers them. That file is the certificate's
/// live proxy config: Traefik watches the directory, so it reads the files
/// again and serves the new certificate. A server that routes through Caddy
/// gets the files too, but does not serve an uploaded certificate until a
/// domain can name one (PRX-023).
///
/// The files are written before the row. When the row cannot be updated, the
/// previous files are put back, and a restore that fails is logged with the
/// certificate's id.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/certificates/{id}",
    operation_id = "certificate_update_certificate",
    tag = "certificate",
    params(("id" = String, Path)),
    request_body = UpdateCertificateRequest,
    responses((status = OK, body = CertificateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_certificate(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateCertificateRequest>,
) -> Result<Json<CertificateResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Certificate)?;
    let existing = oxploy_infra::db::services::infra::find_certificate_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("certificate {id} not found")))?;

    let name = match &body.name {
        Some(name) if name.trim().is_empty() => {
            return Err(ApiError::BadRequest("name cannot be empty".into()));
        }
        Some(name) => Some(name.trim().to_owned()),
        None => None,
    };
    let replaced = match (&body.certificate_chain, &body.private_key) {
        (Some(chain), Some(key)) => Some((chain.as_str(), key.as_str())),
        (None, None) => None,
        _ => {
            return Err(ApiError::BadRequest(
                "certificate_chain and private_key are replaced together".into(),
            ));
        }
    };
    let encrypted = match replaced {
        Some((chain, key)) => {
            proxy_sync::validate_certificate_pem(chain, key)?;
            Some((
                crate::crypto::encrypt_value(state.encryption_key.as_deref(), chain)
                    .map_err(|e| ApiError::Internal(e.to_string()))?,
                crate::crypto::encrypt_value(state.encryption_key.as_deref(), key)
                    .map_err(|e| ApiError::Internal(e.to_string()))?,
            ))
        }
        None => None,
    };

    if let Some((chain, key)) = replaced {
        proxy_sync::write_certificate_files(
            &state.db,
            existing.server_id.as_deref(),
            &id,
            chain,
            key,
            &state.config.data_dir,
        )
        .await?;
    }

    let mut active: oxploy_infra::db::entities::certificate::ActiveModel = existing.clone().into();
    if let Some(name) = name {
        active.name = Set(name);
    }
    if let Some((chain, key)) = encrypted {
        active.certificate_data = Set(chain);
        active.private_key = Set(key);
    }
    if let Some(auto_renew) = body.auto_renew {
        active.auto_renew = Set(Some(auto_renew));
    }
    let updated = match active.update(&state.db).await {
        Ok(updated) => updated,
        Err(e) => {
            if replaced.is_some() {
                restore_certificate_files(&state, &existing).await;
            }
            return Err(e.into());
        }
    };

    // A replaced certificate is served at once: Traefik watches its
    // dynamic file, but Caddy reads the files only when its
    // configuration is made to reload, so ask it to (live on Caddy:
    // the old certificate kept being served after a PATCH).
    if replaced.is_some() {
        reload_certificate_proxy(&state, existing.server_id.as_deref()).await;
    }

    Ok(Json(CertificateResponse::from(updated)))
}

/// Ask the proxy of `server_id` to read its configuration again after a
/// certificate was replaced. Traefik watches its files and has no
/// reload command; Caddy reloads through its admin API. A failure is
/// logged, not answered: the files on the server are the new ones,
/// and the next reload or reconcile serves them.
async fn reload_certificate_proxy(state: &AppState, server_id: Option<&str>) {
    let proxy_type = match proxy_sync::server_proxy_type(&state.db, server_id).await {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!(error = ?e, "the proxy type could not be read after a certificate update");
            return;
        }
    };
    let proxy = oxploy_jobs::proxy_routes::proxy_of(proxy_type);
    let Some(command) = proxy.reload_command() else { return };
    let ctx = match state.resolve_server(server_id).await {
        Ok(ctx) => ctx,
        Err(e) => {
            tracing::warn!(error = ?e, "the server could not be reached to reload its proxy after a certificate update");
            return;
        }
    };
    if let Err(e) = oxploy_jobs::proxy_routes::reload(&ctx, proxy.container_name(), &command).await
    {
        tracing::warn!(error = ?e, "the proxy was not asked to read the replaced certificate again");
    }
    ctx.close().await;
}

/// Put the previous certificate files back after its row could not be
/// updated with the new ones. The files on the server then hold the new chain
/// and key while the row does not, so a failure to restore them is logged
/// with the certificate's id.
async fn restore_certificate_files(
    state: &AppState,
    existing: &oxploy_infra::db::entities::certificate::Model,
) {
    let data_key = state.encryption_key.as_deref();
    let (Ok(chain), Ok(key)) = (
        crate::crypto::decrypt_value(data_key, &existing.certificate_data),
        crate::crypto::decrypt_value(data_key, &existing.private_key),
    ) else {
        tracing::warn!(
            certificate_id = %existing.certificate_id,
            "the row of the certificate was not updated and its previous files cannot be read back: the server holds the new chain and key"
        );
        return;
    };
    if proxy_sync::write_certificate_files(
        &state.db,
        existing.server_id.as_deref(),
        &existing.certificate_id,
        &chain,
        &key,
        &state.config.data_dir,
    )
    .await
    .is_err()
    {
        tracing::warn!(
            certificate_id = %existing.certificate_id,
            "the row of the certificate was not updated and its previous files were not restored: the server holds the new chain and key"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---------------------------------------------------------------------------
    // CertificateResponse (Serialize)
    // ---------------------------------------------------------------------------

    fn sample_certificate_response() -> CertificateResponse {
        CertificateResponse {
            id: "01JHZXR1A0ABCDEF1234567890".to_string(),
            name: "example.com".to_string(),
            certificate_path: "/etc/ssl/certs/example.com.pem".to_string(),
            auto_renew: Some(true),
            organization_id: "01JHZXR1A0ABCDEF1234567890".to_string(),
            server_id: Some("01JHZXR1A0FEDCBA0987654321".to_string()),
        }
    }

    #[test]
    fn test_certificate_response_serialize_full() {
        let resp = sample_certificate_response();
        let json = serde_json::to_value(&resp).unwrap();

        assert_eq!(json["id"], "01JHZXR1A0ABCDEF1234567890");
        assert_eq!(json["name"], "example.com");
        assert_eq!(json["certificate_path"], "/etc/ssl/certs/example.com.pem");
        assert_eq!(json["auto_renew"], true);
        assert_eq!(json["organization_id"], "01JHZXR1A0ABCDEF1234567890");
        assert_eq!(json["server_id"], "01JHZXR1A0FEDCBA0987654321");
    }

    #[test]
    fn test_certificate_response_serialize_auto_renew_none() {
        let mut resp = sample_certificate_response();
        resp.auto_renew = None;
        resp.server_id = None;

        let json = serde_json::to_value(&resp).unwrap();

        assert_eq!(json["auto_renew"], serde_json::Value::Null);
        assert_eq!(json["server_id"], serde_json::Value::Null);
    }

    #[test]
    fn test_certificate_response_serialize_to_string() {
        let resp = sample_certificate_response();
        let serialized = serde_json::to_string(&resp).unwrap();
        assert!(serialized.contains("example.com"));
        assert!(serialized.contains("/etc/ssl/certs/example.com.pem"));
    }

    #[test]
    fn test_certificate_response_roundtrip() {
        let resp = sample_certificate_response();
        let serialized = serde_json::to_vec(&resp).unwrap();
        let deserialized: serde_json::Value = serde_json::from_slice(&serialized).unwrap();
        assert_eq!(deserialized["id"], resp.id);
        assert_eq!(deserialized["name"], resp.name);
        assert_eq!(deserialized["certificate_path"], resp.certificate_path);
        assert!(deserialized["auto_renew"].is_boolean());
        assert_eq!(deserialized["organization_id"], resp.organization_id);
        assert!(deserialized["server_id"].is_string());
    }

    #[test]
    fn test_certificate_response_empty_strings() {
        let resp = CertificateResponse {
            id: String::new(),
            name: String::new(),
            certificate_path: String::new(),
            auto_renew: None,
            organization_id: String::new(),
            server_id: None,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["id"], "");
        assert_eq!(json["name"], "");
        assert_eq!(json["certificate_path"], "");
        assert_eq!(json["organization_id"], "");
    }

    #[test]
    fn test_certificate_response_auto_renew_false() {
        let mut resp = sample_certificate_response();
        resp.auto_renew = Some(false);
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["auto_renew"], false);
    }

    // ---------------------------------------------------------------------------
    // ListCertificatesQuery (Deserialize)
    // ---------------------------------------------------------------------------

    #[test]
    fn test_list_certificates_query_all_fields() {
        let query: ListCertificatesQuery = serde_json::from_value(serde_json::json!({
            "organization_id": "org-123",
            "page": 2,
            "per_page": 25
        }))
        .unwrap();

        assert_eq!(query.organization_id.as_deref(), Some("org-123"));
        assert_eq!(query.page, Some(2));
        assert_eq!(query.per_page, Some(25));
    }

    #[test]
    fn test_list_certificates_query_all_none() {
        let query: ListCertificatesQuery = serde_json::from_value(serde_json::json!({})).unwrap();

        assert!(query.organization_id.is_none());
        assert!(query.page.is_none());
        assert!(query.per_page.is_none());
    }

    #[test]
    fn test_list_certificates_query_null_fields() {
        let query: ListCertificatesQuery = serde_json::from_value(serde_json::json!({
            "organization_id": null,
            "page": null,
            "per_page": null
        }))
        .unwrap();

        assert!(query.organization_id.is_none());
        assert!(query.page.is_none());
        assert!(query.per_page.is_none());
    }

    #[test]
    fn test_list_certificates_query_empty_organization_id() {
        let query: ListCertificatesQuery = serde_json::from_value(serde_json::json!({
            "organization_id": ""
        }))
        .unwrap();

        // Empty string is still Some("")
        assert_eq!(query.organization_id.as_deref(), Some(""));
    }

    #[test]
    fn test_list_certificates_query_extra_fields_ignored() {
        let query: ListCertificatesQuery = serde_json::from_value(serde_json::json!({
            "organization_id": "org-456",
            "page": 1,
            "per_page": 10,
            "unknown_field": "should be ignored"
        }))
        .unwrap();

        assert_eq!(query.organization_id.as_deref(), Some("org-456"));
    }

    #[test]
    fn test_list_certificates_query_page_zero_clamped() {
        let query: ListCertificatesQuery = serde_json::from_value(serde_json::json!({
            "page": 0,
            "per_page": 10
        }))
        .unwrap();

        let params = query.pagination();
        // pagination() clamps page to at least 1
        assert_eq!(params.page, 1);
    }

    #[test]
    fn test_list_certificates_query_per_page_exceeds_max() {
        let query: ListCertificatesQuery = serde_json::from_value(serde_json::json!({
            "per_page": 500
        }))
        .unwrap();

        let params = query.pagination();
        // pagination() clamps per_page to 200
        assert_eq!(params.per_page, 200);
    }

    #[test]
    fn test_list_certificates_query_pagination_defaults() {
        let query: ListCertificatesQuery = serde_json::from_value(serde_json::json!({})).unwrap();

        let params = query.pagination();
        assert_eq!(params.page, 1);
        assert_eq!(params.per_page, 50);
    }

    #[test]
    fn test_list_certificates_query_from_query_string() {
        let query: ListCertificatesQuery =
            serde_urlencoded::from_str("organization_id=org-789&page=3&per_page=100").unwrap();

        assert_eq!(query.organization_id.as_deref(), Some("org-789"));
        assert_eq!(query.page, Some(3));
        assert_eq!(query.per_page, Some(100));
    }

    #[test]
    fn test_list_certificates_query_empty_query_string() {
        let query: ListCertificatesQuery = serde_urlencoded::from_str("").unwrap();

        assert!(query.organization_id.is_none());
        assert!(query.page.is_none());
        assert!(query.per_page.is_none());
    }

    #[test]
    fn test_list_certificates_query_partial_query_string() {
        let query: ListCertificatesQuery =
            serde_urlencoded::from_str("organization_id=org-partial").unwrap();

        assert_eq!(query.organization_id.as_deref(), Some("org-partial"));
        assert!(query.page.is_none());
        assert!(query.per_page.is_none());
    }

    // ---------------------------------------------------------------------------
    // Delete response pattern
    // ---------------------------------------------------------------------------

    #[test]
    fn test_delete_certificate_ok_response() {
        let value = serde_json::json!({"ok": true});
        let serialized = serde_json::to_string(&value).unwrap();
        let deserialized: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        assert_eq!(deserialized["ok"], true);
    }

    #[test]
    fn test_delete_response_roundtrip() {
        let original = serde_json::json!({"ok": true});
        let bytes = serde_json::to_vec(&original).unwrap();
        let restored: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(original, restored);
    }
}
