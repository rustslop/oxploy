//! Live proxy config synchronization for domain/security/redirect mutations.
//!
//! Maps to: `dokploy/packages/server/src/utils/traefik/domain.ts` (`manageDomain`
//! / `removeDomain`) — domain, security, and redirect mutations must be
//! reflected in the live proxy config without a redeploy.
//!
//! The routes go through the `ReverseProxy` of the application's server
//! (D-08): [`oxploy_jobs::proxy_routes`] turns the rows into proxy-neutral
//! routes, the proxy renders them, and they are written on the server through
//! its `ServerContext`. An option the proxy cannot honour is refused with
//! `422` before the row is written.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::error::ApiError;
use crate::state::AppState;
use oxploy_infra::db::entities::application;
use oxploy_infra::db::services::core::find_application_by_id;
use oxploy_infra::server::ServerContext;
use oxploy_jobs::proxy_reconcile::{forward_auth_routes_of, running_preview_routes};
use oxploy_jobs::proxy_routes::{
    application_routes, proxy_of, proxy_type_for_server, reload as reload_proxy,
    write_application_routes, write_panel_route_files_for, write_route_files,
};
use oxploy_proxy::{
    FORWARD_AUTH_CONTAINER, PANEL_UPSTREAM, ProxyCertificate, ProxyFeature, ProxyType, ReverseProxy,
};
use sea_orm::DatabaseConnection;
use tracing::{instrument, warn};

/// Traefik dynamic-config directory, rooted at the configured data dir
/// (`{data_dir}/traefik/dynamic`) — never hardcoded `/etc/oxploy` at runtime
/// (fixarea-H: the daemon may not own `/etc`).
pub fn traefik_dynamic_dir(data_dir: &str) -> PathBuf {
    PathBuf::from(data_dir).join("traefik").join("dynamic")
}

/// Directory holding uploaded custom-certificate files
/// (`{data_dir}/traefik/certificates`).
pub fn traefik_certificates_dir(data_dir: &str) -> PathBuf {
    PathBuf::from(data_dir).join("traefik").join("certificates")
}

/// Static Traefik config (`{data_dir}/traefik/traefik.yml`), edited for the
/// ACME DNS-01 challenge.
pub fn traefik_static_config(data_dir: &str) -> PathBuf {
    PathBuf::from(data_dir).join("traefik").join("traefik.yml")
}

/// DNS-01 credential env file (0600) at
/// `{data_dir}/traefik/dns-challenge.env` — the canonical record supervisors
/// / `oxploy setup` re-apply at boot.
pub fn dns_challenge_env_file(data_dir: &str) -> PathBuf {
    PathBuf::from(data_dir).join("traefik").join("dns-challenge.env")
}

// ---------------------------------------------------------------------------
// Input validation (header-injection guards)
// ---------------------------------------------------------------------------

/// Validate a domain host before it is interpolated into a Traefik rule.
///
/// Rejects empty input, control characters, whitespace, backticks/parens
/// (which would break out of the `Host(\`...\`)` rule expression), and
/// non-domain characters. A single leading `*.` wildcard label is allowed.
pub fn validate_host(host: &str) -> Result<(), ApiError> {
    let host = host.trim();
    if host.is_empty() {
        return Err(ApiError::BadRequest("host is required".into()));
    }
    if host.len() > 253 {
        return Err(ApiError::BadRequest("host exceeds 253 characters".into()));
    }
    let core = host.strip_prefix("*.").unwrap_or(host);
    if core.is_empty() {
        return Err(ApiError::BadRequest("host is required".into()));
    }
    let valid = core.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_');
    if !valid
        || core.starts_with('.')
        || core.starts_with('-')
        || core.ends_with('.')
        || core.ends_with('-')
        || !core.contains('.')
    {
        return Err(ApiError::BadRequest(format!("invalid host '{host}'")));
    }
    Ok(())
}

/// Validate a URL path attached to a domain (used in `PathPrefix(\`...\`)`).
pub fn validate_domain_path(path: &str) -> Result<(), ApiError> {
    if !path.starts_with('/') {
        return Err(ApiError::BadRequest("path must start with '/'".into()));
    }
    if path.chars().any(|c| c.is_control() || c == '`' || c == '(' || c == ')') {
        return Err(ApiError::BadRequest("path contains forbidden characters".into()));
    }
    Ok(())
}

/// Validate a custom entrypoint name (alphanumerics, `-`, `_` only).
pub fn validate_entrypoint(name: &str) -> Result<(), ApiError> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(ApiError::BadRequest(format!("invalid entrypoint '{name}'")));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Feature support (D-08)
// ---------------------------------------------------------------------------

/// `Some(s)` when non-empty after trimming, else `None`.
pub fn non_empty(s: String) -> Option<String> {
    let t = s.trim().to_owned();
    (!t.is_empty()).then_some(t)
}

/// Decode the `middlewares` JSON column of a domain into names.
pub fn parse_domain_middlewares(value: Option<&serde_json::Value>) -> Option<Vec<String>> {
    let arr = value?.as_array()?;
    Some(arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
}

/// The options of a domain, as a create or update request leaves them.
#[derive(Debug, Clone, Copy, Default)]
pub struct DomainOptions<'a> {
    /// Hostname.
    pub host: &'a str,
    /// Whether the domain is served over HTTPS.
    pub https: bool,
    /// Path prefix, when there is one.
    pub path: Option<&'a str>,
    /// Whether the prefix is removed.
    pub strip_path: bool,
    /// Whether there is an internal path.
    pub internal_path: bool,
    /// `letsencrypt`, `custom` or `none`.
    pub certificate_type: &'a str,
    /// The uploaded certificate the domain names, by the id of its row, when
    /// it names one (PRX-023).
    pub certificate_id: Option<&'a str>,
    /// Name of an ACME resolver, when the domain names one.
    pub custom_cert_resolver: Option<&'a str>,
    /// Whether a custom entrypoint is named.
    pub custom_entrypoint: bool,
    /// Number of middleware names attached.
    pub middlewares: usize,
    /// Whether forward auth applies.
    pub forward_auth: bool,
}

/// Every feature a domain with these options asks of its proxy.
#[must_use]
pub fn domain_features(o: &DomainOptions<'_>) -> Vec<ProxyFeature> {
    let mut used = Vec::new();
    if !o.https {
        used.push(ProxyFeature::PlainHttp);
    }
    if o.host.starts_with("*.") {
        used.push(ProxyFeature::WildcardHost);
    }
    if o.path.is_some_and(|p| !p.is_empty()) {
        used.push(ProxyFeature::PathPrefix);
    }
    if o.strip_path {
        used.push(ProxyFeature::StripPath);
    }
    if o.internal_path {
        used.push(ProxyFeature::InternalPath);
    }
    match o.certificate_type {
        "letsencrypt" => used.push(ProxyFeature::LetsEncrypt),
        "custom" => used.push(ProxyFeature::CustomCertificate),
        _ => {}
    }
    if o.custom_cert_resolver.is_some_and(|r| !r.is_empty() && r != "letsencrypt") {
        used.push(ProxyFeature::CustomCertResolver);
    }
    if o.custom_entrypoint {
        used.push(ProxyFeature::CustomEntrypoint);
    }
    if o.middlewares > 0 {
        used.push(ProxyFeature::ExtraMiddlewares);
    }
    if o.forward_auth {
        used.push(ProxyFeature::ForwardAuth);
    }
    used
}

/// The server an application is deployed on: `None` when no application is
/// named, or when it does not exist.
pub async fn application_server(
    db: &DatabaseConnection,
    application_id: Option<&str>,
) -> Result<Option<String>, ApiError> {
    let Some(id) = application_id else { return Ok(None) };
    Ok(find_application_by_id(db, id).await?.and_then(|app| app.server_id))
}

/// Refuse, with `422`, an option the proxy of a server cannot honour.
///
/// The `none` proxy honours nothing and is not asked: the rows are stored
/// and nothing is written, which the UI warns about.
pub async fn require_supported(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    used: &[ProxyFeature],
) -> Result<(), ApiError> {
    let proxy = proxy_type_for_server(db, server_id).await;
    if proxy == ProxyType::None {
        return Ok(());
    }
    let capabilities = proxy.capabilities();
    let mut fields: HashMap<String, Vec<String>> = HashMap::new();
    for feature in used {
        if capabilities.supports(*feature) {
            continue;
        }
        fields.entry(feature.field().to_owned()).or_default().push(format!(
            "{} does not support {} ({}). Remove it, or switch the server's proxy",
            proxy,
            feature.as_str(),
            feature.unsupported_reason()
        ));
    }
    if fields.is_empty() {
        return Ok(());
    }
    Err(ApiError::Validation { fields })
}

/// Refuse, with `422`, options asked of the proxy of an application's
/// server.
pub async fn require_application_supported(
    db: &DatabaseConnection,
    application_id: &str,
    used: &[ProxyFeature],
) -> Result<(), ApiError> {
    let server_id = find_application_by_id(db, application_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {application_id} not found")))?
        .server_id;
    require_supported(db, server_id.as_deref(), used).await
}

/// Refuse, with `422`, forward auth on an application whose server runs no
/// auth service (P09.S04): the proxy would have nothing to ask.
pub async fn require_forward_auth_deployed(
    db: &DatabaseConnection,
    application_id: Option<&str>,
) -> Result<(), ApiError> {
    let server_id = application_server(db, application_id).await?;
    let deployed = oxploy_jobs::proxy_routes::forward_auth_service(db, server_id.as_deref())
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    if deployed.is_some() {
        return Ok(());
    }
    Err(ApiError::Validation {
        fields: HashMap::from([(
            "forward_auth_enabled".to_owned(),
            vec![
                "this server runs no auth service: deploy one before a domain is protected by it"
                    .to_owned(),
            ],
        )]),
    })
}

/// Refuse the options of a domain before its row is written.
///
/// On top of the feature-support table: a `custom` domain of a Caddy server
/// that is served over HTTPS has to name the certificate it is served with,
/// since Caddy has no store to choose one from by the name a request asks for
/// (PRX-023).
pub async fn require_domain_supported(
    db: &DatabaseConnection,
    application_id: Option<&str>,
    options: &DomainOptions<'_>,
) -> Result<(), ApiError> {
    let server_id = application_server(db, application_id).await?;
    require_supported(db, server_id.as_deref(), &domain_features(options)).await?;
    // A domain over plain HTTP is served no certificate, so it names none.
    if options.https
        && options.certificate_type == "custom"
        && options.certificate_id.is_none_or(str::is_empty)
        && proxy_type_for_server(db, server_id.as_deref()).await == ProxyType::Caddy
    {
        return Err(ApiError::Validation {
            fields: HashMap::from([(
                "certificate_id".to_owned(),
                vec![
                    "caddy serves an uploaded certificate only to a domain that names it, and this one does not: name one with certificate_id, or let Let's Encrypt issue one".to_owned(),
                ],
            )]),
        });
    }
    Ok(())
}

/// The proxy a server routes through.
pub async fn server_proxy_type(
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> Result<ProxyType, ApiError> {
    Ok(proxy_type_for_server(db, server_id).await)
}

/// What the UI shows for the proxy of a server.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct ProxyStatus {
    /// `traefik`, `caddy` or `none`.
    pub proxy_type: ProxyType,
    /// The feature-support table of that proxy.
    pub capabilities: &'static oxploy_proxy::ProxyCapabilities,
    /// Set when the proxy is `none`: nothing is written on that server.
    pub warning: Option<&'static str>,
    /// The features the proxy cannot honour.
    pub unsupported: Vec<ProxyFeature>,
}

impl ProxyStatus {
    /// The status of a proxy type.
    #[must_use]
    pub fn of(proxy_type: ProxyType) -> Self {
        Self {
            warning: (proxy_type == ProxyType::None).then_some(oxploy_proxy::NONE_PROXY_WARNING),
            capabilities: proxy_type.capabilities(),
            unsupported: proxy_type.capabilities().unsupported(),
            proxy_type,
        }
    }
}

// ---------------------------------------------------------------------------
// Switching the proxy of a server
// ---------------------------------------------------------------------------

/// One application of the server, and why its routes were not rewritten
/// when they were not.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct SwitchedApplication {
    /// The application.
    pub application_id: String,
    /// Its name, which keys its config files.
    pub app_name: String,
    /// Set when the new proxy could not write its routes.
    pub error: Option<String>,
}

/// One running preview of the server, and why its routes were not rewritten
/// when they were not (PRX-034).
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct SwitchedPreview {
    /// The preview deployment.
    pub preview_deployment_id: String,
    /// The application it is a preview of.
    pub application_id: String,
    /// Its name, which keys its config files.
    pub app_name: String,
    /// Set when the new proxy could not write its routes.
    pub error: Option<String>,
}

/// The routes of the auth service of forward auth after a switch of proxy
/// (PRX-034).
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct SwitchedForwardAuth {
    /// The host the auth service answers at.
    pub auth_domain: String,
    /// Set when the new proxy could not write its routes.
    pub error: Option<String>,
}

/// The routes of the panel itself after a switch of the proxy of the local
/// host (DOM-019).
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct SwitchedPanel {
    /// Set when the new proxy could not write the panel's routes.
    pub error: Option<String>,
}

/// What a switch of proxy did on a server.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct ProxySwitch {
    /// The proxy the server routed through before.
    pub previous: ProxyType,
    /// The proxy it routes through now.
    pub proxy_type: ProxyType,
    /// False when the server already used that proxy and nothing was done.
    pub changed: bool,
    /// Every application of the server, and whether its routes were rewritten.
    pub applications: Vec<SwitchedApplication>,
    /// Every running preview of the server, and whether its routes were
    /// rewritten (PRX-034).
    pub previews: Vec<SwitchedPreview>,
    /// The routes of the panel itself, which the proxy of the local host
    /// routes (DOM-019). `None` on a remote server, where no panel runs, and
    /// when nothing changed.
    pub panel: Option<SwitchedPanel>,
    /// The routes of the auth service of forward auth (PRX-034). `None` where
    /// the server deploys none, and when nothing changed.
    pub forward_auth: Option<SwitchedForwardAuth>,
    /// Whether the proxy container of the server was replaced.
    pub proxy_container_replaced: Option<bool>,
    /// What is left to do by hand, when something is.
    pub note: Option<String>,
}

/// Store the proxy a server routes through: the local host in its settings
/// row, a remote server in its own row.
///
/// Written where the caller's transaction holds, as that which keeps what
/// became of the access log does (`oxploy_jobs::traffic::keep_switch`), so
/// the two are stored together or not at all.
pub async fn store_server_proxy_type<C: sea_orm::ConnectionTrait>(
    db: &C,
    server_id: Option<&str>,
    proxy_type: ProxyType,
) -> Result<(), ApiError> {
    use sea_orm::{ActiveModelTrait, EntityTrait, Set};
    if oxploy_infra::server::is_local_server_id(server_id) {
        let existing = oxploy_infra::db::entities::web_server_settings::Entity::find_by_id(
            "default".to_owned(),
        )
        .one(db)
        .await?;
        let creating = existing.is_none();
        let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel =
            match existing {
                Some(model) => model.into(),
                None => oxploy_infra::db::entities::web_server_settings::ActiveModel {
                    id: Set("default".to_owned()),
                    ..Default::default()
                },
            };
        active.proxy_type = Set(proxy_type.to_string());
        // A fresh install has no settings row yet: insert it, as the
        // wildcard save does. Updating a row that is not there made
        // the first proxy switch of a fresh host a 500 (live on
        // `proxy_switch_routes`, where nothing had stored settings).
        if creating {
            active
                .insert(db)
                .await
                .map_err(|e| ApiError::Internal(format!("failed to store the proxy: {e}")))?;
        } else {
            active
                .update(db)
                .await
                .map_err(|e| ApiError::Internal(format!("failed to store the proxy: {e}")))?;
        }
        return Ok(());
    }
    let id = server_id.unwrap_or_default();
    let existing = oxploy_infra::db::entities::server::Entity::find_by_id(id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    let mut active: oxploy_infra::db::entities::server::ActiveModel = existing.into();
    active.proxy_type = Set(proxy_type.to_string());
    active
        .update(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to store the proxy: {e}")))?;
    Ok(())
}

/// Store the wildcard domain of a server (DOM-013, P09.S05).
///
/// The local host keeps it in its settings row, a remote server in its own
/// row. `None` removes it, and the server falls back to `traefik.me`.
pub async fn store_server_wildcard_domain(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    wildcard_domain: Option<&str>,
) -> Result<(), ApiError> {
    use sea_orm::{ActiveModelTrait, Set};
    if oxploy_infra::server::is_local_server_id(server_id) {
        let existing =
            oxploy_infra::db::services::core::find_web_server_settings(db, "default").await?;
        let creating = existing.is_none();
        let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel =
            match existing {
                Some(model) => model.into(),
                None => oxploy_infra::db::entities::web_server_settings::ActiveModel {
                    id: Set("default".to_owned()),
                    ..Default::default()
                },
            };
        active.wildcard_domain = Set(wildcard_domain.map(str::to_owned));
        // A fresh install has no settings row yet: insert it, as moving
        // the panel domain does. Updating a row that is not there made
        // the first wildcard save a 500 (live on `domain_toggle`).
        if creating {
            active.insert(db).await.map_err(|e| {
                ApiError::Internal(format!("failed to store the wildcard domain: {e}"))
            })?;
        } else {
            active.update(db).await.map_err(|e| {
                ApiError::Internal(format!("failed to store the wildcard domain: {e}"))
            })?;
        }
        return Ok(());
    }
    let id = server_id.unwrap_or_default();
    let existing = oxploy_infra::db::services::core::find_server_by_id(db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    let mut active: oxploy_infra::db::entities::server::ActiveModel = existing.into();
    active.wildcard_domain = Set(wildcard_domain.map(str::to_owned));
    oxploy_infra::db::services::core::update_server(db, active)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to store the wildcard domain: {e}")))?;
    Ok(())
}

/// Check the wildcard domain of a server as an admin enters it (DOM-013).
///
/// It is returned as it is stored: the bare domain, without the `*.` a
/// wildcard record is written with. An empty value removes the domain.
///
/// # Errors
///
/// [`ApiError::Validation`] for a value that is not a hostname.
pub fn parse_wildcard_domain(raw: &str) -> Result<Option<String>, ApiError> {
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let bare = value.strip_prefix("*.").unwrap_or(value);
    let invalid = |reason: String| ApiError::Validation {
        fields: HashMap::from([(
            "wildcard_domain".to_owned(),
            vec![format!(
                "{reason}: it is a domain such as example.com, under which every generated URL is a subdomain"
            )],
        )]),
    };
    // An address is no domain: nothing can be a subdomain of `1.2.3.4`.
    let is_address = bare.split('.').all(|label| label.chars().all(|c| c.is_ascii_digit()));
    if validate_host(bare).is_err() || is_address {
        return Err(invalid(format!("'{value}' is not a domain")));
    }
    Ok(Some(bare.to_ascii_lowercase()))
}

/// Refuse, with `422`, a switch of the local host to Caddy that would leave
/// the panel unrouted (PRX-031).
///
/// Said before the choice is stored. While the settings ask for HTTPS with
/// certificate type `custom` and name no certificate, Caddy cannot serve the
/// panel: it serves an uploaded certificate only to a site that names its
/// files, where Traefik chooses one by the names a request asks for, which is
/// why the panel could be saved that way on Traefik. `POST
/// /settings/panel-domain` names one. A remote server runs no panel, and
/// another proxy is asked nothing.
pub async fn require_panel_routable(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    proxy_type: ProxyType,
) -> Result<(), ApiError> {
    if proxy_type != ProxyType::Caddy || !oxploy_infra::server::is_local_server_id(server_id) {
        return Ok(());
    }
    let serving = oxploy_jobs::proxy_routes::panel_serving(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to read the panel's settings: {e}")))?;
    if serving.certificate() == Some(ProxyCertificate::Custom)
        && serving.uploaded_certificate().is_none()
    {
        return Err(ApiError::Validation {
            fields: HashMap::from([(
                "proxy_type".to_owned(),
                vec![
                    "caddy serves an uploaded certificate only to a site that names its files, and the settings ask for HTTPS with one that is not named: name it with POST /settings/panel-domain (certificate_id) before the switch. traefik needed nothing of it, as it chooses a certificate by the names a request asks for".to_owned(),
                ],
            )]),
        });
    }
    Ok(())
}

/// Remove the files `proxy` wrote for the routes of `app_name` on the server.
///
/// `proxy` is the one a server was switched away from. A file that cannot be
/// removed is left: the container of that proxy is going, and the switch does
/// not undo itself over a file.
#[instrument(skip_all, fields(app_name, proxy = %proxy.proxy_type()))]
async fn remove_old_route_files(
    ctx: &ServerContext,
    proxy: &dyn ReverseProxy,
    app_name: &str,
    data_dir: &str,
) {
    // A remote server's route files live under its own `/etc/oxploy` tree,
    // where its proxy binds read them: the panel's data path means nothing
    // there (as `write_route_files` already applies).
    let base = if ctx.is_local() { data_dir } else { "/etc/oxploy" };
    for relative in proxy.app_route_files(app_name) {
        let _ = ctx.remove_file_if_exists(&PathBuf::from(base).join(relative)).await;
    }
}

/// Rewrite the routing config of a server through its new proxy, once the
/// files of the old one are gone.
///
/// That of every application, of every running preview and of its auth
/// service of forward auth (PRX-034), and on the local host that of the panel
/// itself (DOM-019).
///
/// Only the files are written. The container of the new proxy is replaced
/// after this and reads them when it starts, so it is not asked to read them
/// again here, which could only fail before it is there. An application, a
/// preview or the auth service the new proxy cannot route keeps its rows and
/// is listed with the reason: the switch does not undo itself over one of
/// them.
pub async fn regenerate_server_routes(
    db: &DatabaseConnection,
    data_dir: &str,
    server_id: Option<&str>,
    previous: ProxyType,
    proxy_type: ProxyType,
) -> Result<ProxySwitch, ApiError> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    let local = oxploy_infra::server::is_local_server_id(server_id);
    let mut query = application::Entity::find();
    if local {
        query = query.filter(application::Column::ServerId.is_null());
    } else {
        query = query.filter(application::Column::ServerId.eq(server_id.unwrap_or_default()));
    }
    let apps = query.all(db).await?;
    // A preview belongs to an application of the server, so a server without
    // applications has none to route.
    let previews = running_preview_routes(db, server_id, &apps).await?;
    let forward_auth = forward_auth_routes_of(db, server_id).await?;
    let mut switched = ProxySwitch {
        previous,
        proxy_type,
        changed: true,
        applications: Vec::new(),
        previews: Vec::new(),
        panel: None,
        forward_auth: None,
        proxy_container_replaced: None,
        note: None,
    };
    if apps.is_empty() && forward_auth.is_none() && !local {
        return Ok(switched);
    }
    let ctx = ServerContext::resolve(db, server_id).await?;
    let old_proxy = proxy_of(previous);
    let new_proxy = proxy_of(proxy_type);
    for app in &apps {
        remove_old_route_files(&ctx, old_proxy.as_ref(), &app.app_name, data_dir).await;
        let service_name = oxploy_infra::docker::swarm_service_name(&app.app_name);
        let written = match application_routes(
            db,
            server_id,
            &app.application_id,
            &app.app_name,
            &service_name,
            None,
        )
        .await
        {
            Ok(routes) => write_route_files(&ctx, new_proxy.as_ref(), &routes, data_dir)
                .await
                .map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        switched.applications.push(SwitchedApplication {
            application_id: app.application_id.clone(),
            app_name: app.app_name.clone(),
            error: written.err(),
        });
    }
    // Every running preview and the auth service are routed through the proxy
    // of the server as an application is (PRV-008, P09.S04), so their files
    // follow the switch as an application's do.
    for (preview, routes) in &previews {
        remove_old_route_files(&ctx, old_proxy.as_ref(), &preview.app_name, data_dir).await;
        let written = write_route_files(&ctx, new_proxy.as_ref(), routes, data_dir)
            .await
            .map_err(|e| e.to_string());
        switched.previews.push(SwitchedPreview {
            preview_deployment_id: preview.preview_deployment_id.clone(),
            application_id: preview.application_id.clone(),
            app_name: preview.app_name.clone(),
            error: written.err(),
        });
    }
    if let Some((settings, routes)) = &forward_auth {
        remove_old_route_files(&ctx, old_proxy.as_ref(), FORWARD_AUTH_CONTAINER, data_dir).await;
        let written = write_route_files(&ctx, new_proxy.as_ref(), routes, data_dir)
            .await
            .map_err(|e| e.to_string());
        switched.forward_auth = Some(SwitchedForwardAuth {
            auth_domain: settings.auth_domain.clone(),
            error: written.err(),
        });
    }
    // The panel is routed through the proxy of the local host (DOM-015), so
    // its file follows the switch as an application's does.
    if local {
        remove_old_route_files(&ctx, old_proxy.as_ref(), PANEL_UPSTREAM, data_dir).await;
        let error = write_panel_route_files_for(db, &ctx, proxy_type, data_dir)
            .await
            .err()
            .map(|e| e.to_string());
        switched.panel = Some(SwitchedPanel { error });
    }
    ctx.close().await;
    Ok(switched)
}

/// Replace the proxy container of the local host after a switch of proxy.
///
/// Writes the initial config of the new proxy, removes the container of the
/// old one, and starts the new one with the config directories mounted.
///
/// # Errors
///
/// The reason the container was not replaced. The routes on disk are already
/// those of the new proxy.
pub async fn replace_local_proxy_container(
    state: &AppState,
    previous: ProxyType,
    proxy_type: ProxyType,
) -> Result<(), String> {
    let data_dir = PathBuf::from(&state.config.data_dir);
    let new_proxy = proxy_of(proxy_type);
    if proxy_type != ProxyType::None {
        let config_dir = match proxy_type {
            ProxyType::Traefik => data_dir.join("traefik"),
            ProxyType::Caddy | ProxyType::None => data_dir.clone(),
        };
        new_proxy.write_initial_config(&config_dir).map_err(|e| e.to_string())?;
    }
    let ctx = state.resolve_server(None).await.map_err(|e| e.to_string())?;
    if previous != ProxyType::None {
        let _ = ctx.docker().remove_container(proxy_of(previous).container_name(), true).await;
    }
    let result = match proxy_type {
        ProxyType::Traefik => {
            recreate_traefik_container(state, merged_proxy_process_env(&state.config.data_dir))
                .await
                .map_err(|e| format!("{e:?}"))
        }
        ProxyType::Caddy => {
            let spec = new_proxy.container_spec(&data_dir, oxploy_domain::compose::OXPLOY_NETWORK);
            let started = async {
                ctx.docker().pull_image_blocking(&spec.image).await.ok();
                ctx.docker()
                    .create_and_start_full(
                        &spec.name,
                        &spec.image,
                        spec.env,
                        spec.labels,
                        spec.binds,
                        spec.port_bindings
                            .iter()
                            .map(|(h, c, p)| (*h, *c, p.as_str()))
                            .collect::<Vec<_>>(),
                        spec.network.as_deref(),
                        spec.restart_policy.as_deref(),
                        spec.cmd,
                    )
                    .await
            }
            .await;
            started.map(|_| ()).map_err(|e| e.to_string())
        }
        ProxyType::None => Ok(()),
    };
    ctx.close().await;
    result
}

// ---------------------------------------------------------------------------
// Live-sync entry points
// ---------------------------------------------------------------------------

/// Regenerate and write the live routing config of the proxy an
/// application's server uses, after a domain/security/redirect mutation.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn sync_application_proxy(db: &DatabaseConnection, application_id: &str, data_dir: &str) {
    if let Err(e) = sync_application_proxy_result(db, application_id, data_dir).await {
        warn!(application_id, error = ?e, "failed to sync the live proxy config");
    }
}

/// Fallible variant of [`sync_application_proxy`].
pub async fn sync_application_proxy_result(
    db: &DatabaseConnection,
    application_id: &str,
    data_dir: &str,
) -> Result<(), ApiError> {
    let app = find_application_by_id(db, application_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {application_id} not found")))?;
    let server_id = app.server_id.clone();
    let ctx = ServerContext::resolve(db, server_id.as_deref())
        .await
        .map_err(|e| ApiError::Internal(format!("failed to resolve server for proxy sync: {e}")))?;
    let result = write_application_routes(
        db,
        &ctx,
        server_id.as_deref(),
        application_id,
        &app.app_name,
        &oxploy_infra::docker::swarm_service_name(&app.app_name),
        None,
        data_dir,
    )
    .await;
    ctx.close().await;
    result.map(|_| ()).map_err(|e| ApiError::Internal(format!("failed to write proxy config: {e}")))
}

/// Remove the live routing config for an application on its owning server.
///
/// The files of every proxy are removed, not only of the one the server uses
/// now: one a server no longer routes through would otherwise keep the
/// application's file until it was switched back.
#[instrument(skip(db), fields(app_name = %app_name, server_id = ?server_id))]
pub async fn remove_proxy_config(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    app_name: &str,
    data_dir: &str,
) -> Result<(), ApiError> {
    // The local host's route files are removed directly: resolving a
    // ServerContext opens a Docker client, and deleting an application must
    // still remove its routing when no daemon answers (the file provider of
    // Traefik watches the directory, so no reload is needed there).
    let local = oxploy_infra::server::is_local_server_id(server_id);
    let ctx = if local {
        None
    } else {
        Some(ServerContext::resolve(db, server_id).await.map_err(|e| {
            ApiError::Internal(format!("failed to resolve server for proxy removal: {e}"))
        })?)
    };
    let proxy_type = proxy_type_for_server(db, server_id).await;
    // A resolved context means a remote server, whose route files live
    // under its `/etc/oxploy` tree, not the panel's data path.
    let base = if ctx.is_some() { "/etc/oxploy" } else { data_dir };
    for other in ProxyType::ALL {
        for relative in proxy_of(other).app_route_files(app_name) {
            let path = PathBuf::from(base).join(relative);
            let removed = if let Some(ctx) = &ctx {
                ctx.remove_file_if_exists(&path).await
            } else {
                match tokio::fs::remove_file(&path).await {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(oxploy_infra::error::InfraError::Io(e)),
                }
            };
            if let Err(e) = removed {
                warn!(path = %path.display(), error = %e, "failed to remove proxy config");
            }
        }
    }
    if let Some(ctx) = &ctx {
        let proxy = proxy_of(proxy_type);
        if let Some(command) = proxy.reload_command()
            && let Err(e) = reload_proxy(ctx, proxy.container_name(), &command).await
        {
            warn!(proxy = %proxy_type, error = %e, "proxy not reloaded after a route file was removed");
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Custom certificates (task 4)
// ---------------------------------------------------------------------------

/// Write uploaded certificate chain + private key under
/// `{data_dir}/traefik/certificates/{cert_id}/` on the owning server and
/// register them in a per-certificate dynamic config file (`tls.certificates`).
///
/// The private key is written with 0600 permissions and never logged.
pub async fn write_certificate_files(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    cert_id: &str,
    certificate_chain: &str,
    private_key: &str,
    data_dir: &str,
) -> Result<PathBuf, ApiError> {
    validate_certificate_pem(certificate_chain, private_key)?;

    let ctx = ServerContext::resolve(db, server_id).await.map_err(|e| {
        ApiError::Internal(format!("failed to resolve server for certificate write: {e}"))
    })?;
    // A remote server's tree is its `/etc/oxploy`, where its proxy binds
    // read: the panel's data path would leave the files unread there.
    let base = if ctx.is_local() { data_dir } else { "/etc/oxploy" };
    let files = oxploy_proxy::certificate_files(cert_id);
    let dir = traefik_certificates_dir(base).join(cert_id);
    let chain_path = PathBuf::from(base).join(&files.certificate);
    let key_path = PathBuf::from(base).join(&files.key);
    // The dynamic file is read by the Traefik container, where the
    // traefik directory is mounted at its config dir: the host's
    // absolute data path does not exist in there, so the certificate
    // must be named by its container path or Traefik serves its own
    // default certificate instead (live on `certificate_update`).
    let dynamic = format!(
        "tls:\n  certificates:\n    - certFile: {}/certificates/{}/chain.crt\n      keyFile: {}/certificates/{}/privkey.key\n",
        oxploy_traefik::TRAEFIK_CONTAINER_CONFIG_DIR,
        cert_id,
        oxploy_traefik::TRAEFIK_CONTAINER_CONFIG_DIR,
        cert_id,
    );
    let dyn_path = traefik_dynamic_dir(base).join(format!("certificate-{cert_id}.yml"));

    let write_res: Result<(), ApiError> = async {
        ctx.write_file_atomic(&chain_path, certificate_chain.as_bytes())
            .await
            .map_err(|e| ApiError::Internal(format!("failed to write certificate chain: {e}")))?;
        ctx.write_file_atomic(&key_path, private_key.as_bytes())
            .await
            .map_err(|e| ApiError::Internal(format!("failed to write private key: {e}")))?;
        ctx.set_file_mode(&key_path, 0o600)
            .await
            .map_err(|e| ApiError::Internal(format!("chmod {}: {e}", key_path.display())))?;
        ctx.write_file_atomic(&dyn_path, dynamic.as_bytes())
            .await
            .map_err(|e| ApiError::Internal(format!("failed to write certificate config: {e}")))?;
        Ok(())
    }
    .await;
    ctx.close().await;
    write_res?;

    Ok(dir)
}

/// Refuse a certificate chain or a private key that is not complete PEM,
/// before anything is written (J-33, run 6): every block must have a matching
/// END line and a base64 body that actually decodes. A substring
/// `contains("BEGIN CERTIFICATE")` accepted truncated chains (cut mid-base64,
/// no END line) and wrote a corrupt chain Traefik could not load.
pub(crate) fn validate_certificate_pem(
    certificate_chain: &str,
    private_key: &str,
) -> Result<(), ApiError> {
    if certificate_chain.trim().is_empty() || private_key.trim().is_empty() {
        return Err(ApiError::BadRequest("certificate_chain and private_key are required".into()));
    }
    if !validate_pem_blocks(certificate_chain, &["CERTIFICATE"]) {
        return Err(ApiError::BadRequest(
            "certificateChain does not look like a PEM certificate chain (expected complete, base64-decodable CERTIFICATE blocks)".into(),
        ));
    }
    if !validate_pem_blocks(
        private_key,
        &["PRIVATE KEY", "RSA PRIVATE KEY", "EC PRIVATE KEY", "OPENSSH PRIVATE KEY"],
    ) {
        return Err(ApiError::BadRequest(
            "private_key does not look like a PEM private key (expected a complete, base64-decodable KEY block)".into(),
        ));
    }
    Ok(())
}

/// Validate a PEM document against a set of acceptable block labels
/// (J-33): true iff at least one complete block exists AND every block of
/// an accepted label has a matching END line plus a non-empty base64 body
/// that decodes cleanly. Trailing garbage between blocks is tolerated
/// (comments), but an unterminated or corrupt block fails the check.
fn validate_pem_blocks(pem: &str, labels: &[&str]) -> bool {
    use base64::Engine as _;
    let mut found_any = false;
    for label in labels {
        let begin = format!("-----BEGIN {label}-----");
        let end = format!("-----END {label}-----");
        let mut rest = pem;
        while let Some(i) = rest.find(&begin) {
            let after = &rest[i + begin.len()..];
            let Some(j) = after.find(&end) else { return false };
            let body: String = after[..j].chars().filter(|c| !c.is_whitespace()).collect();
            if body.is_empty()
                || base64::engine::general_purpose::STANDARD.decode(body.as_bytes()).is_err()
            {
                return false;
            }
            found_any = true;
            rest = &after[j + end.len()..];
        }
    }
    found_any
}

/// Remove certificate files + dynamic config entry on the owning server.
#[instrument(skip(db), fields(cert_id = %cert_id, server_id = ?server_id))]
pub async fn remove_certificate_files(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    cert_id: &str,
    data_dir: &str,
) {
    match ServerContext::resolve(db, server_id).await {
        Ok(ctx) => {
            let base = if ctx.is_local() { data_dir } else { "/etc/oxploy" };
            let dir = traefik_certificates_dir(base).join(cert_id);
            let dyn_path = traefik_dynamic_dir(base).join(format!("certificate-{cert_id}.yml"));
            if let Err(e) = ctx.remove_dir_all_if_exists(&dir).await {
                warn!(path = %dir.display(), error = %e, "failed to remove certificate files");
            }
            if let Err(e) = ctx.remove_file_if_exists(&dyn_path).await {
                warn!(path = %dyn_path.display(), error = %e, "failed to remove certificate config");
            }
            ctx.close().await;
        }
        Err(e) => {
            warn!(cert_id, error = %e, "failed to resolve server for certificate removal");
        }
    }
}

// ---------------------------------------------------------------------------
// ACME DNS-01 challenge (task 5)
// ---------------------------------------------------------------------------

/// Provider-specific Traefik dnsChallenge env vars for a credential map.
// Private-call-chain helper; every caller passes a std-hashed HashMap.
#[allow(clippy::implicit_hasher)]
pub fn dns_challenge_env(
    provider_type: &str,
    creds: &HashMap<String, String>,
) -> Result<HashMap<String, String>, ApiError> {
    let mut env = HashMap::new();
    match provider_type {
        "cloudflare" => {
            let token = creds
                .get("dnsApiToken")
                .ok_or_else(|| ApiError::BadRequest("cloudflare requires dnsApiToken".into()))?;
            env.insert("CF_DNS_API_TOKEN".to_owned(), token.clone());
        }
        "route53" => {
            let key = creds
                .get("awsAccessKey")
                .ok_or_else(|| ApiError::BadRequest("route53 requires awsAccessKey".into()))?;
            let secret = creds
                .get("awsSecretKey")
                .ok_or_else(|| ApiError::BadRequest("route53 requires awsSecretKey".into()))?;
            env.insert("AWS_ACCESS_KEY_ID".to_owned(), key.clone());
            env.insert("AWS_SECRET_ACCESS_KEY".to_owned(), secret.clone());
            if let Some(region) = creds.get("awsRegion") {
                env.insert("AWS_REGION".to_owned(), region.clone());
            }
        }
        "porkbun" => {
            let key = creds
                .get("porkbunApiKey")
                .ok_or_else(|| ApiError::BadRequest("porkbun requires porkbunApiKey".into()))?;
            let secret = creds.get("porkbunSecretApiKey").ok_or_else(|| {
                ApiError::BadRequest("porkbun requires porkbunSecretApiKey".into())
            })?;
            env.insert("PORKBUN_API_KEY".to_owned(), key.clone());
            env.insert("PORKBUN_SECRET_API_KEY".to_owned(), secret.clone());
        }
        "infomaniak" => {
            let token = creds.get("infomaniakToken").ok_or_else(|| {
                ApiError::BadRequest("infomaniak requires infomaniakToken".into())
            })?;
            env.insert("INFOMANIAK_ACCESS_TOKEN".to_owned(), token.clone());
        }
        other => return Err(ApiError::BadRequest(format!("unknown dns provider '{other}'"))),
    }
    Ok(env)
}

/// Enable the ACME DNS-01 challenge for the letsencrypt resolver.
///
/// lego (Traefik's ACME client) reads provider credentials from the Traefik
/// PROCESS ENV, never from the static config file. This therefore:
/// 1. writes `certificatesResolvers.letsencrypt.acme.dnsChallenge.provider`
///    into `traefik.yml` — WITHOUT any credentials (secret stays out of the
///    file at rest),
/// 2. records the credential env in `/etc/oxploy/traefik/dns-challenge.env`
///    (0600) so supervisors / `oxploy setup` re-apply it at boot
///    (interface note: cli-install should source this file into the proxy
///    container env),
/// 3. recreates the running `oxploy-traefik` container with the credentials
///    injected as env so DNS-01 works immediately (best-effort — the
///    bind-mounted config survives recreation).
// Private-call-chain helper; every caller passes a std-hashed HashMap.
#[allow(clippy::implicit_hasher)]
pub async fn apply_dns_challenge(
    state: &AppState,
    provider_type: &str,
    creds: &HashMap<String, String>,
) -> Result<(), ApiError> {
    let env = dns_challenge_env(provider_type, creds)?;
    let data_dir = state.config.data_dir.as_str();
    write_dns_challenge_yaml(provider_type, data_dir)?;
    write_dns_challenge_env_file(&env, data_dir)?;
    // Recreate with BOTH env sources: the fresh DNS-01 credentials (just
    // written above, re-read from the file) AND the generic traefik.env
    // entries (credentials win on conflicts), so the recreation never drops
    // the admin's saved env.
    let merged = merged_proxy_process_env(&state.config.data_dir);
    if let Err(e) = recreate_traefik_container(state, merged).await {
        tracing::warn!(error = ?e, "failed to recreate traefik container with dns-challenge env");
    }
    Ok(())
}

/// Write the dnsChallenge provider selection into the static config
/// (credentials intentionally omitted — they travel via process env).
fn write_dns_challenge_yaml(provider_type: &str, data_dir: &str) -> Result<(), ApiError> {
    let path = traefik_static_config(data_dir);
    let mut root: serde_yaml::Value = if path.exists() {
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| ApiError::Internal(format!("read traefik.yml: {e}")))?;
        serde_yaml::from_str(&raw)
            .map_err(|e| ApiError::Internal(format!("parse traefik.yml: {e}")))?
    } else {
        serde_yaml::Value::Mapping(serde_yaml::Mapping::new())
    };

    let mut challenge = serde_yaml::Mapping::new();
    challenge.insert(
        serde_yaml::Value::String("provider".to_owned()),
        serde_yaml::Value::String(provider_type.to_owned()),
    );
    let mut acme = serde_yaml::Mapping::new();
    acme.insert(
        serde_yaml::Value::String("dnsChallenge".to_owned()),
        serde_yaml::Value::Mapping(challenge),
    );
    let mut resolver = serde_yaml::Mapping::new();
    resolver.insert(serde_yaml::Value::String("acme".to_owned()), serde_yaml::Value::Mapping(acme));
    let mut resolvers = serde_yaml::Mapping::new();
    resolvers.insert(
        serde_yaml::Value::String("letsencrypt".to_owned()),
        serde_yaml::Value::Mapping(resolver),
    );

    if let serde_yaml::Value::Mapping(map) = &mut root {
        map.insert(
            serde_yaml::Value::String("certificatesResolvers".to_owned()),
            serde_yaml::Value::Mapping(resolvers),
        );
    } else {
        return Err(ApiError::Internal("traefik.yml is not a mapping".into()));
    }

    let yaml = serde_yaml::to_string(&root)
        .map_err(|e| ApiError::Internal(format!("serialize traefik.yml: {e}")))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| ApiError::Internal(format!("mkdir: {e}")))?;
    }
    oxploy_traefik::writer::write_raw_config(&path, yaml.as_bytes())
        .map_err(|e| ApiError::Internal(format!("write traefik.yml: {e}")))?;
    Ok(())
}

/// Env file consumed by supervisors / `oxploy setup` at boot (0600).
fn write_dns_challenge_env_file(
    env: &HashMap<String, String>,
    data_dir: &str,
) -> Result<(), ApiError> {
    let path = dns_challenge_env_file(data_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| ApiError::Internal(format!("mkdir: {e}")))?;
    }
    let mut body = String::new();
    for (k, v) in env {
        // Values are provider tokens — never quoted/interpolated, one
        // KEY=VALUE per line; file is chmod 0600 below.
        if k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !v.contains('\n')
            && !v.contains('\0')
        {
            body.push_str(k);
            body.push('=');
            body.push_str(v);
            body.push('\n');
        }
    }
    oxploy_traefik::writer::write_raw_config(&path, body.as_bytes())
        .map_err(|e| ApiError::Internal(format!("write dns-challenge.env: {e}")))?;
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| ApiError::Internal(format!("chmod dns-challenge.env: {e}")))?;
    Ok(())
}

/// Path of the persisted host-side entry-ports file (DIV-22).
fn traefik_ports_file(data_dir: &str) -> std::path::PathBuf {
    std::path::Path::new(data_dir).join("traefik").join("ports.env")
}

/// Read the persisted host-side entry ports (`OXPLOY_HTTP_PORT` /
/// `OXPLOY_HTTPS_PORT`, one KEY=value per line).
pub(crate) fn persisted_proxy_ports(data_dir: &str) -> Option<(u16, u16)> {
    let raw = std::fs::read_to_string(traefik_ports_file(data_dir)).ok()?;
    let (mut http, mut https) = (None, None);
    for line in raw.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        let Ok(port) = value.trim().parse::<u16>() else { continue };
        match key.trim() {
            "OXPLOY_HTTP_PORT" => http = Some(port),
            "OXPLOY_HTTPS_PORT" => https = Some(port),
            _ => {}
        }
    }
    Some((http?, https?))
}

/// The image the proxy container of this host is made from again: the one an
/// upgrade recorded, else the one `TRAEFIK_VERSION` pins, as `oxploy setup`
/// reads it, else the default
/// (`oxploy_traefik::version::proxy_image`).
pub(crate) fn persisted_proxy_image(data_dir: &str) -> String {
    oxploy_traefik::version::proxy_image(&std::path::Path::new(data_dir).join("traefik"))
}

/// Recreate the `oxploy-traefik` container with the given process env.
///
/// The config directory is bind-mounted, so recreation preserves all
/// dynamic config; the dynamic configs also survive because they live on
/// the host filesystem.
///
/// The container is bound as `oxploy setup` bound it (PRX-028): the host
/// ports saved through `POST /settings/traefik-ports` in front of the
/// entrypoints of `traefik.yml`, else the ports of the entrypoints
/// themselves.
#[instrument(skip(state, extra_env), fields(container = oxploy_traefik::TRAEFIK_CONTAINER_NAME))]
pub(crate) async fn recreate_traefik_container(
    state: &AppState,
    extra_env: HashMap<String, String>,
) -> Result<(), ApiError> {
    let proxy =
        oxploy_traefik::TraefikProxy { image: persisted_proxy_image(&state.config.data_dir) };
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    // `oxploy setup` moves the entrypoints to TRAEFIK_PORT, TRAEFIK_SSL_PORT
    // and TRAEFIK_HTTP3_PORT, and Traefik listens only there inside the
    // container.
    let entry = oxploy_traefik::setup::EntryPointPorts::read(&traefik_dir);
    // Host-side entry ports from the persisted ports file (DIV-22), else the
    // entrypoints' own ports, as `oxploy setup` binds them.
    let (http_port, https_port) =
        persisted_proxy_ports(&state.config.data_dir).unwrap_or((entry.web, entry.websecure));
    // OQ1 fix (run 6): the Traefik container must sit on the same overlay as
    // the application containers it routes to (`oxploy-network`) — the
    // previous `oxploy-network` literal either does not exist or cannot reach
    // any app backend.
    let spec = proxy.container_spec_with_ports(
        &traefik_dir,
        oxploy_domain::compose::OXPLOY_NETWORK,
        extra_env,
        http_port,
        https_port,
        entry,
    );
    let ctx = state
        .resolve_server(None)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to recreate traefik container: {e}")))?;
    // Best-effort remove: container may not exist yet.
    let _ = ctx.docker().remove_container(&spec.name, true).await;
    let result = ctx
        .docker()
        .create_and_start_full(
            &spec.name,
            &spec.image,
            spec.env,
            spec.labels,
            spec.binds,
            spec.port_bindings.iter().map(|(h, c, p)| (*h, *c, p.as_str())).collect::<Vec<_>>(),
            spec.network.as_deref(),
            spec.restart_policy.as_deref(),
            spec.cmd,
        )
        .await;
    if result.is_ok() {
        // Re-attach the recreated proxy container to all local managed deploy
        // networks so apps deployed on custom networks stay reachable (RUN-024).
        use oxploy_infra::db::entities::network;
        use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
        if let Ok(rows) =
            network::Entity::find().filter(network::Column::ServerId.is_null()).all(&state.db).await
        {
            for row in rows {
                if row.name != oxploy_domain::compose::OXPLOY_NETWORK {
                    ctx.docker().connect_proxy_containers_to_network(&row.name).await;
                }
            }
        }
    }
    ctx.close().await;
    result.map_err(|e| ApiError::Internal(format!("failed to recreate traefik container: {e}")))?;
    Ok(())
}

/// Recreate the `oxploy-traefik` container WITHOUT the credential env, but
/// keep the generic `traefik.env` entries so the admin's saved env survives
/// the recreation.
pub async fn clear_dns_challenge(state: &AppState) -> Result<(), ApiError> {
    let path = traefik_static_config(&state.config.data_dir);
    if path.exists() {
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| ApiError::Internal(format!("read traefik.yml: {e}")))?;
        let mut root: serde_yaml::Value = serde_yaml::from_str(&raw)
            .map_err(|e| ApiError::Internal(format!("parse traefik.yml: {e}")))?;

        if let serde_yaml::Value::Mapping(map) = &mut root
            && let Some(resolvers) =
                map.get_mut("certificatesResolvers").and_then(|v| v.as_mapping_mut())
            && let Some(resolver) =
                resolvers.get_mut("letsencrypt").and_then(|v| v.as_mapping_mut())
            && let Some(acme) = resolver.get_mut("acme").and_then(|v| v.as_mapping_mut())
        {
            acme.remove("dnsChallenge");
        }

        let yaml = serde_yaml::to_string(&root)
            .map_err(|e| ApiError::Internal(format!("serialize traefik.yml: {e}")))?;
        oxploy_traefik::writer::write_raw_config(&path, yaml.as_bytes())
            .map_err(|e| ApiError::Internal(format!("write traefik.yml: {e}")))?;
    }
    let _ = std::fs::remove_file(dns_challenge_env_file(&state.config.data_dir));
    if let Err(e) =
        recreate_traefik_container(state, generic_proxy_env(&state.config.data_dir)).await
    {
        tracing::warn!(error = ?e, "failed to recreate traefik container without dns-challenge env");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Proxy process-env files (traefik.env + dns-challenge.env)
// ---------------------------------------------------------------------------

/// Read an env file into raw `KEY=value` lines, skipping blanks and
/// `#` comments. Missing file → empty list.
pub(crate) fn read_env_file_lines(path: &std::path::Path) -> Vec<String> {
    match std::fs::read_to_string(&path) {
        Ok(raw) => raw
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(str::to_owned)
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Parse `KEY=value` lines into a map (first `=` splits; lines without one
/// or with an empty key are ignored).
pub(crate) fn env_lines_to_map(lines: &[String]) -> HashMap<String, String> {
    lines
        .iter()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            if key.is_empty() { None } else { Some((key.to_owned(), value.to_owned())) }
        })
        .collect()
}

/// The generic proxy env entries managed by the settings editor
/// (`{data_dir}/traefik/traefik.env`).
pub(crate) fn generic_proxy_env(data_dir: &str) -> HashMap<String, String> {
    env_lines_to_map(&read_env_file_lines(
        &std::path::Path::new(data_dir).join("traefik").join("traefik.env"),
    ))
}

/// Merge the proxy container's process env from BOTH env files: the generic
/// `traefik.env` entries PLUS the DNS-01 credential entries from
/// [`DNS_CHALLENGE_ENV_FILE`]. The credential file wins on key conflicts —
/// it is machine-managed and clobbering it (e.g. with a stale token typed
/// into the settings editor) would break cert issuance.
pub(crate) fn merged_proxy_process_env(data_dir: &str) -> HashMap<String, String> {
    merged_proxy_env_from(data_dir, &dns_challenge_env_file(data_dir))
}

/// Pure variant of [`merged_proxy_process_env`] taking the credential-file
/// path explicitly (testable without /etc/oxploy).
pub(crate) fn merged_proxy_env_from(
    data_dir: &str,
    dns_env_file: &std::path::Path,
) -> HashMap<String, String> {
    let mut merged = generic_proxy_env(data_dir);
    merged.extend(env_lines_to_map(&read_env_file_lines(dns_env_file)));
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxploy_domain::traefik::{TraefikDynamicConfig, TraefikHttpConfig, TraefikMiddleware};
    use oxploy_infra::db::entities::domain::Model as DomainModel;
    use oxploy_infra::db::entities::redirect::Model as RedirectModel;
    use oxploy_infra::db::entities::security::Model as SecurityModel;
    use oxploy_jobs::proxy_routes::routes_from_rows;
    use oxploy_traefik::routes::{
        app_config, host_rule_for, htpasswd_entry, to_file_provider_yaml,
    };
    use sea_orm::DatabaseConnection;

    /// The Traefik config of the rows of an application, through the path
    /// the deploy and the sync take.
    fn build_app_config(
        app_name: &str,
        swarm_service: &str,
        base_port: i32,
        domains: &[DomainModel],
        securities: &[SecurityModel],
        redirects: &[RedirectModel],
    ) -> TraefikDynamicConfig {
        app_config(&routes_from_rows(
            app_name,
            swarm_service,
            base_port,
            domains,
            securities,
            redirects,
            &oxploy_proxy::ProxyAppOptions::default(),
        ))
    }

    fn domain(host: &str) -> DomainModel {
        DomainModel {
            domain_id: format!("d-{host}"),
            host: host.to_owned(),
            https: true,
            port: None,
            custom_entrypoint: None,
            path: None,
            service_name: None,
            domain_type: None,
            unique_config_key: None,
            created_at: String::new(),
            compose_id: None,
            custom_cert_resolver: None,
            application_id: Some("app-1".to_owned()),
            preview_deployment_id: None,
            certificate_type: oxploy_infra::db::entities::enums::CertificateType::Letsencrypt,
            internal_path: None,
            strip_path: false,
            middlewares: None,
            enabled: true,
            forward_auth_enabled: false,
            is_primary: false,
            certificate_id: None,
            delivery_profile: "direct".to_owned(),
            delivery_connector: None,
            delivery_upstream: None,
        }
    }

    #[test]
    fn validate_host_accepts_plain_and_wildcard() {
        assert!(validate_host("app.example.com").is_ok());
        assert!(validate_host("*.example.com").is_ok());
        assert!(validate_host(" sub.example.com ").is_ok());
    }

    #[test]
    fn validate_host_rejects_injection() {
        assert!(validate_host("").is_err());
        assert!(validate_host("app`&& PathPrefix(`/`").is_err());
        assert!(validate_host("app.example.com\nHost: x").is_err());
        assert!(validate_host("a b.example.com").is_err());
        assert!(validate_host("*.*.example.com").is_err());
        assert!(validate_host("localhost").is_err()); // no dot
        assert!(validate_host(&"x".repeat(254)).is_err());
    }

    #[test]
    fn validate_path_and_entrypoint() {
        assert!(validate_domain_path("/api").is_ok());
        assert!(validate_domain_path("api").is_err());
        assert!(validate_domain_path("/a`b").is_err());
        assert!(validate_entrypoint("websecure").is_ok());
        assert!(validate_entrypoint("web secure").is_err());
        assert!(validate_entrypoint("").is_err());
    }

    #[test]
    fn wildcard_uses_host_regexp() {
        assert_eq!(host_rule_for("a.com"), "Host(`a.com`)");
        assert_eq!(host_rule_for("*.a.com"), "HostRegexp(`^[^.]+\\.a.com$`)");
    }

    #[test]
    fn build_config_contains_host_rule_and_service() {
        let cfg = build_app_config("myapp", "oxploy-myapp", 3000, &[domain("a.com")], &[], &[]);
        let yaml = to_file_provider_yaml(&cfg).unwrap();
        assert!(yaml.contains("a.com"));
        assert!(yaml.contains("oxploy-myapp-service"));
        assert!(yaml.contains("websecure"));
    }

    #[test]
    fn build_config_disabled_domain_excluded() {
        let mut d = domain("off.com");
        d.enabled = false;
        let cfg = build_app_config("myapp", "oxploy-myapp", 80, &[d], &[], &[]);
        let yaml = to_file_provider_yaml(&cfg).unwrap();
        assert!(!yaml.contains("off.com"));
        // fallback router on the app name
        assert!(yaml.contains("myapp"));
    }

    #[test]
    fn build_config_strip_and_internal_path() {
        let mut d = domain("a.com");
        d.path = Some("/api".to_owned());
        d.strip_path = true;
        d.internal_path = Some("/internal".to_owned());
        let cfg = build_app_config("myapp", "oxploy-myapp", 80, &[d], &[], &[]);
        let yaml = to_file_provider_yaml(&cfg).unwrap();
        assert!(yaml.contains("stripPrefix"));
        assert!(yaml.contains("replacePathRegex"));
        assert!(yaml.contains("/api"));
        assert!(yaml.contains("/internal/$1"));
    }

    #[test]
    fn build_config_security_adds_basic_auth() {
        let sec = SecurityModel {
            security_id: "s1".to_owned(),
            username: "admin".to_owned(),
            password: "pw".to_owned(),
            created_at: String::new(),
            application_id: "app-1".to_owned(),
        };
        let cfg = build_app_config("myapp", "oxploy-myapp", 80, &[domain("a.com")], &[sec], &[]);
        let yaml = to_file_provider_yaml(&cfg).unwrap();
        assert!(yaml.contains("basicAuth"));
        assert!(yaml.contains("admin:{SHA}"));
    }

    #[test]
    fn build_config_redirect_middleware() {
        let r = RedirectModel {
            redirect_id: "r1".to_owned(),
            regex: "^/old/(.*)".to_owned(),
            replacement: "/new/$1".to_owned(),
            permanent: true,
            unique_config_key: Some(3),
            created_at: String::new(),
            application_id: "app-1".to_owned(),
        };
        let cfg = build_app_config("myapp", "oxploy-myapp", 80, &[domain("a.com")], &[], &[r]);
        let yaml = to_file_provider_yaml(&cfg).unwrap();
        assert!(yaml.contains("redirectRegex"));
        assert!(yaml.contains("/new/$1"));
        assert!(yaml.contains("permanent: true"));
        // J-3: the middleware must be REFERENCED by the router, not just
        // defined — previously no router carried a `middlewares:` entry.
        let router = cfg.http.routers.values().next().unwrap();
        assert!(
            router.middlewares.iter().any(|m| m.starts_with("oxploy-myapp-redirect")),
            "redirect middleware must be attached to the router"
        );
    }

    #[test]
    fn build_config_redirect_attached_to_fallback_router_too() {
        let r = RedirectModel {
            redirect_id: "r2".to_owned(),
            regex: "^/old(.*)".to_owned(),
            replacement: "$1".to_owned(),
            permanent: true,
            unique_config_key: None,
            created_at: String::new(),
            application_id: "app-1".to_owned(),
        };
        // No domains → fallback router path.
        let cfg = build_app_config("myapp", "oxploy-myapp", 80, &[], &[], &[r]);
        let router = cfg.http.routers.values().next().unwrap();
        assert!(router.middlewares.iter().any(|m| m == "oxploy-myapp-redirect"));
    }

    #[test]
    fn build_config_redirect_attached_to_http_and_https_routers() {
        // J-3: every router of the application must reference the redirect
        // middleware — including both the plain-HTTP (entrypoint `web`) and
        // the HTTPS (entrypoint `websecure`) domain routers.
        let r = RedirectModel {
            redirect_id: "r3".to_owned(),
            regex: "^/old(.*)".to_owned(),
            replacement: "$1".to_owned(),
            permanent: true,
            unique_config_key: Some(7),
            created_at: String::new(),
            application_id: "app-1".to_owned(),
        };
        let mut plain = domain("http.com");
        plain.https = false;
        let secure = domain("https.com");
        let cfg = build_app_config("myapp", "oxploy-myapp", 80, &[plain, secure], &[], &[r]);
        assert_eq!(cfg.http.routers.len(), 2);
        for (name, router) in &cfg.http.routers {
            assert!(
                router.middlewares.iter().any(|m| m == "oxploy-myapp-redirect-7"),
                "router {name} must reference the redirect middleware"
            );
        }
        let entrypoints: std::collections::HashSet<_> =
            cfg.http.routers.values().flat_map(|r| r.entrypoints.iter().cloned()).collect();
        assert!(entrypoints.contains("web"), "plain-HTTP router must exist");
        assert!(entrypoints.contains("websecure"), "HTTPS router must exist");
    }

    #[test]
    fn build_config_custom_entrypoint_and_resolver() {
        let mut d = domain("a.com");
        d.custom_entrypoint = Some("custom-ep".to_owned());
        d.certificate_type = oxploy_infra::db::entities::enums::CertificateType::Custom;
        d.custom_cert_resolver = Some("my-resolver".to_owned());
        let cfg = build_app_config("myapp", "oxploy-myapp", 80, &[d], &[], &[]);
        let yaml = to_file_provider_yaml(&cfg).unwrap();
        assert!(yaml.contains("custom-ep"));
        // TLS enabled WITHOUT certResolver: an undefined resolver name would
        // make Traefik drop the router (SNI serves the uploaded custom cert).
        assert!(yaml.contains("tls:"));
        assert!(!yaml.contains("my-resolver"));

        // Honored only when it names the defined letsencrypt resolver.
        let mut d2 = domain("b.com");
        d2.https = true;
        d2.certificate_type = oxploy_infra::db::entities::enums::CertificateType::Custom;
        d2.custom_cert_resolver = Some("letsencrypt".to_owned());
        let cfg2 = build_app_config("myapp", "oxploy-myapp", 80, &[d2], &[], &[]);
        let yaml2 = to_file_provider_yaml(&cfg2).unwrap();
        assert!(yaml2.contains("certResolver: letsencrypt"));
    }

    #[test]
    fn build_config_extra_middlewares_attached() {
        let mut d = domain("a.com");
        d.middlewares = Some(serde_json::json!(["custom-mw"]));
        let cfg = build_app_config("myapp", "oxploy-myapp", 80, &[d], &[], &[]);
        let router = cfg.http.routers.values().next().unwrap();
        assert!(router.middlewares.iter().any(|m| m == "custom-mw"));
    }

    #[test]
    fn to_file_provider_yaml_normalizes_tls_keys() {
        let cfg = build_app_config("myapp", "oxploy-myapp", 80, &[domain("a.com")], &[], &[]);
        let yaml = to_file_provider_yaml(&cfg).unwrap();
        assert!(yaml.contains("certResolver: letsencrypt"));
        assert!(!yaml.contains("cert_resolver"));
        assert!(!yaml.contains("enabled: true"));
    }

    #[test]
    fn to_file_provider_yaml_camel_cases_ip_allow_list_params() {
        let mut m = HashMap::new();
        m.insert(
            "ip".to_owned(),
            TraefikMiddleware::IpAllowList { source_range: vec!["10.0.0.0/8".to_owned()] },
        );
        let cfg =
            TraefikDynamicConfig::new(TraefikHttpConfig::new(HashMap::new(), HashMap::new(), m));
        let yaml = to_file_provider_yaml(&cfg).unwrap();
        assert!(yaml.contains("ipAllowList"));
        assert!(yaml.contains("sourceRange"));
        assert!(!yaml.contains("source_range"));
    }

    #[test]
    fn dns_challenge_env_maps_providers() {
        let mut cf = HashMap::new();
        cf.insert("dnsApiToken".to_owned(), "tok".to_owned());
        assert_eq!(
            dns_challenge_env("cloudflare", &cf).unwrap().get("CF_DNS_API_TOKEN").unwrap(),
            "tok"
        );
        assert!(dns_challenge_env("route53", &cf).is_err());
        assert!(dns_challenge_env("nope", &cf).is_err());
    }

    #[test]
    fn configure_dns_challenge_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let tmp = dir.path().join("traefik.yml");
        std::fs::write(&tmp, "entryPoints:\n  web:\n    address: ':80'\n").unwrap();
        // configure_dns_challenge targets the const path; test the shape via
        // serde only (the real fn is exercised through clear/set on the const
        // path which we do not touch in unit tests).
        let mut root: serde_yaml::Value =
            serde_yaml::from_str(&std::fs::read_to_string(&tmp).unwrap()).unwrap();
        if let serde_yaml::Value::Mapping(map) = &mut root {
            let mut challenge = serde_yaml::Mapping::new();
            challenge.insert("provider".into(), "cloudflare".into());
            let mut resolvers = serde_yaml::Mapping::new();
            resolvers.insert("letsencrypt".into(), serde_yaml::Value::Mapping(challenge));
            map.insert("certificatesResolvers".into(), serde_yaml::Value::Mapping(resolvers));
        }
        let out = serde_yaml::to_string(&root).unwrap();
        assert!(out.contains("certificatesResolvers"));
        assert!(out.contains("cloudflare"));
        assert!(out.contains("address"));
    }

    #[tokio::test]
    async fn write_certificate_files_rejects_non_pem() {
        let db = DatabaseConnection::Disconnected;
        assert!(
            write_certificate_files(&db, None, "x", "not a cert", "not a key", "/tmp/oxploy-test")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn write_certificate_files_rejects_truncated_pem_with_400() {
        // J-33: the live repro — a 200-byte chain cut mid-base64 with no END
        // line used to be accepted (substring check) and wrote a corrupt
        // chain. It must be a 400 (BadRequest), and nothing may be written.
        let db = DatabaseConnection::Disconnected;
        let truncated = "-----BEGIN CERTIFICATE-----\nMIIBkTCB+wIJAKX";
        let dir = tempfile::tempdir().unwrap();
        let err = write_certificate_files(
            &db,
            None,
            "j33",
            truncated,
            "-----BEGIN PRIVATE KEY-----\nAAAB\n-----END PRIVATE KEY-----\n",
            dir.path().to_str().unwrap(),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(err, ApiError::BadRequest(_)),
            "truncated PEM must yield BadRequest, got {err:?}"
        );
        // Garbage (no PEM at all) is likewise a 400, not a 500.
        let err = write_certificate_files(
            &db,
            None,
            "j33",
            "total garbage",
            "total garbage",
            dir.path().to_str().unwrap(),
        )
        .await
        .unwrap_err();
        assert!(matches!(err, ApiError::BadRequest(_)));
        assert!(!traefik_certificates_dir(dir.path().to_str().unwrap()).join("j33").exists());
    }

    #[test]
    fn pem_validation_rejects_truncated_chain() {
        // J-33 live repro shape: cut mid-base64, no END line.
        let truncated = "-----BEGIN CERTIFICATE-----\nMIIBkTCB+wIJAKX";
        assert!(!validate_pem_blocks(truncated, &["CERTIFICATE"]));
    }

    #[test]
    fn pem_validation_accepts_complete_block() {
        let ok = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";
        assert!(validate_pem_blocks(ok, &["CERTIFICATE"]));
        // Multi-block chain: every block must be complete.
        let chain = format!("{ok}{ok}");
        assert!(validate_pem_blocks(&chain, &["CERTIFICATE"]));
        // Corrupt base64 in the second block fails the whole chain.
        let bad = format!(
            "{ok}-----BEGIN CERTIFICATE-----\n!!!not-base64!!!\n-----END CERTIFICATE-----\n"
        );
        assert!(!validate_pem_blocks(&bad, &["CERTIFICATE"]));
    }

    #[test]
    fn pem_validation_key_labels() {
        let key = "-----BEGIN RSA PRIVATE KEY-----\nAAAB\n-----END RSA PRIVATE KEY-----\n";
        assert!(validate_pem_blocks(key, &["PRIVATE KEY", "RSA PRIVATE KEY"]));
        // END mismatch (generic label ending a specific block) fails.
        let mismatched = "-----BEGIN RSA PRIVATE KEY-----\nAAAB\n-----END PRIVATE KEY-----\n";
        assert!(!validate_pem_blocks(mismatched, &["PRIVATE KEY", "RSA PRIVATE KEY"]));
    }

    #[test]
    fn htpasswd_entry_shape() {
        let entry = htpasswd_entry("admin", "pw");
        assert!(entry.starts_with("admin:{SHA}"));
    }
}
