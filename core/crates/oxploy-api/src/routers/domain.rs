//! Domain management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use axum::{extract::{Path, Query, State}, Json};
use serde::{Deserialize, Serialize};
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;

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

pub async fn list_domains(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListDomainsQuery>,
) -> Result<Json<PaginatedResponse<DomainResponse>>, ApiError> {
    let params = query.pagination();
    let domains = if let Some(app_id) = query.application_id {
        oxploy_infra::db::services::infra::find_domains_by_application(&state.db, &app_id).await?
    } else {
        oxploy_infra::db::services::infra::find_all_domains(&state.db).await?
    };
    let items: Vec<DomainResponse> = domains.into_iter().map(DomainResponse::from).collect();
    let total = items.len();
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

pub async fn get_domain(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DomainResponse>, ApiError> {
    let dom = oxploy_infra::db::services::infra::find_domain_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("domain {id} not found")))?;
    Ok(Json(DomainResponse::from(dom)))
}

pub async fn delete_domain(
    _auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    oxploy_infra::db::services::infra::delete_domain(&state.db, &id).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}
