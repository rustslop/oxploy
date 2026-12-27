//! The panel's own addresses (DOM-015, DOM-017), and the ask endpoint of
//! on-demand TLS (DOM-016).
//!
//! The proxy of the local host routes the panel itself: at the nip.io name of
//! the server's address until it has a domain, at that domain from then on,
//! and at the addresses it was reached at before until an admin removes them,
//! so a domain that does not resolve yet cannot lock anybody out. A panel
//! that is given a domain gets its DNS record where a zone of a configured
//! DNS provider covers it, as a saved domain does.
//!
//! The certificate type the settings name says with which certificate an
//! address is served over HTTPS (DOM-020). `none` names none, so the panel is
//! then served over plain HTTP. An uploaded certificate is served as a
//! domain's is (DOM-021): the settings name it by the id of its row, which a
//! Caddy site block needs, and Traefik chooses by the names the certificate
//! covers.
//!
//! On-demand TLS is Caddy's: a proxy that gets a certificate at the handshake
//! asks `GET /tls/ask?domain=<host>` first, and gets a certificate only for a
//! host this panel knows. Traefik asks for nothing on demand.

#![allow(missing_docs)]

use std::collections::HashMap;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::domain::{
    certificate_name, parse_certificate_type, require_certificate_on_server,
};
use crate::routers::proxy_sync::{non_empty, validate_host};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use oxploy_domain::managed_dns::{ManagedDns, normalize_host};
use oxploy_domain::panel_domain::{
    nip_io_host, on_demand_allowed, panel_addresses, parse_stored_addresses,
};
use oxploy_infra::db::entities::enums::CertificateType;
use oxploy_jobs::proxy_routes::{
    attach_panel_container, panel_serving, panel_serving_of, proxy_type_for_server,
    write_panel_routes,
};
use oxploy_proxy::ProxyType;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::{instrument, warn};

/// Where the panel answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PanelDomain {
    /// The panel's own domain, when it has one.
    pub host: Option<String>,
    /// Whether the panel is served over HTTPS: the settings ask for it, and
    /// name a certificate type other than `none` (DOM-020).
    pub https: bool,
    /// Every address the proxy routes to the panel, its own domain first and
    /// the ones it was reached at before after it.
    pub addresses: Vec<String>,
    /// The nip.io name of the server's address, which the panel is offered at
    /// while it has no domain (DOM-015). `None` without an IPv4 address.
    pub nip_io: Option<String>,
    /// The proxy of the local host, which routes the panel. Nothing is
    /// written for `none`.
    pub proxy_type: ProxyType,
    /// The certificate type the panel is served with: `letsencrypt`, `none`
    /// or `custom` (DOM-020).
    pub certificate_type: String,
    /// The uploaded certificate the panel is served with, by the id of its
    /// row, when `certificate_type` is `custom` and the settings name one
    /// (DOM-021).
    pub certificate_id: Option<String>,
    /// Why the proxy does not route the panel, when it could not be made to.
    pub error: Option<String>,
    /// What became of the DNS record of the host at the DNS provider whose
    /// zone covers it, on a move and on a removal. `None` when no zone does.
    pub managed_dns: Option<ManagedDns>,
}

/// The settings row of the local host, and the addresses it keeps for the
/// panel: `None` where it keeps none.
type Stored = (Option<oxploy_infra::db::entities::web_server_settings::Model>, Option<Vec<String>>);

async fn stored(state: &AppState) -> Result<Stored, ApiError> {
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let addresses = settings
        .as_ref()
        .and_then(|s| s.panel_domains.as_ref())
        .map(|value| parse_stored_addresses(Some(value)));
    Ok((settings, addresses))
}

/// The addresses the proxy routes the panel to, as the settings leave them.
fn addresses_of(settings: &Stored) -> Vec<String> {
    panel_addresses(
        settings.1.as_deref(),
        settings.0.as_ref().and_then(|s| s.host.as_deref()),
        settings.0.as_ref().and_then(|s| s.server_ip.as_deref()),
    )
}

/// What the panel answers at after a change, with what that change did.
async fn after(
    state: &AppState,
    managed_dns: Option<ManagedDns>,
    error: Option<String>,
) -> Result<PanelDomain, ApiError> {
    let settings = stored(state).await?;
    let serving = panel_serving_of(settings.0.as_ref());
    let (host, server_ip) =
        settings.0.as_ref().map_or((None, None), |s| (s.host.as_deref(), s.server_ip.as_deref()));
    Ok(PanelDomain {
        host: host.map(normalize_host).filter(|host| !host.is_empty()),
        https: serving.certificate().is_some(),
        addresses: addresses_of(&settings),
        nip_io: server_ip.and_then(nip_io_host),
        proxy_type: proxy_type_for_server(&state.db, None).await,
        certificate_type: certificate_name(serving.certificate_type),
        certificate_id: serving.certificate_id.clone(),
        error,
        managed_dns,
    })
}

/// Make the proxy of the local host route the panel at its addresses again,
/// after they or the panel's domain changed. The panel's container is joined
/// to the shared network first, where the proxy reaches it.
pub(crate) async fn sync_panel_routes(state: &AppState) -> Result<(), ApiError> {
    let ctx = state
        .resolve_server(None)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to resolve the local server: {e}")))?;
    if let Err(e) = attach_panel_container(ctx.docker()).await {
        warn!(error = %e, "the panel's container could not be joined to the shared network");
    }
    let result = write_panel_routes(&state.db, &ctx, &state.config.data_dir).await;
    ctx.close().await;
    result
        .map(|_| ())
        .map_err(|e| ApiError::Internal(format!("failed to write the panel's routes: {e}")))
}

/// `GET /settings/panel-domain`: where the panel answers, and the nip.io name
/// it is offered at while it has no domain (DOM-015).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/panel-domain",
    operation_id = "panel_domain_get_panel_domain",
    tag = "panel_domain",
    responses((status = OK, body = PanelDomain)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_panel_domain(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<PanelDomain>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    Ok(Json(after(&state, None, None).await?))
}

/// Request body for moving the panel to a domain.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct MovePanelDomainRequest {
    /// The domain the panel is moved to: a hostname, without a scheme, a
    /// port or a wildcard.
    pub host: String,
    /// Whether the panel is served over HTTPS from now on. Unchanged when
    /// left out.
    pub https: Option<bool>,
    /// The certificate an address is served with over HTTPS (DOM-020):
    /// `letsencrypt`, `none` or `custom`. `none` names none, so the panel is
    /// served over plain HTTP. Unchanged when left out.
    pub certificate_type: Option<String>,
    /// The uploaded certificate an address is served with over HTTPS, by the
    /// id of its row (DOM-021). It goes with certificate type `custom`, which
    /// Caddy serves only to a site that names one. Unchanged when left out;
    /// empty removes it.
    pub certificate_id: Option<String>,
    /// Whether to make the DNS record of the host at a DNS provider whose
    /// zone covers it (DOM-017). On unless `false`.
    #[serde(default = "default_true")]
    pub create_dns_record: bool,
}

const fn default_true() -> bool {
    true
}

/// The domain the panel is given, as [`move_panel_domain`] and `PATCH
/// /settings` take it (DOM-017): normalized, or `422` on `host` for anything
/// but one hostname.
pub(crate) fn checked_host(raw: &str) -> Result<String, ApiError> {
    let host = normalize_host(raw);
    let invalid = |reason: String| ApiError::Validation {
        fields: HashMap::from([("host".to_owned(), vec![reason])]),
    };
    if host.starts_with("*.") {
        return Err(invalid("the panel needs one domain, not a wildcard".to_owned()));
    }
    if let Err(e) = validate_host(&host) {
        let reason = match e {
            ApiError::BadRequest(message) => message,
            other => format!("{other:?}"),
        };
        return Err(invalid(format!(
            "'{}' is not a domain: {reason}. Give a hostname such as panel.example.com, without a scheme or a port",
            raw.trim()
        )));
    }
    Ok(host)
}

/// The addresses the panel answers at once it is given `host`: that one
/// first, then every address it answered at before, which stays until an
/// admin removes it (DOM-017).
pub(crate) fn addresses_with_host(previous: Vec<String>, host: &str) -> Vec<String> {
    let mut addresses = vec![host.to_owned()];
    addresses.extend(previous.into_iter().filter(|address| address != host));
    addresses
}

/// Refuse, with `422` on `field`, a panel that Caddy would serve over HTTPS
/// with an uploaded certificate that is not named (DOM-021), which its site
/// blocks cannot do; `fix` says how a client avoids it.
pub(crate) async fn require_caddy_certificate(
    db: &DatabaseConnection,
    https: bool,
    certificate_type: CertificateType,
    certificate_id: Option<&str>,
    field: &str,
    fix: &str,
) -> Result<(), ApiError> {
    if !https || certificate_type != CertificateType::Custom || certificate_id.is_some() {
        return Ok(());
    }
    if proxy_type_for_server(db, None).await != ProxyType::Caddy {
        return Ok(());
    }
    Err(ApiError::Validation {
        fields: HashMap::from([(
            field.to_owned(),
            vec![format!(
                "caddy serves an uploaded certificate only to a site that names it, and the panel names none: {fix}"
            )],
        )]),
    })
}

/// Move the panel to a domain (DOM-017).
///
/// The addresses the panel answered at before stay, so it keeps working
/// while the new domain does not resolve yet; each goes when an admin removes
/// it. A zone of a configured DNS provider that covers the new host gets the
/// record that points it at the server. The certificate type and the uploaded
/// certificate sent are stored with the domain (DOM-020, DOM-021), and the
/// panel's routes are written again from them.
pub(crate) async fn move_panel_domain(
    state: &AppState,
    body: MovePanelDomainRequest,
) -> Result<PanelDomain, ApiError> {
    let host = checked_host(&body.host)?;
    let named_type = match &body.certificate_type {
        Some(raw) => Some(parse_certificate_type(raw)?),
        None => None,
    };

    let settings = stored(state).await?;
    // What the panel is left with: the certificate type and the uploaded
    // certificate the request names, else the ones the settings hold.
    let certificate_type = named_type.unwrap_or_else(|| {
        settings.0.as_ref().map_or(CertificateType::None, |s| s.certificate_type)
    });
    let named_certificate = body.certificate_id.is_some();
    let certificate_id = match body.certificate_id {
        Some(raw) => non_empty(raw),
        None => {
            settings.0.as_ref().and_then(|s| s.certificate_id.clone()).filter(|id| !id.is_empty())
        }
    };
    // The uploaded certificate the panel names is checked as a domain's is
    // (PRX-023): it goes with certificate type `custom`, the row exists, and
    // its files are on the local host, where the proxy reads them.
    if let Some(id) = certificate_id.as_deref() {
        require_certificate_on_server(&state.db, None, &certificate_name(certificate_type), id)
            .await?;
    }
    // Caddy serves an uploaded certificate only to a site that names it
    // (PRX-023). The panel served over plain HTTP is served no certificate,
    // so it names none.
    require_caddy_certificate(
        &state.db,
        body.https.unwrap_or_else(|| settings.0.as_ref().is_some_and(|s| s.https)),
        certificate_type,
        certificate_id.as_deref(),
        "certificate_id",
        "name one with certificate_id, or use letsencrypt or none",
    )
    .await?;
    let previous = addresses_of(&settings);
    let creating = settings.0.is_none();
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = match settings.0
    {
        Some(model) => model.into(),
        None => oxploy_infra::db::entities::web_server_settings::ActiveModel {
            id: Set("default".to_owned()),
            ..Default::default()
        },
    };
    let addresses = addresses_with_host(previous, &host);
    active.host = Set(Some(host.clone()));
    if let Some(https) = body.https {
        active.https = Set(https);
    }
    if let Some(certificate_type) = named_type {
        active.certificate_type = Set(certificate_type);
    }
    if named_certificate {
        active.certificate_id = Set(certificate_id);
    }
    active.panel_domains = Set(Some(serde_json::json!(addresses)));
    if creating {
        active.insert(&state.db).await?;
    } else {
        active.update(&state.db).await?;
    }
    tracing::info!(host = %host, addresses = addresses.len(), "the panel was moved to a domain");

    let managed_dns = if body.create_dns_record {
        super::managed_dns::ensure_panel_record(state, &host).await
    } else {
        None
    };
    let error = sync_panel_routes(state).await.err().map(|e| reason(&e));
    after(state, managed_dns, error).await
}

/// Why a request failed, as the error says it to the client. `ApiError` has
/// no `Display`: its details are in its variants.
pub(crate) fn reason(error: &ApiError) -> String {
    match error {
        ApiError::Internal(detail)
        | ApiError::BadRequest(detail)
        | ApiError::Unavailable(detail)
        | ApiError::Upstream(detail) => detail.clone(),
        ApiError::Validation { fields } => {
            let mut lines: Vec<String> = fields
                .iter()
                .flat_map(|(field, reasons)| {
                    reasons.iter().map(move |reason| format!("{field}: {reason}"))
                })
                .collect();
            lines.sort();
            lines.join("; ")
        }
        other => format!("{other:?}"),
    }
}

/// `POST /settings/panel-domain`: move the panel to a domain.
#[instrument(skip_all, fields(host = %body.host))]
#[utoipa::path(
    post,
    path = "/settings/panel-domain",
    operation_id = "panel_domain_set_panel_domain",
    tag = "panel_domain",
    request_body = MovePanelDomainRequest,
    responses((status = OK, body = PanelDomain)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_panel_domain(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<MovePanelDomainRequest>,
) -> Result<Json<PanelDomain>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    Ok(Json(move_panel_domain(&state, body).await?))
}

/// `DELETE /settings/panel-domain/{host}`: stop answering at one of the
/// addresses the panel was reached at before.
///
/// The panel's own domain cannot be removed, only moved from. A DNS record
/// Oxploy made for the address goes when nothing else uses it.
#[instrument(skip_all, fields(host = %host))]
#[utoipa::path(
    delete,
    path = "/settings/panel-domain/{host}",
    operation_id = "panel_domain_remove_panel_address",
    tag = "panel_domain",
    params(("host" = String, Path)),
    responses((status = OK, body = PanelDomain)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_panel_address(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(host): Path<String>,
) -> Result<Json<PanelDomain>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let host = normalize_host(&host);
    let settings = stored(&state).await?;
    let Some(model) = settings.0 else {
        return Err(ApiError::NotFound("Settings not found".into()));
    };
    let addresses = addresses_of(&(Some(model.clone()), settings.1));
    if !addresses.contains(&host) {
        return Err(ApiError::NotFound(format!("the panel does not answer at {host}")));
    }
    if model.host.as_deref().map(normalize_host) == Some(host.clone()) {
        return Err(ApiError::Validation {
            fields: HashMap::from([(
                "host".to_owned(),
                vec![format!(
                    "{host} is the panel's own domain: move the panel to another domain first, then this one can be removed"
                )],
            )]),
        });
    }
    let rest: Vec<String> = addresses.into_iter().filter(|a| *a != host).collect();
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = model.into();
    active.panel_domains = Set(Some(serde_json::json!(rest)));
    active.update(&state.db).await?;
    tracing::info!(host = %host, "an old address of the panel was removed");

    let managed_dns = super::managed_dns::release_domain_record(&state, None, &host).await;
    let error = sync_panel_routes(&state).await.err().map(|e| reason(&e));
    after(&state, managed_dns, error).await.map(Json)
}

// ---------------------------------------------------------------------------
// On-demand TLS (DOM-016)
// ---------------------------------------------------------------------------

/// Query of the ask endpoint.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct TlsAskQuery {
    /// The host a proxy is asked to get a certificate for.
    pub domain: String,
}

/// Every host the proxy may get a certificate for on demand: each enabled
/// domain, or a name under its wildcard, each address of the panel, the
/// auth domain of every server that runs an auth service, and each published
/// status page custom domain (APM-013).
async fn known_hosts(db: &sea_orm::DatabaseConnection) -> Result<Vec<String>, ApiError> {
    use oxploy_infra::db::entities::{domain, forward_auth_settings, status_page};
    let domains = domain::Entity::find()
        .filter(domain::Column::Enabled.eq(true))
        .all(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to read the domains: {e}")))?;
    let auth = forward_auth_settings::Entity::find()
        .all(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to read the auth services: {e}")))?;
    let panel = panel_serving(db)
        .await
        .map(|serving| serving.addresses)
        .map_err(|e| ApiError::Internal(format!("failed to read the panel's addresses: {e}")))?;
    let status_pages = status_page::Entity::find()
        .filter(status_page::Column::Published.eq(true))
        .all(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to read the status pages: {e}")))?;
    let hosts = domains
        .into_iter()
        .map(|d| d.host)
        .chain(auth.into_iter().map(|s| s.auth_domain))
        .chain(panel)
        .chain(status_pages.into_iter().filter_map(|p| p.domain));
    Ok(hosts.map(|h| normalize_host(&h)).filter(|h| !h.is_empty()).collect())
}

/// `GET /tls/ask?domain=<host>`: whether the proxy may get a certificate for
/// a host on demand (DOM-016). `200` for a host the panel knows, and `404`
/// for any other, which the proxy takes as a refusal.
///
/// The proxy asks without a session, so this route is on the public
/// allow-list; it says only whether a name is known.
#[instrument(skip_all, fields(domain = %query.domain))]
#[utoipa::path(
    get,
    path = "/tls/ask",
    operation_id = "panel_domain_tls_ask",
    tag = "panel_domain",
    params(TlsAskQuery),
    responses((status = OK)),
)]
pub async fn tls_ask(
    State(state): State<AppState>,
    Query(query): Query<TlsAskQuery>,
) -> Result<StatusCode, ApiError> {
    let known = known_hosts(&state.db).await?;
    Ok(if on_demand_allowed(&query.domain, known) { StatusCode::OK } else { StatusCode::NOT_FOUND })
}
