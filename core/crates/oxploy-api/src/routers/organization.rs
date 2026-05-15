//! Organization management endpoints.

#![allow(missing_docs, clippy::missing_errors_doc)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize)]
pub struct OrganizationResponse {
    pub id: String,
    pub name: String,
    pub slug: Option<String>,
    pub logo: Option<String>,
    pub owner_id: String,
}

impl From<oxploy_infra::db::entities::organization::Model> for OrganizationResponse {
    fn from(m: oxploy_infra::db::entities::organization::Model) -> Self {
        Self { id: m.id, name: m.name, slug: m.slug, logo: m.logo, owner_id: m.owner_id }
    }
}

#[derive(Debug, Deserialize, Validate)]
pub struct CreateOrganizationRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
    #[garde(skip)]
    pub owner_id: String,
}

#[instrument(skip_all)]
pub async fn create_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateOrganizationRequest>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Organization)?;
    body.validate()?;
    let org =
        oxploy_infra::db::services::core::create_organization(&state.db, body.name, body.owner_id)
            .await?;
    Ok(Json(OrganizationResponse::from(org)))
}

#[instrument(skip_all)]
pub async fn get_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    let org = oxploy_infra::db::services::core::find_organization_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("organization {id} not found")))?;
    Ok(Json(OrganizationResponse::from(org)))
}

#[derive(Debug, Deserialize, Validate)]
pub struct UpdateOrganizationRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: Option<String>,
    #[garde(length(max = 255))]
    pub slug: Option<String>,
}

#[instrument(skip_all)]
pub async fn update_organization(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateOrganizationRequest>,
) -> Result<Json<OrganizationResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Organization)?;
    body.validate()?;
    let org =
        oxploy_infra::db::services::core::update_organization(&state.db, &id, body.name, body.slug)
            .await?;
    Ok(Json(OrganizationResponse::from(org)))
}

#[instrument(skip_all)]
pub async fn list_organizations(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<PaginationParams>,
) -> Result<Json<PaginatedResponse<OrganizationResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Organization)?;
    let result = oxploy_infra::db::services::infra::paginate::<
        oxploy_infra::db::entities::organization::Entity,
    >(&state.db, params.page as u64, params.limit())
    .await?;
    let items: Vec<OrganizationResponse> =
        result.data.into_iter().map(OrganizationResponse::from).collect();
    Ok(Json(PaginatedResponse::new(items, &params, result.total as usize)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // --- OrganizationResponse (Serialize) ---

    #[test]
    fn organization_response_serialize_all_fields() {
        let resp = OrganizationResponse {
            id: "org_01ABC".into(),
            name: "Acme Corp".into(),
            slug: Some("acme-corp".into()),
            logo: Some("https://example.com/logo.png".into()),
            owner_id: "usr_42".into(),
        };
        let val = serde_json::to_value(&resp).expect("serialize should succeed");
        assert_eq!(val["id"], "org_01ABC");
        assert_eq!(val["name"], "Acme Corp");
        assert_eq!(val["slug"], "acme-corp");
        assert_eq!(val["logo"], "https://example.com/logo.png");
        assert_eq!(val["owner_id"], "usr_42");
    }

    #[test]
    fn organization_response_serialize_optional_none() {
        let resp = OrganizationResponse {
            id: "org_02".into(),
            name: "NoBrand".into(),
            slug: None,
            logo: None,
            owner_id: "usr_1".into(),
        };
        let val = serde_json::to_value(&resp).expect("serialize should succeed");
        assert_eq!(val["slug"], serde_json::Value::Null);
        assert_eq!(val["logo"], serde_json::Value::Null);
    }

    // --- CreateOrganizationRequest (Deserialize + Validate) ---

    #[test]
    fn create_organization_request_deserialize_valid() {
        let json = r#"{
            "name": "New Org",
            "owner_id": "usr_99"
        }"#;
        let req: CreateOrganizationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, "New Org");
        assert_eq!(req.owner_id, "usr_99");
    }

    #[test]
    fn create_organization_request_validate_passes() {
        let req = CreateOrganizationRequest {
            name: "valid".into(),
            owner_id: "usr_1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_organization_request_validate_name_empty() {
        let req = CreateOrganizationRequest {
            name: "".into(),
            owner_id: "usr_1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_organization_request_validate_name_too_long() {
        let req = CreateOrganizationRequest {
            name: "a".repeat(256),
            owner_id: "usr_1".into(),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn create_organization_request_validate_name_max_boundary() {
        let req = CreateOrganizationRequest {
            name: "a".repeat(255),
            owner_id: "usr_1".into(),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn create_organization_request_validate_owner_id_skipped() {
        // owner_id has #[garde(skip)] so empty is allowed
        let req = CreateOrganizationRequest {
            name: "ok".into(),
            owner_id: "".into(),
        };
        assert!(req.validate().is_ok());
    }

    // --- UpdateOrganizationRequest (Deserialize + Validate) ---

    #[test]
    fn update_organization_request_deserialize_full() {
        let json = r#"{
            "name": "Renamed",
            "slug": "renamed"
        }"#;
        let req: UpdateOrganizationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, Some("Renamed".into()));
        assert_eq!(req.slug, Some("renamed".into()));
    }

    #[test]
    fn update_organization_request_deserialize_empty_object() {
        let json = r#"{}"#;
        let req: UpdateOrganizationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, None);
        assert_eq!(req.slug, None);
    }

    #[test]
    fn update_organization_request_deserialize_partial_name_only() {
        let json = r#"{"name": "Partial"}"#;
        let req: UpdateOrganizationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, Some("Partial".into()));
        assert_eq!(req.slug, None);
    }

    #[test]
    fn update_organization_request_deserialize_partial_slug_only() {
        let json = r#"{"slug": "just-slug"}"#;
        let req: UpdateOrganizationRequest =
            serde_json::from_str(json).expect("deserialize should succeed");
        assert_eq!(req.name, None);
        assert_eq!(req.slug, Some("just-slug".into()));
    }

    #[test]
    fn update_organization_request_validate_passes_all_fields() {
        let req = UpdateOrganizationRequest {
            name: Some("valid".into()),
            slug: Some("valid-slug".into()),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn update_organization_request_validate_empty_object() {
        let req = UpdateOrganizationRequest {
            name: None,
            slug: None,
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn update_organization_request_validate_name_empty() {
        let req = UpdateOrganizationRequest {
            name: Some("".into()),
            slug: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_organization_request_validate_name_too_long() {
        let req = UpdateOrganizationRequest {
            name: Some("a".repeat(256)),
            slug: None,
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_organization_request_validate_slug_empty_allowed() {
        // slug has only max=255 (no min), so empty is valid
        let req = UpdateOrganizationRequest {
            name: None,
            slug: Some("".into()),
        };
        assert!(req.validate().is_ok());
    }

    #[test]
    fn update_organization_request_validate_slug_too_long() {
        let req = UpdateOrganizationRequest {
            name: None,
            slug: Some("s".repeat(256)),
        };
        assert!(req.validate().is_err());
    }

    #[test]
    fn update_organization_request_validate_slug_max_boundary() {
        let req = UpdateOrganizationRequest {
            name: None,
            slug: Some("s".repeat(255)),
        };
        assert!(req.validate().is_ok());
    }
}
