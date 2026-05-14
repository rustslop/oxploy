//! Domain management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::cdn::{CdnProvider, detect_cdn};
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::{ActiveModelTrait, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize)]
pub struct DomainResponse {
    pub id: String,
    pub host: String,
    pub https: bool,
    pub port: Option<i32>,
    pub path: Option<String>,
    pub service_name: Option<String>,
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
    pub certificate_type: String,
}

impl From<oxploy_infra::db::entities::domain::Model> for DomainResponse {
    fn from(m: oxploy_infra::db::entities::domain::Model) -> Self {
        Self {
            id: m.domain_id,
            host: m.host,
            https: m.https,
            port: m.port,
            path: m.path,
            service_name: m.service_name,
            application_id: m.application_id,
            compose_id: m.compose_id,
            certificate_type: format!("{:?}", m.certificate_type).to_lowercase(),
        }
    }
}

/// Create domain request body.
#[derive(Debug, Deserialize)]
pub struct CreateDomainRequest {
    /// Hostname for the domain (e.g. "app.example.com").
    pub host: String,
    /// Whether HTTPS should be enabled.
    #[serde(default)]
    pub https: bool,
    /// Port number.
    pub port: Option<i32>,
    /// URL path prefix.
    pub path: Option<String>,
    /// Certificate type: "letsencrypt", "none", or "custom".
    #[serde(default = "default_certificate_type")]
    pub certificate_type: String,
    /// Application ID to associate this domain with.
    pub application_id: Option<String>,
    /// Compose ID to associate this domain with.
    pub compose_id: Option<String>,
}

fn default_certificate_type() -> String {
    "none".to_owned()
}

#[derive(Debug, Deserialize)]
pub struct ListDomainsQuery {
    pub application_id: Option<String>,
    pub page: Option<usize>,
    pub per_page: Option<usize>,
}

impl ListDomainsQuery {
    fn pagination(&self) -> PaginationParams {
        PaginationParams {
            page: self.page.unwrap_or(1).max(1),
            per_page: self.per_page.unwrap_or(50).clamp(1, 200),
        }
    }
}

#[instrument(skip_all)]
pub async fn list_domains(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListDomainsQuery>,
) -> Result<Json<PaginatedResponse<DomainResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Domain)?;
    let params = query.pagination();
    if let Some(app_id) = query.application_id {
        let domains =
            oxploy_infra::db::services::infra::find_domains_by_application(&state.db, &app_id)
                .await?;
        let items: Vec<DomainResponse> = domains.into_iter().map(DomainResponse::from).collect();
        let total = items.len();
        Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
    } else {
        let result = oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::domain::Entity,
        >(&state.db, params.page as u64, params.limit())
        .await?;
        let items: Vec<DomainResponse> =
            result.data.into_iter().map(DomainResponse::from).collect();
        Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
    }
}

#[instrument(skip_all)]
pub async fn get_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DomainResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Domain)?;
    let dom = oxploy_infra::db::services::infra::find_domain_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("domain {id} not found")))?;
    Ok(Json(DomainResponse::from(dom)))
}

#[instrument(skip_all)]
pub async fn delete_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Domain)?;
    oxploy_infra::db::services::infra::delete_domain(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Create a new domain.
#[instrument(skip_all)]
pub async fn create_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateDomainRequest>,
) -> Result<Json<DomainResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Domain)?;
    if body.host.is_empty() {
        return Err(ApiError::BadRequest("host is required".into()));
    }

    let cert_type = match body.certificate_type.as_str() {
        "letsencrypt" => oxploy_infra::db::entities::enums::CertificateType::Letsencrypt,
        "custom" => oxploy_infra::db::entities::enums::CertificateType::Custom,
        _ => oxploy_infra::db::entities::enums::CertificateType::None,
    };

    let domain_model = oxploy_infra::db::services::infra::create_domain(
        &state.db, body.host, body.https, cert_type,
    )
    .await?;

    // Attach to application or compose if provided.
    let domain = if body.application_id.is_some()
        || body.compose_id.is_some()
        || body.port.is_some()
        || body.path.is_some()
    {
        let mut active: oxploy_infra::db::entities::domain::ActiveModel = domain_model.into();
        if let Some(app_id) = body.application_id {
            active.application_id = Set(Some(app_id));
        }
        if let Some(compose_id) = body.compose_id {
            active.compose_id = Set(Some(compose_id));
        }
        if let Some(port) = body.port {
            active.port = Set(Some(port));
        }
        if let Some(path) = body.path {
            active.path = Set(Some(path));
        }
        active.update(&state.db).await?
    } else {
        domain_model
    };

    tracing::info!(host = %domain.host, "domain created");
    Ok(Json(DomainResponse::from(domain)))
}

/// Response body for the CDN detection endpoint.
#[derive(Debug, Serialize)]
pub struct DetectCdnResponse {
    /// The detected CDN provider (or `"unknown"` if none matched).
    pub provider: CdnProvider,
    /// Human-readable display name.
    pub display_name: String,
    /// Warning message to display to the user (empty if not behind a CDN).
    pub warning_message: String,
    /// Whether the IP belongs to a CDN.
    pub is_cdn: bool,
}

/// Query parameters for the CDN detection endpoint.
#[derive(Debug, Deserialize)]
pub struct DetectCdnQuery {
    /// IPv4 address to check.
    pub ip: String,
}

/// Detect whether an IP address belongs to a known CDN provider.
#[instrument(skip_all)]
pub async fn detect_cdn_provider(
    _auth: AuthUser,
    Query(query): Query<DetectCdnQuery>,
) -> Result<Json<DetectCdnResponse>, ApiError> {
    if query.ip.trim().is_empty() {
        return Err(ApiError::BadRequest("ip query parameter is required".into()));
    }

    let provider = detect_cdn(&query.ip);
    let response = DetectCdnResponse {
        display_name: provider.display_name().to_string(),
        warning_message: provider.warning_message().to_string(),
        is_cdn: provider.is_cdn(),
        provider,
    };

    Ok(Json(response))
}
