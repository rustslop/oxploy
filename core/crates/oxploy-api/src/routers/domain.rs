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
    pub compose_id: Option<String>,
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
    } else if let Some(compose_id) = query.compose_id {
        use oxploy_infra::db::entities::domain::{Column, Entity};
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};

        let domains = Entity::find()
            .filter(Column::ComposeId.eq(&compose_id))
            .order_by_asc(Column::Host)
            .all(&state.db)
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

/// Request body for updating a domain.
#[derive(Debug, Deserialize)]
pub struct UpdateDomainRequest {
    pub host: Option<String>,
    pub https: Option<bool>,
    pub port: Option<i32>,
    pub path: Option<String>,
    pub service_name: Option<String>,
    pub certificate_type: Option<String>,
}

/// Update a domain by ID.
#[instrument(skip_all)]
pub async fn update_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateDomainRequest>,
) -> Result<Json<DomainResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Domain)?;
    let existing = oxploy_infra::db::services::infra::find_domain_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("domain {id} not found")))?;

    let mut active: oxploy_infra::db::entities::domain::ActiveModel = existing.into();
    if let Some(host) = body.host {
        if host.is_empty() {
            return Err(ApiError::BadRequest("host cannot be empty".into()));
        }
        active.host = Set(host);
    }
    if let Some(https) = body.https {
        active.https = Set(https);
    }
    if let Some(port) = body.port {
        active.port = Set(Some(port));
    }
    if let Some(path) = body.path {
        active.path = Set(Some(path));
    }
    if let Some(service_name) = body.service_name {
        active.service_name = Set(Some(service_name));
    }
    if let Some(cert_type) = body.certificate_type {
        let ct = match cert_type.as_str() {
            "letsencrypt" => oxploy_infra::db::entities::enums::CertificateType::Letsencrypt,
            "custom" => oxploy_infra::db::entities::enums::CertificateType::Custom,
            _ => oxploy_infra::db::entities::enums::CertificateType::None,
        };
        active.certificate_type = Set(ct);
    }
    let updated = active.update(&state.db).await?;
    Ok(Json(DomainResponse::from(updated)))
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

/// Query parameters for domain generation.
#[derive(Debug, Deserialize)]
pub struct GenerateDomainQuery {
    /// Base name to generate domain from (e.g. "myapp").
    pub name: String,
}

/// Response for domain generation.
#[derive(Debug, Serialize)]
pub struct GenerateDomainResponse {
    /// The generated domain name.
    pub domain: String,
}

/// Generate a suggested domain name.
#[instrument(skip_all)]
pub async fn generate_domain(
    _auth: AuthUser,
    Query(query): Query<GenerateDomainQuery>,
) -> Result<Json<GenerateDomainResponse>, ApiError> {
    if query.name.trim().is_empty() {
        return Err(ApiError::BadRequest("name query parameter is required".into()));
    }

    let slug = query
        .name
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");

    let suffix = rand_suffix(6);
    let domain = format!("{slug}-{suffix}.traefik.me");

    Ok(Json(GenerateDomainResponse { domain }))
}

/// Response for traefik.me availability check.
#[derive(Debug, Serialize)]
pub struct TraefikMeAvailabilityResponse {
    /// Whether traefik.me domains are available.
    pub available: bool,
    /// Count of existing traefik.me domains.
    pub count: usize,
}

/// Check if traefik.me domains are available.
#[instrument(skip_all)]
pub async fn can_generate_traefik_me_domains(
    _auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<TraefikMeAvailabilityResponse>, ApiError> {
    use oxploy_infra::db::entities::domain::{Column, Entity};
    use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};

    let count = Entity::find()
        .filter(Column::Host.ends_with(".traefik.me"))
        .count(&state.db)
        .await?;

    Ok(Json(TraefikMeAvailabilityResponse {
        available: count < 100,
        count: count as usize,
    }))
}

/// Query parameters for domain validation.
#[derive(Debug, Deserialize)]
pub struct ValidateDomainQuery {
    /// The domain to validate.
    pub domain: String,
}

/// Response for domain validation.
#[derive(Debug, Serialize)]
pub struct ValidateDomainResponse {
    /// Whether the domain is valid.
    pub valid: bool,
    /// DNS resolution result (IP address or error message).
    pub dns: String,
    /// Whether the domain has a valid DNS record.
    pub has_dns: bool,
}

/// Validate a domain (DNS check).
#[instrument(skip_all)]
pub async fn validate_domain(
    _auth: AuthUser,
    Query(query): Query<ValidateDomainQuery>,
) -> Result<Json<ValidateDomainResponse>, ApiError> {
    if query.domain.trim().is_empty() {
        return Err(ApiError::BadRequest("domain query parameter is required".into()));
    }

    let domain = query.domain.trim();

    // Basic format validation.
    if !domain.contains('.') || domain.starts_with('.') || domain.ends_with('.') {
        return Ok(Json(ValidateDomainResponse {
            valid: false,
            dns: "Invalid domain format".into(),
            has_dns: false,
        }));
    }

    // Attempt DNS resolution using std::net.
    use std::net::ToSocketAddrs;
    match (domain, 0).to_socket_addrs() {
        Ok(mut addrs) => match addrs.next() {
            Some(addr) => Ok(Json(ValidateDomainResponse {
                valid: true,
                dns: addr.ip().to_string(),
                has_dns: true,
            })),
            None => Ok(Json(ValidateDomainResponse {
                valid: true,
                dns: "No DNS records found".into(),
                has_dns: false,
            })),
        },
        Err(_) => Ok(Json(ValidateDomainResponse {
            valid: true,
            dns: "DNS resolution failed".into(),
            has_dns: false,
        })),
    }
}

/// Generate a random alphanumeric suffix of the given length.
fn rand_suffix(len: usize) -> String {
    use rand::Rng;
    const CHARSET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut rng = rand::rng();
    (0..len)
        .map(|_| {
            let idx = rng.random_range(0..CHARSET.len());
            CHARSET[idx] as char
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    // ---- DomainResponse (Serialize) ----

    #[test]
    fn test_domain_response_serialize_full() {
        let resp = DomainResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            host: "app.example.com".into(),
            https: true,
            port: Some(443),
            path: Some("/api".into()),
            service_name: Some("web".into()),
            application_id: Some("app-id-1".into()),
            compose_id: Some("compose-id-1".into()),
            certificate_type: "letsencrypt".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize DomainResponse");
        assert_eq!(json["id"], "01JABCDEF0123456789ABCDEF");
        assert_eq!(json["host"], "app.example.com");
        assert_eq!(json["https"], true);
        assert_eq!(json["port"], 443);
        assert_eq!(json["path"], "/api");
        assert_eq!(json["service_name"], "web");
        assert_eq!(json["application_id"], "app-id-1");
        assert_eq!(json["compose_id"], "compose-id-1");
        assert_eq!(json["certificate_type"], "letsencrypt");
    }

    #[test]
    fn test_domain_response_serialize_minimal() {
        let resp = DomainResponse {
            id: "01J0000000000000000000001".into(),
            host: "bare.example.com".into(),
            https: false,
            port: None,
            path: None,
            service_name: None,
            application_id: None,
            compose_id: None,
            certificate_type: "none".into(),
        };
        let json = serde_json::to_value(&resp).expect("serialize minimal DomainResponse");
        assert_eq!(json["host"], "bare.example.com");
        assert_eq!(json["https"], false);
        assert_eq!(json["port"], serde_json::Value::Null);
        assert_eq!(json["path"], serde_json::Value::Null);
        assert_eq!(json["service_name"], serde_json::Value::Null);
        assert_eq!(json["application_id"], serde_json::Value::Null);
        assert_eq!(json["compose_id"], serde_json::Value::Null);
        assert_eq!(json["certificate_type"], "none");
    }

    // ---- CreateDomainRequest (Deserialize) ----

    #[test]
    fn test_create_domain_request_deserialize_minimal() {
        let raw = r#"{"host":"app.example.com"}"#;
        let req: CreateDomainRequest = serde_json::from_str(raw).expect("deserialize minimal");
        assert_eq!(req.host, "app.example.com");
        assert!(!req.https); // default
        assert!(req.port.is_none());
        assert!(req.path.is_none());
        assert_eq!(req.certificate_type, "none"); // default
        assert!(req.application_id.is_none());
        assert!(req.compose_id.is_none());
    }

    #[test]
    fn test_create_domain_request_deserialize_full() {
        let raw = r#"{
            "host":"app.example.com",
            "https":true,
            "port":8443,
            "path":"/v2",
            "certificate_type":"letsencrypt",
            "application_id":"app-1",
            "compose_id":"comp-1"
        }"#;
        let req: CreateDomainRequest = serde_json::from_str(raw).expect("deserialize full");
        assert_eq!(req.host, "app.example.com");
        assert!(req.https);
        assert_eq!(req.port, Some(8443));
        assert_eq!(req.path.as_deref(), Some("/v2"));
        assert_eq!(req.certificate_type, "letsencrypt");
        assert_eq!(req.application_id.as_deref(), Some("app-1"));
        assert_eq!(req.compose_id.as_deref(), Some("comp-1"));
    }

    #[test]
    fn test_create_domain_request_deserialize_https_explicit_false() {
        let raw = r#"{"host":"app.example.com","https":false}"#;
        let req: CreateDomainRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(!req.https);
    }

    #[test]
    fn test_create_domain_request_deserialize_custom_cert() {
        let raw = r#"{"host":"app.example.com","certificate_type":"custom"}"#;
        let req: CreateDomainRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.certificate_type, "custom");
    }

    #[test]
    fn test_create_domain_request_deserialize_null_optionals() {
        let raw = r#"{"host":"app.example.com","port":null,"path":null,"application_id":null,"compose_id":null}"#;
        let req: CreateDomainRequest = serde_json::from_str(raw).expect("deserialize");
        assert!(req.port.is_none());
        assert!(req.path.is_none());
        assert!(req.application_id.is_none());
        assert!(req.compose_id.is_none());
    }

    // ---- ListDomainsQuery (Deserialize) ----

    #[test]
    fn test_list_domains_query_deserialize_empty() {
        let raw = r#"{}"#;
        let req: ListDomainsQuery = serde_json::from_str(raw).expect("deserialize empty query");
        assert!(req.application_id.is_none());
        assert!(req.page.is_none());
        assert!(req.per_page.is_none());
    }

    #[test]
    fn test_list_domains_query_deserialize_with_filters() {
        let raw = r#"{"application_id":"app-1","page":2,"per_page":25}"#;
        let req: ListDomainsQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.application_id.as_deref(), Some("app-1"));
        assert_eq!(req.page, Some(2));
        assert_eq!(req.per_page, Some(25));
    }

    #[test]
    fn test_list_domains_query_pagination_defaults() {
        let req =
            ListDomainsQuery { application_id: None, compose_id: None, page: None, per_page: None };
        let params = req.pagination();
        assert_eq!(params.page, 1);
        assert_eq!(params.per_page, 50);

        let req2 = ListDomainsQuery {
            application_id: None,
            compose_id: None,
            page: Some(0),
            per_page: Some(300),
        };
        let params2 = req2.pagination();
        assert_eq!(params2.page, 1); // max(0, 1) => 1
        assert_eq!(params2.per_page, 200); // clamp(1, 200)
    }

    // ---- DetectCdnQuery (Deserialize) ----

    #[test]
    fn test_detect_cdn_query_deserialize() {
        let raw = r#"{"ip":"1.1.1.1"}"#;
        let req: DetectCdnQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.ip, "1.1.1.1");
    }

    #[test]
    fn test_detect_cdn_query_deserialize_ipv6() {
        let raw = r#"{"ip":"2606:4700:4700::1111"}"#;
        let req: DetectCdnQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.ip, "2606:4700:4700::1111");
    }

    // ---- DetectCdnResponse (Serialize) ----

    #[test]
    fn test_detect_cdn_response_serialize_cdn() {
        let resp = DetectCdnResponse {
            provider: CdnProvider::Cloudflare,
            display_name: "Cloudflare".into(),
            warning_message:
                "Domain is behind Cloudflare - actual IP is masked by Cloudflare proxy".into(),
            is_cdn: true,
        };
        let json = serde_json::to_value(&resp).expect("serialize DetectCdnResponse");
        assert_eq!(json["provider"], "cloudflare");
        assert_eq!(json["display_name"], "Cloudflare");
        assert!(json["warning_message"].as_str().unwrap().contains("Cloudflare"));
        assert_eq!(json["is_cdn"], true);
    }

    #[test]
    fn test_detect_cdn_response_serialize_unknown() {
        let resp = DetectCdnResponse {
            provider: CdnProvider::Unknown,
            display_name: "None".into(),
            warning_message: String::new(),
            is_cdn: false,
        };
        let json = serde_json::to_value(&resp).expect("serialize");
        assert_eq!(json["provider"], "unknown");
        assert_eq!(json["display_name"], "None");
        assert_eq!(json["warning_message"], "");
        assert_eq!(json["is_cdn"], false);
    }

    #[test]
    fn test_detect_cdn_response_serialize_all_providers() {
        for (provider, expected) in &[
            (CdnProvider::Cloudflare, "cloudflare"),
            (CdnProvider::CloudFront, "cloudfront"),
            (CdnProvider::Fastly, "fastly"),
            (CdnProvider::BunnyCdn, "bunnycdn"),
            (CdnProvider::Arvancloud, "arvancloud"),
            (CdnProvider::Generic, "generic"),
            (CdnProvider::Unknown, "unknown"),
        ] {
            let resp = DetectCdnResponse {
                provider: *provider,
                display_name: provider.display_name().to_string(),
                warning_message: provider.warning_message().to_string(),
                is_cdn: provider.is_cdn(),
            };
            let json = serde_json::to_value(&resp).unwrap_or_else(|e| panic!("{expected}: {e}"));
            assert_eq!(json["provider"], *expected, "mismatch for {expected}");
        }
    }
}
