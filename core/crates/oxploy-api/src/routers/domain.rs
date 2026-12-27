//! Domain management endpoints.
//!
//! Maps to: `dokploy/packages/server/src/routers/domain.ts` +
//! `services/domain.ts` (`manageDomain` / `removeDomain` /
//! `generateTraefikMeDomain`). Mutations write live Traefik config via
//! [`super::proxy_sync`] so edits apply without a redeploy
//! (proxy-domains tasks 1–3).

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::{PaginatedResponse, PaginationParams};
use crate::routers::proxy_sync::{self, validate_domain_path, validate_entrypoint, validate_host};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::cdn::{CdnProvider, detect_cdn};
use oxploy_domain::dns_check::DnsCheck;
use oxploy_domain::managed_dns::ManagedDns;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::domain;
use oxploy_jobs::dns_check::{CertificateDomain, check_domain, domain_server};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use tracing::instrument;

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DomainResponse {
    pub id: String,
    pub host: String,
    pub https: bool,
    pub port: Option<i32>,
    pub path: Option<String>,
    pub service_name: Option<String>,
    pub custom_entrypoint: Option<String>,
    pub internal_path: Option<String>,
    pub strip_path: bool,
    pub middlewares: Vec<String>,
    pub custom_cert_resolver: Option<String>,
    pub enabled: bool,
    pub forward_auth_enabled: bool,
    pub unique_config_key: Option<i32>,
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
    pub preview_deployment_id: Option<String>,
    pub certificate_type: String,
    /// The uploaded certificate the domain is served with, by the id of its
    /// row, when `certificate_type` is `custom` and it names one (PRX-023).
    /// Caddy serves an uploaded certificate only to a domain that names it.
    pub certificate_id: Option<String>,
    /// Whether the domain is the primary one of its application, to which
    /// every other domain of it sends its requests (DOM-018).
    pub is_primary: bool,
    /// How traffic reaches the app (P25.S04): `direct`, `tunnel` or
    /// `connector`.
    pub delivery_profile: String,
    /// The connector kind for the `connector` profile.
    pub delivery_connector: Option<String>,
    /// The upstream URL of a `custom` connector.
    pub delivery_upstream: Option<String>,
    /// True when the change cannot be applied to the live proxy without a
    /// redeploy (compose-owned domains are routed via deploy-time labels).
    pub requires_redeploy: bool,
    /// The DNS pre-check of the host before a certificate is asked for it
    /// (DOM-008), on a create, an update and a toggle only. `None` when the
    /// proxy of the server asks for none.
    pub dns_check: Option<DnsCheck>,
    /// What became of the DNS record of the host at the DNS provider whose
    /// zone covers it (P09.S08), on a create, on an update that changes the
    /// host and on a delete. `None` when no zone does.
    pub managed_dns: Option<ManagedDns>,
}

/// What deleting a domain answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DeleteDomainResponse {
    pub ok: bool,
    #[serde(rename = "requiresRedeploy")]
    pub requires_redeploy: bool,
    pub managed_dns: Option<ManagedDns>,
}

/// What `GET /domains/traefik-me/can-generate` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CanGenerateTraefikMeResponse {
    #[serde(rename = "canGenerate")]
    pub can_generate: bool,
}

/// What `POST /domains/traefik-me/generate` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GenerateTraefikMeResponse {
    pub domain: String,
    pub source: String,
    pub wildcard_domain: Option<String>,
}

/// What `GET /domains/validate` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ValidateDomainResponse {
    pub valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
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
            custom_entrypoint: m.custom_entrypoint,
            internal_path: m.internal_path,
            strip_path: m.strip_path,
            middlewares: proxy_sync::parse_domain_middlewares(m.middlewares.as_ref())
                .unwrap_or_default(),
            custom_cert_resolver: m.custom_cert_resolver,
            enabled: m.enabled,
            forward_auth_enabled: m.forward_auth_enabled,
            unique_config_key: m.unique_config_key,
            application_id: m.application_id,
            compose_id: m.compose_id.clone(),
            preview_deployment_id: m.preview_deployment_id,
            certificate_type: format!("{:?}", m.certificate_type).to_lowercase(),
            certificate_id: m.certificate_id,
            is_primary: m.is_primary,
            delivery_profile: m.delivery_profile,
            delivery_connector: m.delivery_connector,
            delivery_upstream: m.delivery_upstream,
            requires_redeploy: m.compose_id.is_some(),
            dns_check: None,
            managed_dns: None,
        }
    }
}

/// Create domain request body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateDomainRequest {
    /// Hostname for the domain (e.g. "app.example.com", "*.example.com").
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
    /// The uploaded certificate the domain is served with, by the id of its
    /// row, with certificate type "custom" (PRX-023). Caddy serves an
    /// uploaded certificate only to a domain that names it.
    pub certificate_id: Option<String>,
    /// Application ID to associate this domain with.
    pub application_id: Option<String>,
    /// Compose ID to associate this domain with.
    pub compose_id: Option<String>,
    /// Compose service the domain routes to.
    pub service_name: Option<String>,
    /// Custom Traefik entrypoint (e.g. "dashboard").
    pub custom_entrypoint: Option<String>,
    /// Internal path rewritten onto the upstream service.
    pub internal_path: Option<String>,
    /// Strip the path prefix before proxying.
    #[serde(default)]
    pub strip_path: bool,
    /// Extra middleware names to attach to the router.
    #[serde(default)]
    pub middlewares: Vec<String>,
    /// Resolver name when certificateType is "custom".
    pub custom_cert_resolver: Option<String>,
    /// Whether the domain routes traffic.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Preview deployment this domain belongs to.
    pub preview_deployment_id: Option<String>,
    /// Whether the auth service of the application's server checks every
    /// request (P09.S04).
    #[serde(default)]
    pub forward_auth_enabled: bool,
}

const fn default_true() -> bool {
    true
}

fn default_certificate_type() -> String {
    "none".to_owned()
}

#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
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

/// The certificate type a request names, by its wire name: `letsencrypt`,
/// `custom` or `none`.
pub(crate) fn parse_certificate_type(
    raw: &str,
) -> Result<oxploy_infra::db::entities::enums::CertificateType, ApiError> {
    match raw {
        "letsencrypt" => Ok(oxploy_infra::db::entities::enums::CertificateType::Letsencrypt),
        "custom" => Ok(oxploy_infra::db::entities::enums::CertificateType::Custom),
        "none" => Ok(oxploy_infra::db::entities::enums::CertificateType::None),
        other => Err(ApiError::BadRequest(format!(
            "unknown certificateType '{other}' (expected letsencrypt | custom | none)"
        ))),
    }
}

/// Validate the mutable shape of a domain payload (shared by create/update).
fn validate_domain_shape(
    host: Option<&str>,
    path: Option<&str>,
    entrypoint: Option<&str>,
    cert_type: Option<&str>,
) -> Result<(), ApiError> {
    if let Some(host) = host {
        validate_host(host)?;
    }
    if let Some(path) = path
        && !path.is_empty()
    {
        validate_domain_path(path)?;
    }
    if let Some(ep) = entrypoint
        && !ep.is_empty()
    {
        validate_entrypoint(ep)?;
    }
    if let Some(ct) = cert_type {
        parse_certificate_type(ct)?;
    }
    Ok(())
}

fn domain_owner(row: &domain::Model) -> super::ownership::Owner {
    use super::ownership::Owner;
    row.application_id
        .as_ref()
        .or(row.compose_id.as_ref())
        .map_or(Owner::Platform, |id| Owner::Service(id.clone()))
}

async fn domain_for(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<domain::Model, ApiError> {
    let label = format!("domain {id}");
    let mut row = oxploy_infra::db::services::infra::find_domain_by_id(db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("{label} not found")))?;
    if row.application_id.is_none()
        && row.compose_id.is_none()
        && let Some(preview) = row.preview_deployment_id.clone()
    {
        row.application_id =
            oxploy_infra::db::services::infra::find_preview_deployment_by_id(db, &preview)
                .await?
                .map(|preview| preview.application_id);
    }
    domain_owner(&row).require(auth, db, action, &label).await?;
    Ok(row)
}

async fn require_own_certificate(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    id: &str,
) -> Result<(), ApiError> {
    if let Some(row) = oxploy_infra::db::services::infra::find_certificate_by_id(db, id).await? {
        auth.require_org_match(&row.organization_id, &format!("certificate {id}"))?;
    }
    Ok(())
}

#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/domains",
    operation_id = "domain_list_domains",
    tag = "domain",
    params(ListDomainsQuery),
    responses((status = OK, body = PaginatedResponse<DomainResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_domains(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListDomainsQuery>,
) -> Result<Json<PaginatedResponse<DomainResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Domain)?;
    let params = query.pagination();
    if let Some(app_id) = query.application_id.as_deref() {
        super::ownership::application(&auth, &state.db, app_id, Action::Read).await?;
    } else if let Some(compose_id) = query.compose_id.as_deref() {
        super::ownership::compose(&auth, &state.db, compose_id, Action::Read).await?;
    }
    if let Some(app_id) = query.application_id {
        let domains =
            oxploy_infra::db::services::infra::find_domains_by_application(&state.db, &app_id)
                .await?;
        let items: Vec<DomainResponse> = domains.into_iter().map(DomainResponse::from).collect();
        let total = items.len();
        Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
    } else if let Some(compose_id) = query.compose_id {
        let domains = oxploy_infra::db::entities::domain::Entity::find()
            .filter(oxploy_infra::db::entities::domain::Column::ComposeId.eq(&compose_id))
            .all(&state.db)
            .await?;
        let items: Vec<DomainResponse> = domains.into_iter().map(DomainResponse::from).collect();
        let total = items.len();
        Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
    } else {
        let visible = super::ownership::Visible::load(&auth, &state.db).await?;
        if !visible.unrestricted() {
            use sea_orm::EntityTrait as _;
            let mine: Vec<DomainResponse> = oxploy_infra::db::entities::domain::Entity::find()
                .all(&state.db)
                .await?
                .into_iter()
                .filter(|row| domain_owner(row).visible(&auth, &visible))
                .map(DomainResponse::from)
                .collect();
            let total = mine.len();
            return Ok(Json(PaginatedResponse::from_slice(mine, &params, total)));
        }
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
#[utoipa::path(
    get,
    path = "/domains/{id}",
    operation_id = "domain_get_domain",
    tag = "domain",
    params(("id" = String, Path)),
    responses((status = OK, body = DomainResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DomainResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Domain)?;
    let dom = domain_for(&auth, &state.db, &id, Action::Read).await?;
    Ok(Json(DomainResponse::from(dom)))
}

#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/domains/{id}",
    operation_id = "domain_delete_domain",
    tag = "domain",
    params(("id" = String, Path)),
    responses((status = OK, body = DeleteDomainResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeleteDomainResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Domain)?;
    let dom = domain_for(&auth, &state.db, &id, Action::Delete).await?;

    oxploy_infra::db::services::infra::delete_domain(&state.db, &id).await?;

    // The domain no longer uses its host: its reference to the record goes,
    // and the record with it when nothing else did and Oxploy made it.
    let managed_dns = super::managed_dns::release_domain_record(&state, None, &dom.host).await;

    // Rewrite the live config (uniqueConfigKey middleware cleanup is inherent:
    // the whole app config is regenerated from the surviving rows).
    if let Some(app_id) = dom.application_id {
        proxy_sync::sync_application_proxy(&state.db, &app_id, &state.config.data_dir).await;
    }
    // Compose domains route via deploy-time labels — a redeploy is required.
    let requires_redeploy = dom.compose_id.is_some();

    Ok(Json(DeleteDomainResponse { ok: true, requires_redeploy, managed_dns }))
}

/// The wire name of a certificate type.
pub(crate) fn certificate_name(
    certificate_type: oxploy_infra::db::entities::enums::CertificateType,
) -> String {
    format!("{certificate_type:?}").to_lowercase()
}

/// An id as a request names it: trimmed, and `None` when empty, as it is
/// stored.
fn named_id(id: Option<&str>) -> Option<&str> {
    id.map(str::trim).filter(|id| !id.is_empty())
}

/// Refuse, with `422`, an uploaded certificate a domain cannot be served
/// with (PRX-023).
///
/// Said before its row is written, on the server of the domain's application.
async fn require_named_certificate(
    db: &sea_orm::DatabaseConnection,
    application_id: Option<&str>,
    certificate_type: &str,
    certificate_id: &str,
) -> Result<(), ApiError> {
    let server_id = proxy_sync::application_server(db, application_id).await?;
    require_certificate_on_server(db, server_id.as_deref(), certificate_type, certificate_id).await
}

/// Refuse, with `422`, an uploaded certificate that cannot be served on a
/// server (PRX-023).
///
/// Said before a row that names it is written: the certificate is served
/// only to a host of certificate type `custom`, it has to exist, and its
/// files have to be on that server, where the proxy reads them.
pub(crate) async fn require_certificate_on_server(
    db: &sea_orm::DatabaseConnection,
    server_id: Option<&str>,
    certificate_type: &str,
    certificate_id: &str,
) -> Result<(), ApiError> {
    let refused = |field: &str, reason: String| ApiError::Validation {
        fields: std::collections::HashMap::from([(field.to_owned(), vec![reason])]),
    };
    if certificate_type != "custom" {
        return Err(refused(
            "certificate_type",
            "an uploaded certificate is served only to a domain of certificate type custom"
                .to_owned(),
        ));
    }
    let certificate = oxploy_infra::db::services::infra::find_certificate_by_id(db, certificate_id)
        .await?
        .ok_or_else(|| {
            refused("certificate_id", format!("certificate {certificate_id} not found"))
        })?;
    let local = oxploy_infra::server::is_local_server_id;
    let same_server = match (server_id, certificate.server_id.as_deref()) {
        (Some(a), Some(b)) => a == b,
        (a, b) => local(a) && local(b),
    };
    if !same_server {
        return Err(refused(
            "certificate_id",
            format!(
                "the files of certificate {} are on another server than the host that names it: upload it for that server",
                certificate.name
            ),
        ));
    }
    Ok(())
}

/// The options of a domain as a request leaves them, for the check against
/// the feature-support table. An empty string counts as absent, as it does
/// when the row is stored.
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
fn options_of<'a>(
    host: &'a str,
    https: bool,
    path: Option<&'a str>,
    strip_path: bool,
    internal_path: Option<&'a str>,
    certificate_type: &'a str,
    certificate_id: Option<&'a str>,
    custom_cert_resolver: Option<&'a str>,
    custom_entrypoint: Option<&'a str>,
    middlewares: usize,
    forward_auth: bool,
) -> proxy_sync::DomainOptions<'a> {
    proxy_sync::DomainOptions {
        host,
        https,
        path: path.filter(|p| !p.is_empty()),
        strip_path,
        internal_path: internal_path.is_some_and(|p| !p.is_empty()),
        certificate_type,
        certificate_id: named_id(certificate_id),
        custom_cert_resolver: custom_cert_resolver.filter(|r| !r.is_empty()),
        custom_entrypoint: custom_entrypoint.is_some_and(|e| !e.is_empty()),
        middlewares,
        forward_auth,
    }
}

/// The DNS pre-check of a domain that asks for a certificate (DOM-008): its
/// host is resolved and compared with the address of the server it is
/// deployed on, the one of its application or of its compose. A warning is
/// the result's `warning`; nothing is refused, and a server that cannot be
/// read leaves the domain unchecked.
async fn domain_dns_check(
    db: &sea_orm::DatabaseConnection,
    domain: &oxploy_infra::db::entities::domain::Model,
) -> Option<DnsCheck> {
    let server_id = match domain_server(
        db,
        domain.application_id.as_deref(),
        domain.compose_id.as_deref(),
    )
    .await
    {
        Ok(server_id) => server_id,
        Err(e) => {
            tracing::warn!(host = %domain.host, error = %e, "the server of a domain could not be read; its DNS was not checked");
            return None;
        }
    };
    check_domain(db, server_id.as_deref(), CertificateDomain::from(domain)).await
}

/// `POST /domains`: create a new domain and apply it to the live proxy
/// config.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/domains",
    operation_id = "domain_create_domain",
    tag = "domain",
    request_body = CreateDomainRequest,
    responses((status = OK, body = DomainResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateDomainRequest>,
) -> Result<Json<DomainResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Domain)?;
    if let Some(id) = body.application_id.as_deref() {
        super::ownership::application(&auth, &state.db, id, Action::Create).await?;
    }
    if let Some(id) = body.compose_id.as_deref() {
        super::ownership::compose(&auth, &state.db, id, Action::Create).await?;
    }
    if let Some(id) = body.preview_deployment_id.as_deref() {
        let preview =
            oxploy_infra::db::services::infra::find_preview_deployment_by_id(&state.db, id)
                .await?
                .filter(|preview| {
                    Some(preview.application_id.as_str()) == body.application_id.as_deref()
                });
        if preview.is_none() {
            return Err(ApiError::NotFound(format!("preview deployment {id} not found")));
        }
    }
    if let Some(id) = named_id(body.certificate_id.as_deref()) {
        require_own_certificate(&auth, &state.db, id).await?;
    }
    Ok(Json(create_domain_row(&state, body).await?))
}

async fn refuse_taken_host(
    db: &sea_orm::DatabaseConnection,
    host: &str,
    application_id: Option<&str>,
    compose_id: Option<&str>,
) -> Result<(), ApiError> {
    use oxploy_jobs::host_claim::{host_taken, organization_of_target};
    let Some(organization) = organization_of_target(db, application_id, compose_id).await? else {
        return Ok(());
    };
    match host_taken(db, host, &organization).await? {
        Some(taken) => Err(ApiError::Conflict(taken.to_string())),
        None => Ok(()),
    }
}

/// Create a domain row and apply it to the live proxy config.
///
/// The import of a discovered router takes this path too (PRX-021), so an
/// imported host is checked, stored and written exactly as one an admin
/// creates. The check of who asks is the caller's.
pub(crate) async fn create_domain_row(
    state: &AppState,
    body: CreateDomainRequest,
) -> Result<DomainResponse, ApiError> {
    validate_domain_shape(
        Some(&body.host),
        body.path.as_deref(),
        body.custom_entrypoint.as_deref(),
        Some(&body.certificate_type),
    )?;

    if body.application_id.is_none() && body.compose_id.is_none() {
        return Err(ApiError::BadRequest("applicationId or composeId is required".into()));
    }

    let cert_type = parse_certificate_type(&body.certificate_type)?;
    let certificate_id = named_id(body.certificate_id.as_deref());
    if let Some(id) = certificate_id {
        require_named_certificate(
            &state.db,
            body.application_id.as_deref(),
            &body.certificate_type,
            id,
        )
        .await?;
    }

    proxy_sync::require_domain_supported(
        &state.db,
        body.application_id.as_deref(),
        &options_of(
            body.host.trim(),
            body.https,
            body.path.as_deref(),
            body.strip_path,
            body.internal_path.as_deref(),
            &body.certificate_type,
            certificate_id,
            body.custom_cert_resolver.as_deref(),
            body.custom_entrypoint.as_deref(),
            body.middlewares.len(),
            body.forward_auth_enabled,
        ),
    )
    .await?;
    if body.forward_auth_enabled {
        proxy_sync::require_forward_auth_deployed(&state.db, body.application_id.as_deref())
            .await?;
    }

    refuse_taken_host(
        &state.db,
        &body.host,
        body.application_id.as_deref(),
        body.compose_id.as_deref(),
    )
    .await?;

    let domain_model = oxploy_infra::db::services::infra::create_domain(
        &state.db,
        body.host.trim().to_owned(),
        body.https,
        cert_type,
    )
    .await?;

    let mut active: oxploy_infra::db::entities::domain::ActiveModel = domain_model.into();
    active.application_id = Set(body.application_id);
    active.compose_id = Set(body.compose_id);
    active.port = Set(body.port);
    active.path = Set(body.path.filter(|p| !p.is_empty()));
    active.service_name = Set(body.service_name.filter(|s| !s.is_empty()));
    active.custom_entrypoint = Set(body.custom_entrypoint.filter(|e| !e.is_empty()));
    active.internal_path = Set(body.internal_path.filter(|p| !p.is_empty()));
    active.strip_path = Set(body.strip_path);
    active.middlewares = Set(if body.middlewares.is_empty() {
        None
    } else {
        Some(serde_json::json!(body.middlewares))
    });
    active.custom_cert_resolver = Set(body.custom_cert_resolver.filter(|r| !r.is_empty()));
    active.certificate_id = Set(certificate_id.map(str::to_owned));
    active.enabled = Set(body.enabled);
    active.preview_deployment_id = Set(body.preview_deployment_id);
    active.forward_auth_enabled = Set(body.forward_auth_enabled);
    let domain = active.update(&state.db).await?;

    // The routes make the proxy ask for a certificate: resolve the host
    // before they are written (DOM-008).
    let dns_check = domain_dns_check(&state.db, &domain).await;

    // A zone of a DNS provider may cover the host: make its record there.
    let managed_dns = super::managed_dns::ensure_domain_record(state, &domain).await;

    if let Some(app_id) = &domain.application_id {
        proxy_sync::sync_application_proxy(&state.db, app_id, &state.config.data_dir).await;
    }

    let mut response = DomainResponse::from(domain);
    response.dns_check = dns_check;
    response.managed_dns = managed_dns;
    tracing::info!(host = %response.host, "domain created");
    Ok(response)
}

/// Whether a change to a domain reaches the proxy only through a redeploy.
///
/// A compose domain is: it is routed by labels written when its compose is
/// deployed. An application is routed by files on both runtimes (PRX-024),
/// which its sync writes.
fn change_needs_redeploy(domain: &oxploy_infra::db::entities::domain::Model) -> bool {
    domain.compose_id.is_some()
}

/// `POST /domains/{id}/toggle`: switch a domain on or off and apply it to the
/// live proxy config (DOM-007).
///
/// A disabled domain gets no route, so the proxy answers `404` on it, and it
/// is served again as it was once it is enabled. The answer says when a
/// redeploy is needed for the change to reach the proxy.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/domains/{id}/toggle",
    operation_id = "domain_toggle_domain",
    tag = "domain",
    params(("id" = String, Path)),
    responses((status = OK, body = DomainResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn toggle_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DomainResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Domain)?;
    let existing = domain_for(&auth, &state.db, &id, Action::Update).await?;

    // Read before the row is written, so a lookup that fails changes nothing.
    let requires_redeploy = change_needs_redeploy(&existing);
    let enabled = !existing.enabled;
    let mut active: oxploy_infra::db::entities::domain::ActiveModel = existing.into();
    active.enabled = Set(enabled);
    let domain = active.update(&state.db).await?;

    // Enabled, the domain's routes make the proxy ask for a certificate
    // again: resolve the host before they are written (DOM-008).
    let dns_check = domain_dns_check(&state.db, &domain).await;

    if let Some(app_id) = &domain.application_id {
        proxy_sync::sync_application_proxy(&state.db, app_id, &state.config.data_dir).await;
    }
    let mut response = DomainResponse::from(domain);
    response.requires_redeploy = requires_redeploy;
    response.dns_check = dns_check;
    tracing::info!(host = %response.host, enabled = response.enabled, "domain toggled");
    Ok(Json(response))
}

/// `POST /domains/{id}/primary`: make a domain the primary one of what it
/// belongs to, to which every other domain of it sends its requests with a
/// permanent redirect, path and query kept (DOM-018).
///
/// The domain that was primary stops being it: there is at most one. A
/// disabled domain cannot be primary, as it has no route to send anything
/// to, and neither can a wildcard host, which stands for many names; both are
/// refused with `422` and change nothing.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/domains/{id}/primary",
    operation_id = "domain_set_primary_domain",
    tag = "domain",
    params(("id" = String, Path)),
    responses((status = OK, body = DomainResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_primary_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DomainResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Domain)?;
    let domain = domain_for(&auth, &state.db, &id, Action::Update).await?;
    let refused = |field: &str, reason: &str| ApiError::Validation {
        fields: std::collections::HashMap::from([(field.to_owned(), vec![reason.to_owned()])]),
    };
    if !domain.enabled {
        return Err(refused(
            "enabled",
            "a disabled domain has no route: enable this one before making it primary",
        ));
    }
    if domain.host.starts_with("*.") {
        return Err(refused(
            "host",
            "a wildcard host stands for many names and cannot be the one the others send to",
        ));
    }
    // Read before the rows are written, so a lookup that fails changes nothing.
    let requires_redeploy = change_needs_redeploy(&domain);

    let txn = state.db.begin().await?;
    use sea_orm::sea_query::Expr;
    let mut others = domain::Entity::update_many()
        .col_expr(domain::Column::IsPrimary, Expr::value(false))
        .filter(domain::Column::DomainId.ne(&domain.domain_id));
    if let Some(app_id) = &domain.application_id {
        others = others.filter(domain::Column::ApplicationId.eq(app_id));
    } else if let Some(compose_id) = &domain.compose_id {
        others = others.filter(domain::Column::ComposeId.eq(compose_id));
    }
    others.exec(&txn).await?;
    let mut active: domain::ActiveModel = domain.into();
    active.is_primary = Set(true);
    let domain = active.update(&txn).await?;
    txn.commit().await?;

    if let Some(app_id) = &domain.application_id {
        proxy_sync::sync_application_proxy(&state.db, app_id, &state.config.data_dir).await;
    }
    let mut response = DomainResponse::from(domain);
    response.requires_redeploy = requires_redeploy;
    tracing::info!(host = %response.host, "domain made primary");
    Ok(Json(response))
}

/// `DELETE /domains/{id}/primary`: stop sending the other domains of what
/// this one belongs to here. Each is served again as its own row says.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/domains/{id}/primary",
    operation_id = "domain_unset_primary_domain",
    tag = "domain",
    params(("id" = String, Path)),
    responses((status = OK, body = DomainResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn unset_primary_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DomainResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Domain)?;
    let domain = domain_for(&auth, &state.db, &id, Action::Update).await?;
    if !domain.is_primary {
        return Ok(Json(DomainResponse::from(domain)));
    }
    let requires_redeploy = change_needs_redeploy(&domain);
    let mut active: domain::ActiveModel = domain.into();
    active.is_primary = Set(false);
    let domain = active.update(&state.db).await?;
    if let Some(app_id) = &domain.application_id {
        proxy_sync::sync_application_proxy(&state.db, app_id, &state.config.data_dir).await;
    }
    let mut response = DomainResponse::from(domain);
    response.requires_redeploy = requires_redeploy;
    tracing::info!(host = %response.host, "domain no longer primary");
    Ok(Json(response))
}

/// Request body for updating a domain (all fields optional).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateDomainRequest {
    pub host: Option<String>,
    pub https: Option<bool>,
    pub port: Option<i32>,
    pub path: Option<String>,
    pub certificate_type: Option<String>,
    /// The uploaded certificate the domain is served with, by the id of its
    /// row (PRX-023). Empty removes it. It goes with certificate type
    /// `custom`: an uploaded certificate is served to no other domain.
    pub certificate_id: Option<String>,
    pub service_name: Option<String>,
    pub custom_entrypoint: Option<String>,
    pub internal_path: Option<String>,
    pub strip_path: Option<bool>,
    pub middlewares: Option<Vec<String>>,
    pub custom_cert_resolver: Option<String>,
    pub enabled: Option<bool>,
    pub forward_auth_enabled: Option<bool>,
}

/// Update a domain by ID and apply the change to the live proxy config
/// (toggleEnable is `{"enabled": false}` here).
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/domains/{id}",
    operation_id = "domain_update_domain",
    tag = "domain",
    params(("id" = String, Path)),
    request_body = UpdateDomainRequest,
    responses((status = OK, body = DomainResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateDomainRequest>,
) -> Result<Json<DomainResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Domain)?;
    let existing = domain_for(&auth, &state.db, &id, Action::Update).await?;

    if let Some(id) = named_id(body.certificate_id.as_deref()) {
        require_own_certificate(&auth, &state.db, id).await?;
    }

    validate_domain_shape(
        body.host.as_deref(),
        body.path.as_deref(),
        body.custom_entrypoint.as_deref(),
        body.certificate_type.as_deref(),
    )?;

    // An option the proxy of the application's server cannot honour is
    // refused before the row is written (D-08), so the stored domain and the
    // live config never disagree.
    let existing_type = certificate_name(existing.certificate_type);
    let certificate_type = body.certificate_type.as_deref().unwrap_or(existing_type.as_str());
    let certificate_id = match body.certificate_id.as_deref() {
        Some(raw) => named_id(Some(raw)),
        None => existing.certificate_id.as_deref(),
    };
    if let Some(id) = certificate_id {
        require_named_certificate(
            &state.db,
            existing.application_id.as_deref(),
            certificate_type,
            id,
        )
        .await?;
    }
    let existing_middlewares =
        proxy_sync::parse_domain_middlewares(existing.middlewares.as_ref()).unwrap_or_default();
    proxy_sync::require_domain_supported(
        &state.db,
        existing.application_id.as_deref(),
        &options_of(
            body.host.as_deref().map_or(existing.host.as_str(), str::trim),
            body.https.unwrap_or(existing.https),
            body.path.as_deref().or(existing.path.as_deref()),
            body.strip_path.unwrap_or(existing.strip_path),
            body.internal_path.as_deref().or(existing.internal_path.as_deref()),
            certificate_type,
            certificate_id,
            body.custom_cert_resolver.as_deref().or(existing.custom_cert_resolver.as_deref()),
            body.custom_entrypoint.as_deref().or(existing.custom_entrypoint.as_deref()),
            body.middlewares.as_ref().map_or(existing_middlewares.len(), Vec::len),
            body.forward_auth_enabled.unwrap_or(existing.forward_auth_enabled),
        ),
    )
    .await?;
    if body.forward_auth_enabled.unwrap_or(existing.forward_auth_enabled) {
        proxy_sync::require_forward_auth_deployed(&state.db, existing.application_id.as_deref())
            .await?;
    }

    if let Some(host) = body.host.as_deref() {
        refuse_taken_host(
            &state.db,
            host,
            existing.application_id.as_deref(),
            existing.compose_id.as_deref(),
        )
        .await?;
    }

    let mut active: oxploy_infra::db::entities::domain::ActiveModel = existing.clone().into();
    if let Some(host) = body.host {
        active.host = Set(host.trim().to_owned());
    }
    if let Some(https) = body.https {
        active.https = Set(https);
    }
    if let Some(port) = body.port {
        active.port = Set(Some(port));
    }
    if let Some(path) = body.path {
        active.path = Set(proxy_sync::non_empty(path));
    }
    if let Some(ct) = body.certificate_type {
        active.certificate_type = Set(parse_certificate_type(&ct)?);
    }
    if let Some(id) = body.certificate_id.as_deref() {
        active.certificate_id = Set(named_id(Some(id)).map(str::to_owned));
    }
    if let Some(sn) = body.service_name {
        active.service_name = Set(proxy_sync::non_empty(sn));
    }
    if let Some(ep) = body.custom_entrypoint {
        active.custom_entrypoint = Set(proxy_sync::non_empty(ep));
    }
    if let Some(ip) = body.internal_path {
        active.internal_path = Set(proxy_sync::non_empty(ip));
    }
    if let Some(strip) = body.strip_path {
        active.strip_path = Set(strip);
    }
    if let Some(mws) = body.middlewares {
        active.middlewares = Set(if mws.is_empty() { None } else { Some(serde_json::json!(mws)) });
    }
    if let Some(resolver) = body.custom_cert_resolver {
        active.custom_cert_resolver = Set(proxy_sync::non_empty(resolver));
    }
    if let Some(enabled) = body.enabled {
        active.enabled = Set(enabled);
    }
    if let Some(fa) = body.forward_auth_enabled {
        active.forward_auth_enabled = Set(fa);
    }

    let domain = active.update(&state.db).await?;

    // The routes make the proxy ask for a certificate: resolve the host
    // before they are written (DOM-008).
    let dns_check = domain_dns_check(&state.db, &domain).await;

    // A changed host is made at the DNS provider of its zone, and the old one
    // released.
    let host_changed =
        ManagedDns::skipped(&existing.host, "").host != ManagedDns::skipped(&domain.host, "").host;
    let managed_dns = if host_changed {
        super::managed_dns::ensure_domain_record(&state, &domain).await.or(
            super::managed_dns::release_domain_record(
                &state,
                Some(&domain.domain_id),
                &existing.host,
            )
            .await,
        )
    } else {
        None
    };

    if let Some(app_id) = &domain.application_id {
        proxy_sync::sync_application_proxy(&state.db, app_id, &state.config.data_dir).await;
    }

    let mut response = DomainResponse::from(domain);
    response.dns_check = dns_check;
    response.managed_dns = managed_dns;
    Ok(Json(response))
}

// ---------------------------------------------------------------------------
// traefik.me domains (task 3)
// ---------------------------------------------------------------------------

/// Generate a `{appName}-{hash}-{slugIp}.sslip.io` domain.
///
/// Maps to: `dokploy/packages/server/src/templates/index.ts`
/// `generateRandomDomain` + `services/domain.ts generateTraefikMeDomain`.
pub fn generate_traefik_me_domain(app_name: &str, server_ip: &str) -> String {
    use rand::RngCore as _;
    let mut bytes = [0u8; 3];
    rand::rng().fill_bytes(&mut bytes);
    let hash: String = hex::encode(bytes);
    let effective_ip = if server_ip.is_empty() { "127.0.0.1" } else { server_ip };
    let slug_ip = effective_ip.replace(['.', ':'], "-");
    let truncated: String = app_name.chars().take(40).collect();
    format!("{truncated}-{hash}-{slug_ip}.sslip.io")
}

/// The label a name gets in a generated domain: lowercase, letters, digits
/// and `-` only, 40 characters at most, and `app` when nothing is left.
#[must_use]
pub fn domain_label(name: &str) -> String {
    let mut label = String::new();
    for c in name.chars() {
        let c = if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' };
        if c == '-' && (label.is_empty() || label.ends_with('-')) {
            continue;
        }
        label.push(c);
    }
    let label: String = label.chars().take(40).collect();
    let label = label.trim_end_matches('-');
    if label.is_empty() { "app".to_owned() } else { label.to_owned() }
}

/// Generate `{name}-{hash}.{wildcard}` under the wildcard domain of a server
/// (DOM-013). The hash keeps two applications of one name apart.
pub fn generate_wildcard_domain(app_name: &str, wildcard_domain: &str) -> String {
    use rand::RngCore as _;
    let mut bytes = [0u8; 3];
    rand::rng().fill_bytes(&mut bytes);
    format!("{}-{}.{}", domain_label(app_name), hex::encode(bytes), wildcard_domain)
}

/// Whether traefik.me (sslip.io) domain generation is available.
///
/// Disabled explicitly via `OXPLOY_DISABLE_TRAEFIK_ME=true`; otherwise
/// available when the web-server settings carry a server IP (or in dev).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/domains/traefik-me/can-generate",
    operation_id = "domain_can_generate_traefik_me_domains",
    tag = "domain",
    responses((status = OK, body = CanGenerateTraefikMeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn can_generate_traefik_me_domains(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<CanGenerateTraefikMeResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Domain)?;
    let disabled =
        std::env::var("OXPLOY_DISABLE_TRAEFIK_ME").is_ok_and(|v| v.eq_ignore_ascii_case("true"));
    // Generation falls back to 127.0.0.1 when no server IP is configured, so
    // availability is only gated by the explicit kill-switch.
    let _ = state;
    Ok(Json(CanGenerateTraefikMeResponse { can_generate: !disabled }))
}

/// Request body for traefik.me domain generation.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct GenerateTraefikMeRequest {
    pub app_name: String,
    pub server_id: Option<String>,
}

/// Generate a default domain for an app (DOM-013).
///
/// A server with a wildcard domain of its own generates
/// `{name}-{hash}.{wildcard_domain}` under it; without one, the generator
/// falls back to the traefik.me (sslip.io) domain scoped to the server's IP
/// address. The answer says which of the two it was in `source`: `server` or
/// `default`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/domains/traefik-me/generate",
    operation_id = "domain_generate_traefik_me_domain_route",
    tag = "domain",
    request_body = GenerateTraefikMeRequest,
    responses((status = OK, body = GenerateTraefikMeResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn generate_traefik_me_domain_route(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<GenerateTraefikMeRequest>,
) -> Result<Json<GenerateTraefikMeResponse>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Domain)?;
    if body.app_name.trim().is_empty() {
        return Err(ApiError::BadRequest("appName is required".into()));
    }

    if let Some(server_id) = body.server_id.as_deref().filter(|id| !id.is_empty()) {
        super::ownership::server(&auth, &state.db, server_id).await?;
    }

    let server_ip = if let Some(server_id) = &body.server_id {
        oxploy_infra::db::services::core::find_server_by_id(&state.db, server_id)
            .await?
            .map_or_default(|s| s.ip_address)
    } else {
        oxploy_infra::db::entities::web_server_settings::Entity::find()
            .one(&state.db)
            .await
            .ok()
            .flatten()
            .and_then(|s| s.server_ip)
            .unwrap_or_default()
    };

    let wildcard_domain =
        oxploy_jobs::proxy_routes::wildcard_domain_for_server(&state.db, body.server_id.as_deref())
            .await;
    let source = if wildcard_domain.is_some() { "server" } else { "default" };
    let domain = match &wildcard_domain {
        Some(wildcard) => generate_wildcard_domain(body.app_name.trim(), wildcard),
        None => generate_traefik_me_domain(body.app_name.trim(), &server_ip),
    };
    Ok(Json(GenerateTraefikMeResponse { domain, source: source.to_owned(), wildcard_domain }))
}

/// Query for host validation.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ValidateDomainQuery {
    pub host: String,
}

/// Validate a domain host (RFC-ish shape + Traefik rule injection guard).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/domains/validate",
    operation_id = "domain_validate_domain",
    tag = "domain",
    params(ValidateDomainQuery),
    responses((status = OK, body = ValidateDomainResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn validate_domain(
    _auth: AuthUser,
    Query(query): Query<ValidateDomainQuery>,
) -> Result<Json<ValidateDomainResponse>, ApiError> {
    match validate_host(&query.host) {
        Ok(()) => Ok(Json(ValidateDomainResponse {
            valid: true,
            host: Some(query.host.trim().to_owned()),
            reason: None,
        })),
        Err(e) => {
            let detail = match &e {
                ApiError::BadRequest(msg) => msg.clone(),
                other => format!("{other:?}"),
            };
            Ok(Json(ValidateDomainResponse { valid: false, host: None, reason: Some(detail) }))
        }
    }
}

/// Response body for the CDN detection endpoint.
#[derive(Debug, Serialize, utoipa::ToSchema)]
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
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct DetectCdnQuery {
    /// IPv4 address to check.
    pub ip: String,
}

/// Detect whether an IP address belongs to a known CDN provider.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/domains/detect-cdn",
    operation_id = "domain_detect_cdn_provider",
    tag = "domain",
    params(DetectCdnQuery),
    responses((status = OK, body = DetectCdnResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_response() -> DomainResponse {
        DomainResponse {
            id: "01JABCDEF0123456789ABCDEF".into(),
            host: "app.example.com".into(),
            https: true,
            port: Some(443),
            path: Some("/api".into()),
            service_name: Some("web".into()),
            custom_entrypoint: None,
            internal_path: None,
            strip_path: false,
            middlewares: vec![],
            custom_cert_resolver: None,
            enabled: true,
            forward_auth_enabled: false,
            unique_config_key: None,
            application_id: Some("app-id-1".into()),
            compose_id: None,
            preview_deployment_id: None,
            certificate_type: "letsencrypt".into(),
            is_primary: false,
            certificate_id: None,
            delivery_profile: "direct".into(),
            delivery_connector: None,
            delivery_upstream: None,
            requires_redeploy: false,
            dns_check: None,
            managed_dns: None,
        }
    }

    #[test]
    fn test_domain_response_serialize_full() {
        let resp = sample_response();
        let json = serde_json::to_value(&resp).expect("serialize DomainResponse");
        assert_eq!(json["host"], "app.example.com");
        assert_eq!(json["https"], true);
        assert_eq!(json["port"], 443);
        assert_eq!(json["path"], "/api");
        assert_eq!(json["service_name"], "web");
        assert_eq!(json["application_id"], "app-id-1");
        assert_eq!(json["certificate_type"], "letsencrypt");
        assert_eq!(json["enabled"], true);
        assert_eq!(json["requires_redeploy"], false);
    }

    #[test]
    fn test_domain_response_compose_requires_redeploy() {
        let mut resp = sample_response();
        resp.compose_id = Some("cmp-1".into());
        resp.application_id = None;
        resp.requires_redeploy = true;
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["requires_redeploy"], true);
    }

    #[test]
    fn test_create_domain_request_deserialize_minimal() {
        let raw = r#"{"host":"app.example.com","application_id":"app-1"}"#;
        let req: CreateDomainRequest = serde_json::from_str(raw).expect("deserialize minimal");
        assert_eq!(req.host, "app.example.com");
        assert!(!req.https);
        assert_eq!(req.certificate_type, "none");
        assert!(req.enabled); // default true
        assert_eq!(req.middlewares, [] as [std::string::String; 0]);
        assert!(!req.strip_path);
    }

    #[test]
    fn test_create_domain_request_deserialize_full() {
        let raw = r#"{
            "host":"*.example.com",
            "https":true,
            "port":8443,
            "path":"/v2",
            "certificate_type":"custom",
            "application_id":"app-1",
            "service_name":"web",
            "custom_entrypoint":"custom-ep",
            "internal_path":"/internal",
            "strip_path":true,
            "middlewares":["mw-1"],
            "custom_cert_resolver":"res-1",
            "enabled":false
        }"#;
        let req: CreateDomainRequest = serde_json::from_str(raw).expect("deserialize full");
        assert_eq!(req.host, "*.example.com");
        assert!(req.https);
        assert_eq!(req.port, Some(8443));
        assert_eq!(req.path.as_deref(), Some("/v2"));
        assert_eq!(req.service_name.as_deref(), Some("web"));
        assert_eq!(req.custom_entrypoint.as_deref(), Some("custom-ep"));
        assert_eq!(req.internal_path.as_deref(), Some("/internal"));
        assert!(req.strip_path);
        assert_eq!(req.middlewares, vec!["mw-1"]);
        assert_eq!(req.custom_cert_resolver.as_deref(), Some("res-1"));
        assert!(!req.enabled);
    }

    #[test]
    fn test_update_domain_request_partial() {
        let raw = r#"{"enabled":false}"#;
        let req: UpdateDomainRequest = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.enabled, Some(false));
        assert!(req.host.is_none());
    }

    #[test]
    fn test_validate_domain_shape_rejects_backtick_host() {
        assert!(validate_domain_shape(Some("a`b.com"), None, None, None).is_err());
        assert!(validate_domain_shape(Some("ok.com"), Some("/bad`path"), None, None).is_err());
        assert!(validate_domain_shape(Some("ok.com"), None, Some("bad ep"), None).is_err());
        assert!(validate_domain_shape(Some("ok.com"), None, None, Some("bogus")).is_err());
        assert!(validate_domain_shape(Some("ok.com"), None, None, Some("custom")).is_ok());
    }

    #[test]
    fn test_parse_certificate_type() {
        assert!(matches!(
            parse_certificate_type("letsencrypt").unwrap(),
            oxploy_infra::db::entities::enums::CertificateType::Letsencrypt
        ));
        assert!(parse_certificate_type("bogus").is_err());
    }

    #[test]
    fn test_generate_traefik_me_domain_shape() {
        let d = generate_traefik_me_domain("myapp", "192.168.1.10");
        assert!(d.starts_with("myapp-"));
        assert!(d.ends_with("-192-168-1-10.sslip.io"));
        let d2 = generate_traefik_me_domain("myapp", "");
        assert!(d2.ends_with("-127-0-0-1.sslip.io"));
        // long names truncated to 40 chars
        let long = "x".repeat(60);
        let d3 = generate_traefik_me_domain(&long, "1.2.3.4");
        assert!(d3.starts_with(&"x".repeat(40)));
    }

    #[test]
    fn test_list_domains_query_deserialize_compose() {
        let raw = r#"{"compose_id":"cmp-1","page":2}"#;
        let req: ListDomainsQuery = serde_json::from_str(raw).expect("deserialize");
        assert_eq!(req.compose_id.as_deref(), Some("cmp-1"));
        assert!(req.application_id.is_none());
    }

    #[test]
    fn test_detect_cdn_query_deserialize() {
        let req: DetectCdnQuery = serde_json::from_str(r#"{"ip":"1.1.1.1"}"#).unwrap();
        assert_eq!(req.ip, "1.1.1.1");
    }

    #[test]
    fn test_detect_cdn_response_serialize() {
        let resp = DetectCdnResponse {
            provider: CdnProvider::Cloudflare,
            display_name: "Cloudflare".into(),
            warning_message: "behind CF".into(),
            is_cdn: true,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["provider"], "cloudflare");
        assert_eq!(json["is_cdn"], true);
    }
}
