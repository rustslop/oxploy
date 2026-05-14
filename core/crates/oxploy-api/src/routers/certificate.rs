//! Certificate management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize)]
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

#[derive(Debug, Deserialize)]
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
pub async fn list_certificates(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListCertificatesQuery>,
) -> Result<Json<PaginatedResponse<CertificateResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Certificate)?;
    let params = query.pagination();
    if let Some(org_id) = query.organization_id {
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
pub async fn delete_certificate(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Certificate)?;
    oxploy_infra::db::services::infra::delete_certificate(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
