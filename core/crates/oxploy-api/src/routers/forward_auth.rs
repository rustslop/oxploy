//! Forward auth (P09.S04, PRX-018): the auth service of a server, and the
//! domains it protects.
//!
//! Designed from the outside behaviour (decision D-12: the upstream
//! forward-auth feature this implements was neither read nor translated
//! from its source). The auth
//! service is one oauth2-proxy container per server
//! ([`oxploy_proxy::FORWARD_AUTH_CONTAINER`]). The proxy of the server asks it
//! about every request to a domain with forward auth enabled (`forwardAuth` in
//! Traefik, `forward_auth` in Caddy). It answers a signed-in request with
//! `200` and the user's headers, which the proxies set on the request that
//! reaches the app, and an unauthenticated one with a `401`, which the proxies
//! turn into a redirect to the sign-in page on the auth domain. The user signs
//! in through the OpenID Connect provider the settings name, and the service
//! sets its session cookie for the base domain, so every host under it is
//! signed in at once.

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, State},
};
use oxploy_domain::dns_check::DnsCheck;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_domain::sso::SsoOidcConfig;
use oxploy_infra::db::entities::{
    application, domain, enums::CertificateType, forward_auth_settings, sso_provider,
};
use oxploy_infra::server::{ServerContext, is_local_server_id};
use oxploy_jobs::dns_check::{CertificateDomain, check_domain};
use oxploy_jobs::proxy_routes::{
    forward_auth_routes, proxy_of, proxy_type_for_server, reload as reload_proxy, write_routes,
};
use oxploy_proxy::{FORWARD_AUTH_CONTAINER, FORWARD_AUTH_PORT, ProxyType};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::{info, instrument, warn};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::domain::require_certificate_on_server;
use crate::routers::{proxy_ops, proxy_sync, sso};
use crate::state::AppState;

/// The label that marks the container as Oxploy's.
const PURPOSE_LABEL: &str = "com.oxploy.purpose";

/// Request body for deploying the auth service on a server.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct DeployForwardAuthRequest {
    /// Host the sign-in page is served on, such as `auth.example.com`.
    pub auth_domain: String,
    /// The domain a sign-in is valid for: every host under it is signed in
    /// at once, and the auth domain has to be one of them.
    pub base_domain: String,
    /// Slug of the SSO provider, with an OpenID Connect config, that signs
    /// users in.
    pub provider_id: String,
    /// Serve the auth domain over HTTPS.
    #[serde(default = "default_true")]
    pub https: bool,
    /// `letsencrypt`, `none` or `custom`. `letsencrypt` when left out.
    pub certificate_type: Option<String>,
    /// The uploaded certificate the auth domain is served with, by the id of
    /// its row, with certificate type `custom` (PRX-027). Caddy serves an
    /// uploaded certificate only to a site that names it.
    pub certificate_id: Option<String>,
    /// Name of an ACME resolver, when the certificate type is `custom`.
    pub custom_cert_resolver: Option<String>,
}

const fn default_true() -> bool {
    true
}

/// Request body for removing the auth service of a server.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RemoveForwardAuthRequest {
    /// Must be `true`: every domain the service protected on this server is
    /// open to everyone from then on.
    pub confirm: bool,
}

/// How the auth service of a server stands.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ForwardAuthStatus {
    /// False when no auth service is deployed on the server.
    pub configured: bool,
    /// The host the sign-in page is served on.
    pub auth_domain: Option<String>,
    /// The domain a sign-in is valid for.
    pub base_domain: Option<String>,
    /// Whether the auth domain is served over HTTPS.
    pub https: bool,
    /// `letsencrypt`, `none` or `custom`.
    pub certificate_type: Option<String>,
    /// The uploaded certificate the auth domain is served with, by the id of
    /// its row, when `certificate_type` is `custom` and it names one
    /// (PRX-027).
    pub certificate_id: Option<String>,
    /// Name of the ACME resolver of the auth domain's certificate.
    pub custom_cert_resolver: Option<String>,
    /// Slug of the SSO provider that signs users in.
    pub provider_id: Option<String>,
    /// The address an unauthenticated request is redirected to, without `rd`.
    pub sign_in_url: Option<String>,
    /// `running`, `exited` or another Docker state, when the container exists.
    pub container_status: Option<String>,
    /// The image the container is made from.
    pub image: String,
    /// The proxy of the server, which asks the auth service.
    pub proxy_type: ProxyType,
    /// Domains on this server with forward auth enabled.
    pub protected_domains: Vec<ProtectedDomain>,
    /// Why the container could not be read, when it could not.
    pub error: Option<String>,
    /// The DNS pre-check of the auth domain before a certificate is asked for
    /// it (DOM-008), on a deploy only. `None` when the proxy of the server
    /// asks for none.
    pub dns_check: Option<DnsCheck>,
}

/// A domain on a server with forward auth enabled.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ProtectedDomain {
    /// The domain.
    pub domain_id: String,
    /// Its host.
    pub host: String,
    /// The application it routes to.
    pub application_id: String,
}

/// The settings row of a server: the local host has `server_id` empty.
async fn settings_of(
    state: &AppState,
    server_id: Option<&str>,
) -> Result<Option<forward_auth_settings::Model>, ApiError> {
    let mut query = forward_auth_settings::Entity::find();
    query = if is_local_server_id(server_id) {
        query.filter(forward_auth_settings::Column::ServerId.is_null())
    } else {
        query.filter(forward_auth_settings::Column::ServerId.eq(server_id.unwrap_or_default()))
    };
    Ok(query.one(&state.db).await?)
}

/// The domains with forward auth enabled on the applications of a server.
async fn protected_domains(
    state: &AppState,
    server_id: Option<&str>,
) -> Result<Vec<domain::Model>, ApiError> {
    let apps = applications_on(server_id).all(&state.db).await?;
    let ids: Vec<String> = apps.into_iter().map(|a| a.application_id).collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(domain::Entity::find()
        .filter(domain::Column::ApplicationId.is_in(ids))
        .filter(domain::Column::ForwardAuthEnabled.eq(true))
        .all(&state.db)
        .await?)
}

fn applications_on(server_id: Option<&str>) -> sea_orm::Select<application::Entity> {
    let query = application::Entity::find();
    if is_local_server_id(server_id) {
        query.filter(application::Column::ServerId.is_null())
    } else {
        query.filter(application::Column::ServerId.eq(server_id.unwrap_or_default()))
    }
}

/// Read how the auth service of a server stands, from its row and its
/// container.
pub(crate) async fn status_of(
    state: &AppState,
    server_id: Option<&str>,
) -> Result<ForwardAuthStatus, ApiError> {
    let settings = settings_of(state, server_id).await?;
    let protected = protected_domains(state, server_id)
        .await?
        .into_iter()
        .map(|d| ProtectedDomain {
            domain_id: d.domain_id,
            host: d.host,
            application_id: d.application_id.unwrap_or_default(),
        })
        .collect();
    let proxy_type = proxy_type_for_server(&state.db, server_id).await;
    let mut status = ForwardAuthStatus {
        configured: settings.is_some(),
        auth_domain: None,
        base_domain: None,
        https: true,
        certificate_type: None,
        certificate_id: None,
        custom_cert_resolver: None,
        provider_id: None,
        sign_in_url: None,
        container_status: None,
        image: oxploy_proxy::ProxyForwardAuth::image(),
        proxy_type,
        protected_domains: protected,
        error: None,
        dns_check: None,
    };
    let Some(settings) = settings else { return Ok(status) };
    status.auth_domain = Some(settings.auth_domain.clone());
    status.base_domain = Some(settings.base_domain.clone());
    status.https = settings.https;
    status.certificate_type = Some(certificate_name(settings.certificate_type));
    status.certificate_id = settings.certificate_id.clone();
    status.custom_cert_resolver = settings.custom_cert_resolver.clone();
    status.provider_id = settings.provider_id.clone();
    status.sign_in_url = Some(format!(
        "{}://{}/oauth2/start",
        if settings.https { "https" } else { "http" },
        settings.auth_domain
    ));
    let ctx = state.resolve_server(server_id).await?;
    match ctx.docker().inspect_container(FORWARD_AUTH_CONTAINER).await {
        Ok(inspect) => {
            status.container_status =
                inspect.state.and_then(|s| s.status).map(|status| status.to_string());
        }
        Err(e) => {
            warn!(error = %e, "the container of the auth service could not be read");
            status.error = Some(e.to_string());
        }
    }
    ctx.close().await;
    Ok(status)
}

fn certificate_name(certificate_type: CertificateType) -> String {
    format!("{certificate_type:?}").to_lowercase()
}

/// `GET /servers/{id}/forward-auth`: the auth domain, the provider, the
/// container and the protected domains of a server.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/forward-auth",
    operation_id = "forward_auth_get_forward_auth",
    tag = "forward_auth",
    params(("id" = String, Path)),
    responses((status = OK, body = ForwardAuthStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_forward_auth(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ForwardAuthStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server_id = proxy_ops::server_ref(&state, &id).await?;
    Ok(Json(status_of(&state, server_id.as_deref()).await?))
}

/// `POST /servers/{id}/forward-auth/deploy`: deploy the auth service on a
/// server.
///
/// The container of the service is started, the auth domain is routed to it,
/// and the routes of the applications on the server with a protected domain
/// are written again, so they ask the service from then on. A service already
/// on the server is replaced.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/forward-auth/deploy",
    operation_id = "forward_auth_deploy_forward_auth",
    tag = "forward_auth",
    params(("id" = String, Path)),
    request_body = DeployForwardAuthRequest,
    responses((status = OK, body = ForwardAuthStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deploy_forward_auth(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DeployForwardAuthRequest>,
) -> Result<Json<ForwardAuthStatus>, ApiError> {
    auth.require_admin()?;
    let server_id = proxy_ops::server_ref(&state, &id).await?;
    let auth_domain = body.auth_domain.trim().to_owned();
    let base_domain = body.base_domain.trim().trim_start_matches('.').to_owned();
    validate_domains(&auth_domain, &base_domain)?;
    let wire_type = body.certificate_type.as_deref().unwrap_or("letsencrypt");
    let certificate_type = match wire_type {
        "letsencrypt" => CertificateType::Letsencrypt,
        "none" => CertificateType::None,
        "custom" => CertificateType::Custom,
        other => {
            return Err(ApiError::BadRequest(format!(
                "unknown certificate type '{other}' (letsencrypt|none|custom)"
            )));
        }
    };
    // The certificate the auth domain names is checked as a domain's is
    // (PRX-023): it exists, and its files are on this server.
    let certificate_id = body.certificate_id.and_then(proxy_sync::non_empty);
    if let Some(id) = certificate_id.as_deref() {
        if let Some(certificate) =
            oxploy_infra::db::entities::certificate::Entity::find_by_id(id.to_owned())
                .one(&state.db)
                .await?
        {
            crate::tenancy::require_org(&auth, Some(&certificate.organization_id), "certificate")?;
        }
        require_certificate_on_server(&state.db, server_id.as_deref(), wire_type, id).await?;
    }
    let custom_cert_resolver = body
        .custom_cert_resolver
        .and_then(|resolver| proxy_sync::non_empty(resolver))
        .filter(|_| certificate_type == CertificateType::Custom);
    let proxy_type = proxy_sync::server_proxy_type(&state.db, server_id.as_deref()).await?;
    if proxy_type == ProxyType::None {
        return Err(ApiError::Validation {
            fields: HashMap::from([(
                "server_id".to_owned(),
                vec![
                    "this server runs its own proxy, which Oxploy cannot tell about forward auth"
                        .to_owned(),
                ],
            )]),
        });
    }
    // Caddy serves an uploaded certificate only to a site that names it
    // (PRX-023), so over HTTPS a `custom` auth domain has to name one, as a
    // domain's does; over plain HTTP none is served (PRX-030).
    if body.https
        && certificate_type == CertificateType::Custom
        && proxy_type == ProxyType::Caddy
        && certificate_id.is_none()
    {
        return Err(ApiError::Validation {
            fields: HashMap::from([(
                "certificate_id".to_owned(),
                vec![
                    "caddy serves an uploaded certificate only to a site that names it, and the auth service names none: name one with certificate_id, or use letsencrypt or none".to_owned(),
                ],
            )]),
        });
    }
    let options = proxy_sync::DomainOptions {
        host: &auth_domain,
        https: body.https,
        path: None,
        strip_path: false,
        internal_path: false,
        certificate_type: wire_type,
        certificate_id: certificate_id.as_deref(),
        custom_cert_resolver: custom_cert_resolver.as_deref(),
        custom_entrypoint: false,
        middlewares: 0,
        forward_auth: false,
    };
    proxy_sync::require_supported(
        &state.db,
        server_id.as_deref(),
        &proxy_sync::domain_features(&options),
    )
    .await?;

    let provider = sso_provider::Entity::find()
        .filter(sso_provider::Column::ProviderId.eq(body.provider_id.trim()))
        .one(&state.db)
        .await?
        .ok_or_else(|| {
            ApiError::NotFound(format!("SSO provider {} not found", body.provider_id.trim()))
        })?;
    match provider.organization_id.as_deref() {
        Some(owner) => crate::tenancy::require_org(&auth, Some(owner), "SSO provider")?,
        None => crate::tenancy::require_operator(&auth, &state.db).await?,
    }
    let oidc = sso::parse_oidc(&provider)?;

    let provider_id = Some(provider.provider_id.clone());
    let settings = match settings_of(&state, server_id.as_deref()).await? {
        Some(old) => {
            let mut active: forward_auth_settings::ActiveModel = old.into();
            active.auth_domain = Set(auth_domain.clone());
            active.base_domain = Set(base_domain.clone());
            active.https = Set(body.https);
            active.certificate_type = Set(certificate_type);
            active.certificate_id = Set(certificate_id.clone());
            active.custom_cert_resolver = Set(custom_cert_resolver);
            active.provider_id = Set(provider_id);
            active.update(&state.db).await?
        }
        None => {
            forward_auth_settings::ActiveModel {
                forward_auth_settings_id: Set(ulid::Ulid::new().to_string()),
                auth_domain: Set(auth_domain.clone()),
                base_domain: Set(base_domain.clone()),
                https: Set(body.https),
                certificate_type: Set(certificate_type),
                certificate_id: Set(certificate_id),
                custom_cert_resolver: Set(custom_cert_resolver),
                provider_id: Set(provider_id),
                server_id: Set(server_id.clone()),
                created_at: Set(chrono::Utc::now().to_rfc3339()),
            }
            .insert(&state.db)
            .await?
        }
    };

    start_container(&state, server_id.as_deref(), &settings, &provider, &oidc).await?;

    // The route makes the proxy ask for a certificate: resolve the auth
    // domain before it is written (DOM-008).
    let dns_check = check_domain(
        &state.db,
        server_id.as_deref(),
        CertificateDomain {
            host: &settings.auth_domain,
            https: settings.https,
            certificate_type: settings.certificate_type,
            custom_cert_resolver: settings.custom_cert_resolver.as_deref(),
            enabled: true,
        },
    )
    .await;

    write_service_routes(&state, server_id.as_deref(), &settings).await?;
    rewrite_protected(&state, server_id.as_deref()).await;

    info!(server_id = ?server_id, auth_domain = %settings.auth_domain, "the auth service is deployed");
    let mut status = status_of(&state, server_id.as_deref()).await?;
    status.dns_check = dns_check;
    Ok(Json(status))
}

fn validate_domains(auth_domain: &str, base_domain: &str) -> Result<(), ApiError> {
    proxy_sync::validate_host(auth_domain)?;
    if base_domain.is_empty() || base_domain.starts_with("*.") || auth_domain.starts_with("*.") {
        return Err(ApiError::BadRequest(
            "the auth domain and the base domain have to be plain hosts".into(),
        ));
    }
    proxy_sync::validate_host(base_domain)?;
    if auth_domain.eq_ignore_ascii_case(base_domain) {
        return Err(ApiError::BadRequest(
            "the auth domain has to be a host under the base domain".into(),
        ));
    }
    let inside = auth_domain
        .to_ascii_lowercase()
        .ends_with(&format!(".{}", base_domain.to_ascii_lowercase()));
    if !inside {
        return Err(ApiError::BadRequest(format!(
            "'{auth_domain}' is not under the base domain '{base_domain}': the sign-in could not cover it"
        )));
    }
    Ok(())
}

/// The command of the auth service, from its settings and the provider's
/// OpenID Connect config. The client secret and the cookie secret go in
/// through the environment (`OAUTH2_PROXY_` is the prefix of every option),
/// where `docker ps` does not show them.
fn container_command(
    settings: &forward_auth_settings::Model,
    provider: &sso_provider::Model,
    oidc: &SsoOidcConfig,
) -> Vec<String> {
    let scheme = if settings.https { "https" } else { "http" };
    let mut args = vec![
        format!("--http-address=0.0.0.0:{FORWARD_AUTH_PORT}"),
        "--provider=oidc".to_owned(),
        format!("--oidc-issuer-url={}", provider.issuer.trim_end_matches('/')),
        format!("--client-id={}", oidc.client_id),
        format!("--redirect-url={scheme}://{}/oauth2/callback", settings.auth_domain),
        format!("--cookie-domain={}", settings.base_domain),
        format!("--whitelist-domain=.{}", settings.base_domain),
        // One provider is configured: the sign-in page goes straight to it.
        "--skip-provider-button".to_owned(),
        // The user's headers are what the proxies set on the request.
        "--set-xauthrequest".to_owned(),
        "--pass-user-headers".to_owned(),
        "--code-challenge-method=S256".to_owned(),
    ];
    if settings.https {
        args.push("--cookie-secure".to_owned());
    }
    let scopes = oidc.scopes.split_whitespace().collect::<Vec<_>>().join(" ");
    if !scopes.is_empty() {
        args.push(format!("--scope={scopes}"));
    }
    // The provider authenticates one email domain, as the panel's own sign-in
    // trusts it for.
    let email_domain = provider.domain.trim().trim_start_matches('@');
    if !email_domain.is_empty() {
        args.push(format!("--email-domain={email_domain}"));
    }
    args
}

fn cookie_secret() -> String {
    // oauth2-proxy takes the secret's own bytes as the AES key: it
    // must be 16, 24 or 32 bytes long. Hex-encoding 32 random bytes
    // gives a 64-byte string it refuses at startup (live on
    // `forward_auth`: the container exited before serving).
    use rand::RngCore as _;
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Start the container of the auth service on a server, replacing one that
/// is there.
async fn start_container(
    state: &AppState,
    server_id: Option<&str>,
    settings: &forward_auth_settings::Model,
    provider: &sso_provider::Model,
    oidc: &SsoOidcConfig,
) -> Result<(), ApiError> {
    let image = oxploy_proxy::ProxyForwardAuth::image();
    let ctx = state.resolve_server(server_id).await?;
    let started = async {
        ctx.docker().pull_image_blocking(&image).await?;
        let _ = ctx.docker().remove_container(FORWARD_AUTH_CONTAINER, true).await;
        ctx.docker()
            .create_and_start_full(
                FORWARD_AUTH_CONTAINER,
                &image,
                HashMap::from([
                    ("OAUTH2_PROXY_CLIENT_SECRET".to_owned(), oidc.client_secret.clone()),
                    ("OAUTH2_PROXY_COOKIE_SECRET".to_owned(), cookie_secret()),
                ]),
                HashMap::from([(PURPOSE_LABEL.to_owned(), "forward-auth".to_owned())]),
                Vec::new(),
                Vec::new(),
                Some(oxploy_domain::compose::OXPLOY_NETWORK),
                Some("unless-stopped"),
                container_command(settings, provider, oidc),
            )
            .await
    }
    .await;
    ctx.close().await;
    started
        .map(|_| ())
        .map_err(|e| ApiError::Internal(format!("the auth service could not be started: {e}")))
}

/// Write the route of the auth domain to the service, through the proxy of
/// the server.
async fn write_service_routes(
    state: &AppState,
    server_id: Option<&str>,
    settings: &forward_auth_settings::Model,
) -> Result<(), ApiError> {
    let ctx = ServerContext::resolve(&state.db, server_id).await?;
    let proxy_type = proxy_type_for_server(&state.db, server_id).await;
    let proxy = proxy_of(proxy_type);
    let routes = forward_auth_routes(&state.db, server_id, settings).await;
    let result = write_routes(&ctx, proxy.as_ref(), &routes, &state.config.data_dir).await;
    ctx.close().await;
    result.map_err(|e| ApiError::Internal(format!("the auth domain could not be routed: {e}")))
}

/// Write the routes of the applications on a server with a protected domain
/// again. One that cannot be written keeps its routes and is logged.
async fn rewrite_protected(state: &AppState, server_id: Option<&str>) {
    let Ok(protected) = protected_domains(state, server_id).await else {
        warn!("the protected domains could not be read; their routes were not written again");
        return;
    };
    let mut seen: Vec<String> = Vec::new();
    for domain in protected {
        let Some(app_id) = domain.application_id else { continue };
        if seen.contains(&app_id) {
            continue;
        }
        seen.push(app_id.clone());
        proxy_sync::sync_application_proxy(&state.db, &app_id, &state.config.data_dir).await;
    }
}

/// `DELETE /servers/{id}/forward-auth`: remove the auth service of a server.
///
/// Its container and the route of its auth domain go, and every domain it
/// protected on the server is left open: forward auth is turned off on them
/// and their routes are written again.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    delete,
    path = "/servers/{id}/forward-auth",
    operation_id = "forward_auth_remove_forward_auth",
    tag = "forward_auth",
    params(("id" = String, Path)),
    request_body = RemoveForwardAuthRequest,
    responses((status = OK, body = ForwardAuthStatus)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_forward_auth(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RemoveForwardAuthRequest>,
) -> Result<Json<ForwardAuthStatus>, ApiError> {
    auth.require_admin()?;
    if !body.confirm {
        return Err(ApiError::BadRequest(
            "confirm must be true: removing the auth service opens every domain it protects on this server".to_owned(),
        ));
    }
    let server_id = proxy_ops::server_ref(&state, &id).await?;
    let Some(settings) = settings_of(&state, server_id.as_deref()).await? else {
        return Err(ApiError::NotFound("no auth service is deployed on this server".into()));
    };

    let ctx = state.resolve_server(server_id.as_deref()).await?;
    let proxy_type = proxy_type_for_server(&state.db, server_id.as_deref()).await;
    let removed = async {
        if let Err(e) = ctx.docker().remove_container(FORWARD_AUTH_CONTAINER, true).await {
            warn!(error = %e, "the container of the auth service could not be removed");
        }
        for other in ProxyType::ALL {
            for relative in proxy_of(other).app_route_files(FORWARD_AUTH_CONTAINER) {
                let _ = ctx
                    .remove_file_if_exists(
                        &std::path::Path::new(&state.config.data_dir).join(relative),
                    )
                    .await;
            }
        }
        let proxy = proxy_of(proxy_type);
        match proxy.reload_command() {
            Some(command) => reload_proxy(&ctx, proxy.container_name(), &command)
                .await
                .map_err(|e| e.to_string()),
            None => Ok(()),
        }
    }
    .await;
    ctx.close().await;

    let protected = protected_domains(&state, server_id.as_deref()).await?;
    for domain in &protected {
        let mut active: domain::ActiveModel = domain.clone().into();
        active.forward_auth_enabled = Set(false);
        if let Err(e) = active.update(&state.db).await {
            warn!(domain = %domain.host, error = %e, "forward auth could not be turned off on the domain");
        }
    }
    forward_auth_settings::Entity::delete_by_id(settings.forward_auth_settings_id)
        .exec(&state.db)
        .await?;
    let mut seen: Vec<String> = Vec::new();
    for domain in &protected {
        let Some(app_id) = &domain.application_id else { continue };
        if seen.contains(app_id) {
            continue;
        }
        seen.push(app_id.clone());
        proxy_sync::sync_application_proxy(&state.db, app_id, &state.config.data_dir).await;
    }

    info!(server_id = ?server_id, auth_domain = %settings.auth_domain, "the auth service is removed");
    removed
        .map_err(|e| ApiError::Internal(format!("the proxy did not read its files again: {e}")))?;
    Ok(Json(status_of(&state, server_id.as_deref()).await?))
}
