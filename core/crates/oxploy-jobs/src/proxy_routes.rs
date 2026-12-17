//! Routing config of an application, through the `ReverseProxy` its server
//! routes with (D-08).
//!
//! The rows become a proxy-neutral [`ProxyAppRoutes`], the proxy of the
//! server renders them into files, and they are written through the
//! `ServerContext` of that server (D-05). The deploy, the domain, redirect
//! and basic-auth sync, and a change of proxy all take this one path.

use std::path::{Path, PathBuf};

use oxploy_caddy::CaddyProxy;
use oxploy_domain::RuntimeTarget;
use oxploy_domain::constants::DEFAULT_WILDCARD_DOMAIN;
use oxploy_infra::db::entities::enums::CertificateType;
use oxploy_infra::db::entities::{
    access_gate, application, domain, edge_rule, edge_settings, forward_auth_settings, network,
    redirect, security, server, server_traffic, web_server_settings,
};
use oxploy_infra::db::services::core::find_application_by_id;
use oxploy_infra::db::services::core::find_web_server_settings;
use oxploy_infra::error::InfraError;
use oxploy_infra::server::{FileApi, ServerContext, is_local_server_id};
use oxploy_proxy::{
    FORWARD_AUTH_CONTAINER, FORWARD_AUTH_PORT, NoProxy, PANEL_PORT, PANEL_UPSTREAM,
    ProxyAppOptions, ProxyAppRoutes, ProxyAuthUser, ProxyCertificate, ProxyContainerSpec,
    ProxyDisabledHost, ProxyError, ProxyForwardAuth, ProxyRedirect, ProxyRoute, ProxyType,
    ProxyWwwRedirect, ReverseProxy,
};
use oxploy_traefik::TraefikProxy;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};
use tracing::{instrument, warn};

/// What went wrong while writing or reloading an application's routes.
#[derive(Debug, thiserror::Error)]
pub enum ProxyRouteError {
    /// The proxy refused an option, or a value of the routes is invalid.
    #[error(transparent)]
    Proxy(#[from] ProxyError),
    /// A rendered file could not be written on the server.
    #[error("writing {}: {source}", path.display())]
    Write {
        /// The file, on the server.
        path: PathBuf,
        /// Why it failed.
        #[source]
        source: Box<InfraError>,
    },
    /// The files are written, but the running proxy did not read them again.
    #[error("reloading {container}: {message}")]
    Reload {
        /// The proxy container that was asked to reload.
        container: String,
        /// What it said.
        message: String,
    },
}

/// The implementation of a proxy type.
#[must_use]
pub fn proxy_of(proxy_type: ProxyType) -> Box<dyn ReverseProxy> {
    match proxy_type {
        ProxyType::Traefik => Box::new(TraefikProxy::default()),
        ProxyType::Caddy => Box::new(CaddyProxy::default()),
        ProxyType::None => Box::new(NoProxy),
    }
}

/// The proxy a server routes through (D-08).
///
/// The local host reads its `web_server_settings` row and falls back to
/// `OXPLOY_PROXY` while no row exists (a fresh install, where `oxploy setup`
/// put its choice nowhere else); a remote server reads its `proxy_type`
/// column. A value that is not a proxy type counts as Traefik, the default of
/// every install. The row wins where both name a proxy: a proxy switch stores
/// the new choice in the row, and an env var left over from the install must
/// not shadow it on every later read (UI-049, live in the browser stack).
pub async fn proxy_type_for_server(db: &DatabaseConnection, server_id: Option<&str>) -> ProxyType {
    let stored: Option<String> = if is_local_server_id(server_id) {
        match find_web_server_settings(db, "default").await.ok().flatten() {
            Some(settings) => Some(settings.proxy_type),
            None => std::env::var("OXPLOY_PROXY")
                .ok()
                .filter(|value| ProxyType::from_str_ci(value).is_ok()),
        }
    } else {
        server::Entity::find_by_id(server_id.unwrap_or_default())
            .one(db)
            .await
            .ok()
            .flatten()
            .map(|s| s.proxy_type)
    };
    stored.and_then(|s| ProxyType::from_str_ci(s.as_str()).ok()).unwrap_or(ProxyType::Traefik)
}

/// A port as the proxies take it. One out of range counts as `80`.
fn port_of(port: i32) -> u16 {
    u16::try_from(port).unwrap_or(80)
}

/// The routing options of an application's row, as every proxy renders them
/// (P09.S03).
#[must_use]
pub fn app_options(app: &application::Model) -> ProxyAppOptions {
    ProxyAppOptions {
        force_https: app.force_https,
        www_redirect: match app.www_redirect {
            oxploy_infra::db::entities::enums::WwwRedirect::None => ProxyWwwRedirect::None,
            oxploy_infra::db::entities::enums::WwwRedirect::Www => ProxyWwwRedirect::Www,
            oxploy_infra::db::entities::enums::WwwRedirect::NonWww => ProxyWwwRedirect::NonWww,
        },
        gzip: app.gzip,
        add_path_prefix: app.add_path_prefix.clone(),
    }
}

/// The wildcard domain default URLs of a server are generated under
/// (DOM-013), when it has one.
///
/// The local host reads its `web_server_settings` row; a remote server its own
/// row.
pub async fn wildcard_domain_for_server(
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> Option<String> {
    let stored = if is_local_server_id(server_id) {
        find_web_server_settings(db, "default").await.ok().flatten().and_then(|s| s.wildcard_domain)
    } else {
        server::Entity::find_by_id(server_id.unwrap_or_default())
            .one(db)
            .await
            .ok()
            .flatten()
            .and_then(|s| s.wildcard_domain)
    };
    stored.map(|w| w.trim().to_owned()).filter(|w| !w.is_empty())
}

/// The domain default URLs of a server are generated under: its own wildcard
/// domain, or `traefik.me` without one (DOM-013).
pub async fn default_wildcard_for_server(
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> String {
    wildcard_domain_for_server(db, server_id)
        .await
        .unwrap_or_else(|| DEFAULT_WILDCARD_DOMAIN.to_owned())
}

/// Turn the rows of an application into the routes every proxy renders.
///
/// Only an enabled domain becomes a route; a disabled one is listed in
/// `disabled_hosts`, so the proxy answers `404` on it
/// instead of leaving it to whatever it does with an address it does not know
/// (P09.S05).
///
/// The `securities` rows are expected opened: their passwords are the
/// plaintext the proxies hash ([`application_routes`] opens the sealed
/// stored values before calling this).
#[must_use]
pub fn routes_from_rows(
    app_name: &str,
    upstream: &str,
    base_port: i32,
    domains: &[domain::Model],
    securities: &[security::Model],
    redirects: &[redirect::Model],
    options: &ProxyAppOptions,
) -> ProxyAppRoutes {
    ProxyAppRoutes {
        app_name: app_name.to_owned(),
        upstream: upstream.to_owned(),
        base_port: port_of(base_port),
        routes: domains
            .iter()
            .filter(|d| d.enabled)
            .map(|d| ProxyRoute {
                host: d.host.clone(),
                https: d.https,
                path: d.path.clone().filter(|p| !p.is_empty()),
                strip_path: d.strip_path,
                internal_path: d.internal_path.clone().filter(|p| !p.is_empty()),
                service: d.service_name.clone().filter(|s| !s.is_empty()),
                port: port_of(d.port.unwrap_or(base_port)),
                custom_entrypoint: d.custom_entrypoint.clone().filter(|e| !e.is_empty()),
                certificate: match d.certificate_type {
                    oxploy_infra::db::entities::enums::CertificateType::Letsencrypt => {
                        ProxyCertificate::LetsEncrypt
                    }
                    oxploy_infra::db::entities::enums::CertificateType::Custom => {
                        ProxyCertificate::Custom
                    }
                    oxploy_infra::db::entities::enums::CertificateType::None => {
                        ProxyCertificate::None
                    }
                },
                certificate_id: d.certificate_id.clone().filter(|c| !c.is_empty()),
                custom_cert_resolver: d.custom_cert_resolver.clone(),
                extra_middlewares: parse_middleware_names(d.middlewares.as_ref()),
                forward_auth: d.forward_auth_enabled,
                edge_forward_auth: false,
                edge_cache: false,
                primary: d.is_primary,
            })
            .collect(),
        disabled_hosts: domains
            .iter()
            .filter(|d| !d.enabled)
            .map(|d| ProxyDisabledHost {
                host: d.host.clone(),
                https: d.https,
                certificate_id: d.certificate_id.clone().filter(|c| !c.is_empty()),
            })
            .collect(),
        redirects: redirects
            .iter()
            .map(|r| ProxyRedirect {
                regex: r.regex.clone(),
                replacement: r.replacement.clone(),
                permanent: r.permanent,
                unique_config_key: r.unique_config_key,
            })
            .collect(),
        basic_auth: securities
            .iter()
            .map(|s| ProxyAuthUser { username: s.username.clone(), password: s.password.clone() })
            .collect(),
        options: options.clone(),
        forward_auth: None,
        edge_forward_auth: None,
        access_log: false,
    }
}

/// The auth service deployed on a server (P09.S04), as its proxy reaches it.
///
/// `None` when the server runs none. The URL the user signs in at is the
/// auth domain of its settings.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] when the settings cannot be read.
pub async fn forward_auth_service(
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> Result<Option<ProxyForwardAuth>, ProxyError> {
    let mut query = forward_auth_settings::Entity::find();
    query = if is_local_server_id(server_id) {
        query.filter(forward_auth_settings::Column::ServerId.is_null())
    } else {
        query.filter(forward_auth_settings::Column::ServerId.eq(server_id.unwrap_or_default()))
    };
    let row = query
        .one(db)
        .await
        .map_err(|e| ProxyError::InvalidConfig(format!("forward-auth settings: {e}")))?;
    Ok(row.map(|row| {
        let mut service = ProxyForwardAuth::deployed();
        service.sign_in_url = format!(
            "{}://{}/oauth2/start",
            if row.https { "https" } else { "http" },
            row.auth_domain
        );
        service
    }))
}

/// Whether the project's asset cache is on (P25.S04, EDG-009).
async fn edge_cache_enabled(
    db: &DatabaseConnection,
    application_id: &str,
) -> Result<bool, ProxyError> {
    let load = |e: sea_orm::DbErr| ProxyError::InvalidConfig(format!("edge configuration: {e}"));
    let Some(app) = find_application_by_id(db, application_id).await.map_err(load)? else {
        return Ok(false);
    };
    let project_id =
        oxploy_infra::db::entities::environment::Entity::find_by_id(app.environment_id.clone())
            .one(db)
            .await
            .map_err(load)?
            .map(|env| env.project_id);
    let Some(project_id) = project_id else { return Ok(false) };
    let on = edge_settings::Entity::find()
        .filter(edge_settings::Column::ProjectId.eq(project_id))
        .all(db)
        .await
        .map_err(load)?
        .iter()
        .any(|s| s.cache_enabled);
    Ok(on)
}

/// The panel edge endpoint a route asks (P25.S01, O-8).
///
/// When the application's project has edge configuration: an enabled
/// rule, edge settings with attack mode, signatures or the asset cache
/// on, or an enabled access gate on the application. `None` when it has
/// none, and the routes carry no edge hook.
///
/// The sign-in (entry) URL is the public panel URL
/// (`OXPLOY_PUBLIC_URL`) plus the entry path, when one is configured;
/// without one Caddy serves the entry on the application's own host
/// (see the Caddy renderer) and Traefik answers carry the page.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] when the rows cannot be read.
pub async fn edge_forward_auth_service(
    db: &DatabaseConnection,
    application_id: &str,
) -> Result<Option<ProxyForwardAuth>, ProxyError> {
    let load = |e: sea_orm::DbErr| ProxyError::InvalidConfig(format!("edge configuration: {e}"));
    let Some(app) = find_application_by_id(db, application_id).await.map_err(load)? else {
        return Ok(None);
    };
    let project_id =
        oxploy_infra::db::entities::environment::Entity::find_by_id(app.environment_id.clone())
            .one(db)
            .await
            .map_err(load)?
            .map(|env| env.project_id);
    let Some(project_id) = project_id else { return Ok(None) };
    let has_rules = edge_rule::Entity::find()
        .filter(edge_rule::Column::ProjectId.eq(project_id.clone()))
        .filter(edge_rule::Column::Enabled.eq(true))
        .count(db)
        .await
        .map_err(load)?
        > 0;
    let settings_on = edge_settings::Entity::find()
        .filter(edge_settings::Column::ProjectId.eq(project_id))
        .all(db)
        .await
        .map_err(load)?
        .iter()
        .any(|s| s.attack_mode_enabled || s.signature_mode != "off" || s.cache_enabled);
    let gate_on = access_gate::Entity::find()
        .filter(access_gate::Column::ApplicationId.eq(application_id.to_owned()))
        .filter(access_gate::Column::Enabled.eq(true))
        .count(db)
        .await
        .map_err(load)?
        > 0;
    if !(has_rules || settings_on || gate_on) {
        return Ok(None);
    }
    let mut service = ProxyForwardAuth::edge_panel();
    if let Ok(public) = std::env::var("OXPLOY_PUBLIC_URL") {
        let public = public.trim().trim_end_matches('/');
        if !public.is_empty() {
            service.sign_in_url = format!("{public}{}", oxploy_proxy::EDGE_ENTRY_PATH);
        }
    }
    Ok(Some(service))
}

/// Whether the sites of a server are written with their `log` directive where
/// it routes through Caddy.
///
/// Its row of `server_traffic` says analytics are on (OBS-025), or the switch
/// of the request log keeps the log in (OBS-026, OBS-030). A server with no
/// row does not.
pub async fn access_log_on(db: &DatabaseConnection, server_id: Option<&str>) -> bool {
    server_traffic::Entity::find_by_id(server_id.map_or(crate::traffic::LOCAL_SERVER, |id| id))
        .one(db)
        .await
        .ok()
        .flatten()
        .is_some_and(|saved| saved.enabled || saved.request_log_on)
}

/// The routes of the auth service of a server (P09.S04): its auth domain
/// answers at the service, over the scheme and with the certificate of its
/// settings.
///
/// The uploaded certificate the settings name is written into the route
/// (PRX-027). Nothing on the auth domain is protected by forward auth. The
/// site logs its requests where the server counts its access log (OBS-025).
pub async fn forward_auth_routes(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    settings: &forward_auth_settings::Model,
) -> ProxyAppRoutes {
    ProxyAppRoutes {
        app_name: FORWARD_AUTH_CONTAINER.to_owned(),
        upstream: FORWARD_AUTH_CONTAINER.to_owned(),
        base_port: FORWARD_AUTH_PORT,
        routes: vec![ProxyRoute {
            host: settings.auth_domain.clone(),
            https: settings.https,
            path: None,
            strip_path: false,
            internal_path: None,
            service: None,
            port: FORWARD_AUTH_PORT,
            custom_entrypoint: None,
            certificate: match settings.certificate_type {
                oxploy_infra::db::entities::enums::CertificateType::Letsencrypt => {
                    ProxyCertificate::LetsEncrypt
                }
                oxploy_infra::db::entities::enums::CertificateType::Custom => {
                    ProxyCertificate::Custom
                }
                oxploy_infra::db::entities::enums::CertificateType::None => ProxyCertificate::None,
            },
            certificate_id: settings.certificate_id.clone().filter(|c| !c.is_empty()),
            custom_cert_resolver: settings.custom_cert_resolver.clone(),
            extra_middlewares: Vec::new(),
            forward_auth: false,
            edge_forward_auth: false,
            edge_cache: false,
            primary: false,
        }],
        disabled_hosts: Vec::new(),
        redirects: Vec::new(),
        basic_auth: Vec::new(),
        options: ProxyAppOptions::default(),
        forward_auth: None,
        edge_forward_auth: None,
        access_log: access_log_on(db, server_id).await,
    }
}

/// The middleware names of the `middlewares` JSON column of a domain.
#[must_use]
pub fn parse_middleware_names(value: Option<&serde_json::Value>) -> Vec<String> {
    value.and_then(serde_json::Value::as_array).map_or_else(Vec::new, |arr| {
        arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()
    })
}

/// Render the routes, write the files on the server, and make the proxy read
/// them again.
///
/// # Errors
///
/// [`ProxyRouteError::Proxy`] when the proxy cannot honour an option,
/// [`ProxyRouteError::Write`] for a file it cannot write, and
/// [`ProxyRouteError::Reload`] when the proxy did not reload.
#[instrument(skip_all, fields(app_name = %routes.app_name, proxy = %proxy.proxy_type()))]
pub async fn write_routes(
    ctx: &ServerContext,
    proxy: &dyn ReverseProxy,
    routes: &ProxyAppRoutes,
    data_dir: &str,
) -> Result<(), ProxyRouteError> {
    write_route_files(ctx, proxy, routes, data_dir).await?;
    if let Some(command) = proxy.reload_command() {
        reload(ctx, proxy.container_name(), &command).await?;
    }
    Ok(())
}

/// Remove the route files of `app_name` on `ctx` and make the server's proxy
/// read its files again (PRV-016).
///
/// The files of every proxy go, not only of the one the server routes through
/// now: one it no longer uses would keep the file until it was switched back.
/// What cannot be removed or reloaded is logged, as it is when a deploy writes
/// routes.
#[instrument(skip_all, fields(app_name))]
pub async fn remove_routes(
    ctx: &ServerContext,
    proxy_type: ProxyType,
    app_name: &str,
    data_dir: &str,
) {
    let base = routes_base_dir(ctx, data_dir);
    for other in ProxyType::ALL {
        for relative in proxy_of(other).app_route_files(app_name) {
            let path = Path::new(base).join(relative);
            if let Err(e) = ctx.remove_file_if_exists(&path).await {
                warn!(path = %path.display(), error = %e, "failed to remove a route file");
            }
        }
    }
    let proxy = proxy_of(proxy_type);
    if let Some(command) = proxy.reload_command()
        && let Err(e) = reload(ctx, proxy.container_name(), &command).await
    {
        warn!(proxy = %proxy_type, error = %e, "proxy not reloaded after a route file was removed");
    }
}

/// The directory route files go under on the server `ctx` names: the
/// panel's data directory where that is the panel host, and `/etc/oxploy`
/// on any other server, where provisioning made the tree (SRV-003) and the
/// proxy's binds read it from. Writing a remote server's routes under the
/// panel's own data path would leave them where no proxy looks.
fn routes_base_dir<'a>(ctx: &ServerContext, data_dir: &'a str) -> &'a str {
    if ctx.is_local() { data_dir } else { "/etc/oxploy" }
}

/// Write the files of the routes on the server and nothing else: the proxy
/// is not asked to read them again. The reconcile writes every file of a
/// server this way and reloads once at the end (PRX-020).
///
/// # Errors
///
/// [`ProxyRouteError::Proxy`] when the proxy cannot honour an option, and
/// [`ProxyRouteError::Write`] for a file it cannot write.
#[instrument(skip_all, fields(app_name = %routes.app_name, proxy = %proxy.proxy_type()))]
pub async fn write_route_files(
    ctx: &ServerContext,
    proxy: &dyn ReverseProxy,
    routes: &ProxyAppRoutes,
    data_dir: &str,
) -> Result<(), ProxyRouteError> {
    let base = routes_base_dir(ctx, data_dir);
    for file in proxy.render_app_routes(routes)? {
        let path = Path::new(base).join(&file.path);
        ctx.write_file_atomic(&path, &file.content)
            .await
            .map_err(|source| ProxyRouteError::Write { path, source: Box::new(source) })?;
    }
    Ok(())
}

/// Ask a running proxy container to read its files again.
///
/// # Errors
///
/// [`ProxyRouteError::Reload`] when the container cannot be reached or the
/// command fails.
pub async fn reload(
    ctx: &ServerContext,
    container: &str,
    command: &str,
) -> Result<(), ProxyRouteError> {
    let result = ctx.docker().exec_in_container(container, "sh", command).await.map_err(|e| {
        ProxyRouteError::Reload { container: container.to_owned(), message: e.to_string() }
    })?;
    if result.exit_code == 0 {
        return Ok(());
    }
    let stderr = result.stderr.trim();
    let message =
        if stderr.is_empty() { result.stdout.trim().to_owned() } else { stderr.to_owned() };
    Err(ProxyRouteError::Reload { container: container.to_owned(), message })
}

/// The routes of an application, read from its rows.
///
/// The base port is the application's first port row, `80` without one; a
/// deploy passes the port it just published instead. The auth service of the
/// server is the one a protected route asks.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] when the rows cannot be read.
#[instrument(skip_all, fields(application_id = %application_id, app_name = %app_name))]
pub async fn application_routes(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    application_id: &str,
    app_name: &str,
    service_name: &str,
    internal_port: Option<i32>,
) -> Result<ProxyAppRoutes, ProxyRouteError> {
    let load =
        |e: sea_orm::DbErr| ProxyError::InvalidConfig(format!("rows of the application: {e}"));
    let domains =
        oxploy_infra::db::services::infra::find_domains_by_application(db, application_id)
            .await
            .map_err(load)?;
    let mut securities =
        oxploy_infra::db::services::infra::find_securities_by_application(db, application_id)
            .await
            .map_err(load)?;
    // Open each sealed basic-auth password (P15.S03) before the rows become
    // routes: Traefik hashes it as htpasswd SHA-1 and Caddy as bcrypt, and
    // both need the plaintext. A sealed row whose key this process does not
    // hold fails the routes loudly instead of hashing the ciphertext;
    // legacy plaintext rows pass through unchanged.
    for security in &mut securities {
        security.password = crate::secrets::decrypt_stored(&security.password).map_err(|e| {
            ProxyError::InvalidConfig(format!("basic-auth password cannot be opened: {e}"))
        })?;
    }
    let redirects =
        oxploy_infra::db::services::infra::find_redirects_by_application(db, application_id)
            .await
            .map_err(load)?;
    // The routing options live on the application's own row.
    let options = find_application_by_id(db, application_id)
        .await
        .map_err(load)?
        .map_or_else(ProxyAppOptions::default, |app| app_options(&app));
    let base_port = match oxploy_infra::db::services::infra::find_ports_by_application(
        db,
        application_id,
    )
    .await
    {
        Ok(ports) => ports.first().map_or(80, |p| p.target_port),
        Err(e) => {
            warn!(error = %e, "failed to read ports for application, using 80 as the base port");
            80
        }
    };
    let mut routes = routes_from_rows(
        app_name,
        service_name,
        internal_port.unwrap_or(base_port),
        &domains,
        &securities,
        &redirects,
        &options,
    );
    routes.forward_auth = forward_auth_service(db, server_id).await?;
    routes.edge_forward_auth = edge_forward_auth_service(db, application_id).await?;
    if routes.edge_forward_auth.is_some() {
        for route in &mut routes.routes {
            route.edge_forward_auth = true;
            // Route static assets through the panel cache endpoint whenever the
            // edge hook is active; the endpoint serves from cache only when the
            // project's cache is enabled and otherwise bypasses to origin.
            route.edge_cache = true;
        }
    }
    routes.access_log = access_log_on(db, server_id).await;
    Ok(routes)
}

/// Write the routes of an application, read from its rows, through the proxy
/// of its server.
///
/// The base port is the application's first port row, `80` without one; a
/// deploy passes the port it just published instead.
///
/// # Errors
///
/// [`ProxyRouteError::Proxy`] when the proxy cannot honour an option or the
/// rows cannot be read, [`ProxyRouteError::Write`] and
/// [`ProxyRouteError::Reload`] as for [`write_routes`].
// The caller names an application and where it runs; a struct for eight
// values would only move them.
#[allow(clippy::too_many_arguments)]
#[instrument(skip_all, fields(application_id = %application_id, app_name = %app_name))]
pub async fn write_application_routes(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    server_id: Option<&str>,
    application_id: &str,
    app_name: &str,
    service_name: &str,
    internal_port: Option<i32>,
    data_dir: &str,
) -> Result<ProxyType, ProxyRouteError> {
    let proxy_type = proxy_type_for_server(db, server_id).await;
    let proxy = proxy_of(proxy_type);
    let routes =
        application_routes(db, server_id, application_id, app_name, service_name, internal_port)
            .await?;
    write_routes(ctx, proxy.as_ref(), &routes, data_dir).await?;
    Ok(proxy_type)
}

/// The routes of a preview deployment: one host under the wildcard, over
/// plain HTTP.
#[must_use]
pub fn preview_routes(
    preview_app_name: &str,
    service_name: &str,
    internal_port: Option<i32>,
    wildcard: &str,
) -> ProxyAppRoutes {
    ProxyAppRoutes {
        app_name: preview_app_name.to_owned(),
        upstream: service_name.to_owned(),
        base_port: port_of(internal_port.unwrap_or(80)),
        routes: vec![ProxyRoute {
            host: format!("{preview_app_name}.{wildcard}"),
            https: false,
            path: None,
            strip_path: false,
            internal_path: None,
            service: None,
            port: port_of(internal_port.unwrap_or(80)),
            custom_entrypoint: None,
            certificate: ProxyCertificate::None,
            certificate_id: None,
            custom_cert_resolver: None,
            extra_middlewares: Vec::new(),
            forward_auth: false,
            edge_forward_auth: false,
            edge_cache: false,
            primary: false,
        }],
        disabled_hosts: Vec::new(),
        redirects: Vec::new(),
        basic_auth: Vec::new(),
        options: ProxyAppOptions::default(),
        forward_auth: None,
        edge_forward_auth: None,
        access_log: false,
    }
}

/// Whether what a template rendered can be the host of a route.
fn is_route_host(host: &str) -> bool {
    !host.is_empty()
        && host.contains('.')
        && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// The routes of a preview deployment, as its application gives them
/// (P05.S06, PRV-008).
///
/// The application's URL template makes one host of each of its enabled
/// domains: `{{pr_id}}` is the number of the pull request and `{{domain}}` the
/// domain. A template naming `https://` serves its host over HTTPS with a
/// certificate from Let's Encrypt; one naming `http://`, or no scheme, over
/// plain HTTP.
///
/// The host it always had, the preview under `wildcard` over plain HTTP
/// ([`preview_routes`]), stands for an application with no enabled domain
/// whose template renders to a host, for a preview whose number is not known
/// (`pr_number` is `None`), and when its domains cannot be read.
pub async fn preview_routes_of(
    db: &DatabaseConnection,
    app: &application::Model,
    preview_app_name: &str,
    pr_number: Option<u64>,
    internal_port: Option<i32>,
    wildcard: &str,
) -> ProxyAppRoutes {
    let mut routes = preview_routes(
        preview_app_name,
        &oxploy_infra::docker::swarm_service_name(preview_app_name),
        internal_port,
        wildcard,
    );
    routes.access_log = access_log_on(db, app.server_id.as_deref()).await;
    let Some(pr_number) = pr_number else {
        return routes;
    };
    let domains = match oxploy_infra::db::services::infra::find_domains_by_application(
        db,
        &app.application_id,
    )
    .await
    {
        Ok(domains) => domains,
        Err(e) => {
            warn!(
                application_id = %app.application_id,
                error = %e,
                "failed to read the domains of an application for the routes of its preview"
            );
            return routes;
        }
    };
    let template = app.preview_url_template.as_deref().unwrap_or_default();
    let base = routes.routes[0].clone();
    let hosts: Vec<ProxyRoute> = domains
        .iter()
        .filter(|domain| domain.enabled)
        .filter_map(|domain| {
            let address = oxploy_domain::preview::render_preview_url_template(
                template,
                pr_number,
                &domain.host,
            );
            let (host, https) = oxploy_domain::preview::split_preview_address(&address);
            is_route_host(&host).then(|| ProxyRoute {
                host,
                https,
                certificate: if https {
                    ProxyCertificate::LetsEncrypt
                } else {
                    ProxyCertificate::None
                },
                ..base.clone()
            })
        })
        .collect();
    if !hosts.is_empty() {
        routes.routes = hosts;
    }
    routes
}

/// Where the routes of an application, a preview or the panel are served at:
/// `http://` or `https://` and the host of each route.
#[must_use]
pub fn route_addresses(routes: &ProxyAppRoutes) -> Vec<String> {
    routes
        .routes
        .iter()
        .map(|route| format!("{}://{}", if route.https { "https" } else { "http" }, route.host))
        .collect()
}

// ---------------------------------------------------------------------------
// The panel's own routes (DOM-015, DOM-017, DOM-020, DOM-021)
// ---------------------------------------------------------------------------

/// Where the settings of the local host have the panel answer, and how its
/// addresses are served (DOM-015, DOM-017, DOM-020).
#[derive(Debug, Clone)]
pub struct PanelServing {
    /// Every address the proxy routes to the panel, its own domain first and
    /// the ones it was reached at before after it.
    pub addresses: Vec<String>,
    /// Whether the settings ask for HTTPS.
    pub https: bool,
    /// The certificate type the settings name.
    pub certificate_type: CertificateType,
    /// The uploaded certificate the settings name, by the id of its row, when
    /// they name one (DOM-021).
    pub certificate_id: Option<String>,
}

impl PanelServing {
    /// The certificate each address of the panel is served with over HTTPS,
    /// or `None` when they are served over plain HTTP (DOM-020): the settings
    /// do not ask for HTTPS, or the certificate type is `none`, which names
    /// no certificate to serve them with.
    #[must_use]
    pub fn certificate(&self) -> Option<ProxyCertificate> {
        if !self.https {
            return None;
        }
        match self.certificate_type {
            CertificateType::Letsencrypt => Some(ProxyCertificate::LetsEncrypt),
            CertificateType::Custom => Some(ProxyCertificate::Custom),
            CertificateType::None => None,
        }
    }

    /// The uploaded certificate each address of the panel is served with, by
    /// the id of its row, when [`Self::certificate`] is `Custom` and the
    /// settings name one (DOM-021). Another certificate type names none,
    /// whatever the settings hold: Traefik chooses an uploaded certificate by
    /// the names it covers, and a Caddy site block has to name the files.
    #[must_use]
    pub fn uploaded_certificate(&self) -> Option<&str> {
        (self.certificate() == Some(ProxyCertificate::Custom))
            .then_some(self.certificate_id.as_deref())
            .flatten()
    }
}

/// The routes of the panel: one per address it answers at (DOM-015,
/// DOM-017).
///
/// Each address is served over HTTPS with the certificate the settings name,
/// the uploaded one by its id (DOM-021), or over plain HTTP without one
/// (DOM-020).
#[must_use]
pub fn panel_routes(serving: &PanelServing) -> ProxyAppRoutes {
    let certificate = serving.certificate();
    ProxyAppRoutes {
        app_name: PANEL_UPSTREAM.to_owned(),
        upstream: PANEL_UPSTREAM.to_owned(),
        base_port: PANEL_PORT,
        routes: serving
            .addresses
            .iter()
            .map(|host| ProxyRoute {
                host: host.clone(),
                https: certificate.is_some(),
                path: None,
                strip_path: false,
                internal_path: None,
                service: None,
                port: PANEL_PORT,
                custom_entrypoint: None,
                certificate: certificate.unwrap_or(ProxyCertificate::None),
                certificate_id: serving.uploaded_certificate().map(str::to_owned),
                custom_cert_resolver: None,
                extra_middlewares: Vec::new(),
                forward_auth: false,
                edge_forward_auth: false,
                edge_cache: false,
                primary: false,
            })
            .collect(),
        disabled_hosts: Vec::new(),
        redirects: Vec::new(),
        basic_auth: Vec::new(),
        options: ProxyAppOptions::default(),
        forward_auth: None,
        edge_forward_auth: None,
        access_log: false,
    }
}

/// Where the settings of the local host have the panel answer: the addresses
/// they keep for it, else its domain, else the nip.io name of the server's
/// address (DOM-015), and how they are served.
#[must_use]
pub fn panel_serving_of(settings: Option<&web_server_settings::Model>) -> PanelServing {
    let stored = settings
        .and_then(|s| s.panel_domains.as_ref())
        .map(|value| oxploy_domain::panel_domain::parse_stored_addresses(Some(value)));
    PanelServing {
        addresses: oxploy_domain::panel_domain::panel_addresses(
            stored.as_deref(),
            settings.and_then(|s| s.host.as_deref()),
            settings.and_then(|s| s.server_ip.as_deref()),
        ),
        https: settings.is_some_and(|s| s.https),
        certificate_type: settings.map_or(CertificateType::None, |s| s.certificate_type),
        certificate_id: settings.and_then(|s| s.certificate_id.clone()).filter(|id| !id.is_empty()),
    }
}

/// [`panel_serving_of`] of the settings row of the local host.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] when the settings cannot be read.
pub async fn panel_serving(db: &DatabaseConnection) -> Result<PanelServing, ProxyError> {
    find_web_server_settings(db, "default")
        .await
        .map(|settings| panel_serving_of(settings.as_ref()))
        .map_err(|e| ProxyError::InvalidConfig(format!("web server settings: {e}")))
}

/// Remove the files of the panel's routes as `proxy` writes them, so nothing
/// routes to the container of the panel.
///
/// # Errors
///
/// [`ProxyRouteError::Write`] for a file the server refuses to remove.
async fn remove_panel_route_files(
    ctx: &ServerContext,
    proxy: &dyn ReverseProxy,
    data_dir: &str,
) -> Result<(), ProxyRouteError> {
    let base = routes_base_dir(ctx, data_dir);
    for relative in proxy.app_route_files(PANEL_UPSTREAM) {
        let path = Path::new(base).join(relative);
        ctx.remove_file_if_exists(&path)
            .await
            .map_err(|source| ProxyRouteError::Write { path, source: Box::new(source) })?;
    }
    Ok(())
}

/// Write the files of the panel's routes as `proxy_type` renders them, and
/// nothing else: the proxy is not asked to read them again.
///
/// A proxy container that starts after reads them then, which is why the
/// routes are written this way before a proxy container is replaced: asking
/// one that is not there yet would fail.
///
/// With no address to serve it at, the file an earlier one left is removed,
/// so nothing routes to the container of the panel.
///
/// The answer is whether files were written: none are when the proxy is
/// `none`, or the panel has no address.
///
/// `access_log` is what the panel's site is written with where that is not
/// left to what the server has saved (OBS-025): on, or off, whatever is
/// saved.
///
/// # Errors
///
/// [`ProxyRouteError::Proxy`] when the settings cannot be read or the proxy
/// cannot serve the panel as they ask, and [`ProxyRouteError::Write`] for a
/// file it cannot write or remove.
/// Published status page custom domains that the proxy should route to the panel.
async fn status_page_domains(db: &DatabaseConnection) -> Result<Vec<String>, ProxyError> {
    use oxploy_infra::db::entities::status_page;
    let rows = status_page::Entity::find()
        .filter(status_page::Column::Published.eq(true))
        .all(db)
        .await
        .map_err(|e| ProxyError::InvalidConfig(format!("status pages: {e}")))?;
    Ok(rows
        .into_iter()
        .filter_map(|p| p.domain)
        .map(|h| oxploy_domain::managed_dns::normalize_host(&h))
        .filter(|h| !h.is_empty())
        .collect())
}

pub(crate) async fn write_panel_route_files_as(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    proxy_type: ProxyType,
    data_dir: &str,
    access_log: Option<bool>,
) -> Result<bool, ProxyRouteError> {
    if proxy_type == ProxyType::None {
        return Ok(false);
    }
    let proxy = proxy_of(proxy_type);
    let mut serving = panel_serving(db).await?;
    // Route published status page custom domains to the panel too (APM-013).
    for host in status_page_domains(db).await? {
        if !serving.addresses.contains(&host) {
            serving.addresses.push(host);
        }
    }
    if serving.addresses.is_empty() {
        remove_panel_route_files(ctx, proxy.as_ref(), data_dir).await?;
        return Ok(false);
    }
    let mut routes = panel_routes(&serving);
    routes.access_log = match access_log {
        Some(access_log) => access_log,
        None => access_log_on(db, ctx.server_id()).await,
    };
    write_route_files(ctx, proxy.as_ref(), &routes, data_dir).await?;
    Ok(true)
}

/// Write the files of the panel's routes for `proxy_type` (DOM-019).
///
/// That is the proxy the local host was just switched to, which reads them
/// when its container starts. A switch passes the proxy it switches to, as it
/// does for every application, rather than leaving it to be read again.
///
/// # Errors
///
/// [`ProxyRouteError::Proxy`] when the settings cannot be read or the proxy
/// cannot serve the panel as they ask, and [`ProxyRouteError::Write`] for a
/// file it cannot write or remove.
pub async fn write_panel_route_files_for(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    proxy_type: ProxyType,
    data_dir: &str,
) -> Result<(), ProxyRouteError> {
    write_panel_route_files_as(db, ctx, proxy_type, data_dir, None).await.map(|_| ())
}

/// Write the files of the panel's routes through the proxy of the local host
/// and nothing else: the proxy is not asked to read them again.
///
/// With no address to serve it at, the file an earlier one left is removed,
/// so nothing routes to the container of the panel.
///
/// The answer is the proxy the files were written for, or `None` when there
/// was nothing to write: the proxy is `none`, or the panel has no address.
///
/// # Errors
///
/// [`ProxyRouteError::Proxy`] when the settings cannot be read or the proxy
/// cannot serve the panel as they ask, and [`ProxyRouteError::Write`] for a
/// file it cannot write or remove.
pub async fn write_panel_route_files(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    data_dir: &str,
) -> Result<Option<ProxyType>, ProxyRouteError> {
    let proxy_type = proxy_type_for_server(db, ctx.server_id()).await;
    let written = write_panel_route_files_as(db, ctx, proxy_type, data_dir, None).await?;
    Ok(written.then_some(proxy_type))
}

/// Write the routes of the panel through the proxy of the local host, and
/// make it read them again.
///
/// # Errors
///
/// [`ProxyRouteError::Proxy`] when the settings cannot be read or the proxy
/// cannot serve the panel as they ask, [`ProxyRouteError::Write`] for a file
/// it cannot write or remove, and [`ProxyRouteError::Reload`] when the proxy
/// did not read them again.
#[instrument(skip_all)]
pub async fn write_panel_routes(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    data_dir: &str,
) -> Result<ProxyType, ProxyRouteError> {
    let proxy_type = proxy_type_for_server(db, ctx.server_id()).await;
    if write_panel_route_files_as(db, ctx, proxy_type, data_dir, None).await? {
        let proxy = proxy_of(proxy_type);
        if let Some(command) = proxy.reload_command() {
            reload(ctx, proxy.container_name(), &command).await?;
        }
    }
    Ok(proxy_type)
}

// ---------------------------------------------------------------------------
// The first config and the container of a server's proxy (PRX-025)
// ---------------------------------------------------------------------------

/// Write the first config of a proxy on a server through its context, as
/// `oxploy setup` leaves it on the local host (PRX-025).
///
/// The directories are made, and a file is written where none is, or where
/// the proxy replaces one that is there; any other is left as it is. `none`
/// has no first config.
///
/// # Errors
///
/// [`ProxyRouteError::Write`] for a directory or a file the server refuses.
pub async fn write_initial_config(
    ctx: &ServerContext,
    proxy: &dyn ReverseProxy,
    data_dir: &str,
) -> Result<(), ProxyRouteError> {
    let config = proxy.initial_config();
    // The paths are on the server the context names: the panel's own data
    // directory where that is the panel host, and the tree provisioning
    // makes (SRV-003) on any other server.
    let data_dir = if ctx.is_local() { data_dir } else { "/etc/oxploy" };
    for directory in &config.directories {
        let path = Path::new(data_dir).join(directory);
        ctx.create_dir_all(&path)
            .await
            .map_err(|source| ProxyRouteError::Write { path, source: Box::new(source) })?;
    }
    for file in &config.files {
        let path = Path::new(data_dir).join(&file.path);
        let existing = ctx.files().read(&path).await.ok();
        let content = match (&existing, file.replace_existing) {
            (Some(bytes), Some(replace)) => replace(bytes),
            (Some(_), None) => None,
            (None, _) => Some(file.content.clone()),
        };
        let Some(content) = content else { continue };
        if existing.as_deref() == Some(content.as_slice()) {
            continue;
        }
        ctx.write_file_atomic(&path, &content).await.map_err(|source| ProxyRouteError::Write {
            path: path.clone(),
            source: Box::new(source),
        })?;
        if let Some(mode) = file.mode {
            ctx.set_file_mode(&path, mode)
                .await
                .map_err(|source| ProxyRouteError::Write { path, source: Box::new(source) })?;
        }
    }
    Ok(())
}

/// Replace the proxy container of a server after its proxy was switched
/// (PRX-025).
///
/// The first config of the new proxy is written through the `ServerContext`
/// of the server (D-05), the container of the old proxy is removed, the image
/// of the new one is pulled there, and its container is started on the shared
/// network and joined to the other networks of the server. `none` starts
/// nothing: only the old container goes. The routes on disk are the new
/// proxy's already: the caller wrote them.
///
/// # Errors
///
/// Why the container was not replaced: the server could not be reached, its
/// first config could not be written, or the container could not be started.
/// An image that cannot be pulled is logged and gone on with, as `oxploy
/// setup` does, since the server may hold it already.
pub async fn replace_proxy_container(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    data_dir: &str,
    previous: ProxyType,
    proxy_type: ProxyType,
) -> Result<(), String> {
    let ctx = ServerContext::resolve(db, server_id)
        .await
        .map_err(|e| format!("the server could not be reached: {e}"))?;
    let replaced = replace_on(&ctx, db, server_id, data_dir, previous, proxy_type).await;
    ctx.close().await;
    replaced
}

async fn replace_on(
    ctx: &ServerContext,
    db: &DatabaseConnection,
    server_id: Option<&str>,
    data_dir: &str,
    previous: ProxyType,
    proxy_type: ProxyType,
) -> Result<(), String> {
    let proxy = proxy_of(proxy_type);
    write_initial_config(ctx, proxy.as_ref(), data_dir)
        .await
        .map_err(|e| format!("the first config of the new proxy could not be written: {e}"))?;
    if previous != ProxyType::None {
        let _ = ctx.docker().remove_container(proxy_of(previous).container_name(), true).await;
    }
    let Some(spec) = proxy_container_spec(ctx, data_dir, proxy_type).await else {
        return Ok(());
    };
    start_proxy_on(ctx, db, server_id, spec, proxy.container_name()).await
}

/// Make sure the proxy a server routes through runs there, as provisioning
/// leaves a server (SRV-003).
///
/// The first config of the proxy is written through the `ServerContext` of
/// the server (D-05), as [`replace_proxy_container`] writes it. A container
/// of the proxy that is there already is left as it is, or started where it
/// is stopped; where there is none, its image is pulled and its container is
/// started on the shared network and joined to the other networks of the
/// server. `none` starts nothing. Run again, it changes nothing.
///
/// # Errors
///
/// Why the proxy could not be made to run: the server could not be reached,
/// its first config could not be written, or its container could not be
/// started. An image that cannot be pulled is logged and gone on with, as
/// [`replace_proxy_container`] does.
///
/// `Ok(false)` for `none`, which has no container to run, and `Ok(true)`
/// where the proxy of the server runs.
pub async fn ensure_proxy_container(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    data_dir: &str,
) -> Result<bool, String> {
    let ctx = ServerContext::resolve(db, server_id)
        .await
        .map_err(|e| format!("the server could not be reached: {e}"))?;
    let ensured = ensure_on(&ctx, db, server_id, data_dir).await;
    ctx.close().await;
    ensured
}

async fn ensure_on(
    ctx: &ServerContext,
    db: &DatabaseConnection,
    server_id: Option<&str>,
    data_dir: &str,
) -> Result<bool, String> {
    let proxy_type = proxy_type_for_server(db, server_id).await;
    if proxy_type == ProxyType::None {
        return Ok(false);
    }
    let proxy = proxy_of(proxy_type);
    write_initial_config(ctx, proxy.as_ref(), data_dir)
        .await
        .map_err(|e| format!("the first config of the proxy could not be written: {e}"))?;
    let name = proxy.container_name();
    if let Ok(existing) = ctx.docker().inspect_container(name).await {
        let running = existing.state.as_ref().and_then(|state| state.running).unwrap_or(false);
        if !running {
            ctx.docker()
                .start_container_by_name(name)
                .await
                .map_err(|e| format!("the {name} container could not be started: {e}"))?;
        }
        return Ok(true);
    }
    let Some(spec) = proxy_container_spec(ctx, data_dir, proxy_type).await else {
        return Ok(false);
    };
    start_proxy_on(ctx, db, server_id, spec, name).await?;
    Ok(true)
}

/// Make the shared network of the applications, pull the image of the proxy
/// on the server, start its container `container_name` on that network, and
/// join the proxy to the other managed networks of the server.
async fn start_proxy_on(
    ctx: &ServerContext,
    db: &DatabaseConnection,
    server_id: Option<&str>,
    spec: ProxyContainerSpec,
    container_name: &str,
) -> Result<(), String> {
    // The driver is the one the applications of the server are deployed on,
    // as a deploy ensures it before them.
    let (driver, attachable) = match ctx.runtime_target() {
        RuntimeTarget::Swarm => ("overlay", true),
        RuntimeTarget::Standalone => ("bridge", false),
    };
    ctx.docker()
        .ensure_network(oxploy_domain::compose::OXPLOY_NETWORK, driver, false, attachable)
        .await
        .map_err(|e| {
            format!("the {} network could not be made: {e}", oxploy_domain::compose::OXPLOY_NETWORK)
        })?;
    start_proxy_container(ctx, spec)
        .await
        .map_err(|e| format!("the {container_name} container could not be started: {e}"))?;
    join_server_networks(db, ctx, server_id).await;
    Ok(())
}

/// The container a server's proxy is started from after a switch.
///
/// Traefik starts from the image an upgrade recorded on that server, else
/// from its default one. `None` for `none`, which has no container.
async fn proxy_container_spec(
    ctx: &ServerContext,
    data_dir: &str,
    proxy_type: ProxyType,
) -> Option<ProxyContainerSpec> {
    let base = Path::new(if ctx.is_local() { data_dir } else { "/etc/oxploy" });
    let network = oxploy_domain::compose::OXPLOY_NETWORK;
    match proxy_type {
        ProxyType::Traefik => {
            let recorded = ctx
                .files()
                .read(&base.join("traefik").join(oxploy_traefik::version::IMAGE_FILE))
                .await
                .ok()
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .and_then(|raw| oxploy_traefik::version::recorded_image_in(&raw));
            let traefik = TraefikProxy {
                image: recorded.unwrap_or_else(oxploy_traefik::version::default_image),
            };
            Some(traefik.container_spec(&base.join("traefik"), network))
        }
        ProxyType::Caddy => Some(CaddyProxy::default().container_spec(base, network)),
        ProxyType::None => None,
    }
}

/// Pull the image of the proxy on the server, then start its container.
///
/// A pull that fails is logged and gone on with: the server may hold the
/// image, and a start from an image it lacks fails on its own.
async fn start_proxy_container(
    ctx: &ServerContext,
    spec: ProxyContainerSpec,
) -> Result<(), InfraError> {
    if let Err(e) = ctx.docker().pull_image_blocking(&spec.image).await {
        warn!(image = %spec.image, error = %e, "the image of the proxy could not be pulled; starting the container from what the server holds");
    }
    let ports = spec
        .port_bindings
        .iter()
        .map(|(host, container, protocol)| (*host, *container, protocol.as_str()))
        .collect::<Vec<_>>();
    ctx.docker()
        .create_and_start_full(
            &spec.name,
            &spec.image,
            spec.env,
            spec.labels,
            spec.binds,
            ports,
            spec.network.as_deref(),
            spec.restart_policy.as_deref(),
            spec.cmd,
        )
        .await
        .map(|_| ())
}

/// Join the proxy containers to the other managed networks of the server
/// (RUN-024).
///
/// The applications on them stay reachable now that the old container is
/// gone.
async fn join_server_networks(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    server_id: Option<&str>,
) {
    let mut query = network::Entity::find();
    if is_local_server_id(server_id) {
        query = query.filter(network::Column::ServerId.is_null());
    } else {
        query = query.filter(network::Column::ServerId.eq(server_id.unwrap_or_default()));
    }
    let Ok(rows) = query.all(db).await else {
        return;
    };
    for row in rows {
        if row.name != oxploy_domain::compose::OXPLOY_NETWORK {
            ctx.docker().connect_proxy_containers_to_network(&row.name).await;
        }
    }
}

/// Candidate ids of the container this server runs in, best first.
///
/// The hostname Docker gives a container it was told none (the start
/// of its id) first, then the 64-hex ids its cgroup path
/// (`/docker/<64 hex>` on v1, `.../docker-<64 hex>.scope` on v2) and
/// its mount table (the hostname file is a bind mount out of
/// `/docker/containers/<64 hex>/`) carry. The mount table also names
/// other containers' and layers' ids, so a candidate is only believed
/// once the daemon inspects it.
#[must_use]
pub fn own_container_candidates() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let hostname = std::fs::read_to_string("/etc/hostname")
        .map_or_else(|_| String::new(), |file| file.trim().to_owned());
    if hostname.len() == 12 && hostname.bytes().all(|b| b.is_ascii_hexdigit()) {
        out.push(hostname);
    }
    for path in ["/proc/self/cgroup", "/proc/1/cgroup", "/proc/self/mountinfo"] {
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        for token in text.split(|c: char| !c.is_ascii_hexdigit()) {
            if token.len() >= 64 {
                let candidate = token[..64].to_owned();
                if !out.contains(&candidate) {
                    out.push(candidate);
                }
            }
        }
    }
    out.truncate(24);
    out
}

/// The first candidate id of the container this server runs in, without
/// checking it against the daemon.
#[must_use]
pub fn own_container_id() -> Option<String> {
    own_container_candidates().into_iter().next()
}

/// The container this server runs in, found by hostname when neither the
/// hostname itself nor the cgroup or mount table names its id: the one
/// container whose configured hostname is ours — a test stack that sets
/// hostnames to service names still leaves exactly one match.
async fn own_container_by_hostname(docker: &oxploy_infra::docker::DockerClient) -> Option<String> {
    let hostname = std::fs::read_to_string("/etc/hostname")
        .map_or_else(|_| String::new(), |file| file.trim().to_owned());
    if hostname.is_empty() {
        return None;
    }
    for summary in docker.list_containers().await.ok()? {
        let Some(id) = summary.id else { continue };
        let Ok(inspect) = docker.inspect_container(&id).await else { continue };
        let configured = inspect.config.and_then(|config| config.hostname).unwrap_or_default();
        if configured == hostname {
            return Some(id);
        }
    }
    None
}

/// Attach this server's container to the shared network as [`PANEL_UPSTREAM`].
///
/// So the proxy reaches the panel (DOM-015). A container already on
/// the network under that alias is left as it is; one on it without
/// the alias (the usual compose case) is reconnected under the alias,
/// which the proxy's hooks resolve the panel by.
///
/// # Errors
///
/// When the container cannot be read or attached. `InfraError::Docker` for a
/// daemon that refused.
pub async fn attach_panel_container(
    docker: &oxploy_infra::docker::DockerClient,
) -> Result<(), InfraError> {
    // The first candidate the daemon can inspect wins: a mount table
    // also names ids that are not this container (another container's,
    // a layer's), and only the daemon can tell them apart.
    let mut found: Option<(String, bollard::models::ContainerInspectResponse)> = None;
    for candidate in own_container_candidates() {
        if let Ok(inspect) = docker.inspect_container(&candidate).await {
            found = Some((candidate, inspect));
            break;
        }
    }
    if found.is_none()
        && let Some(id) = own_container_by_hostname(docker).await
        && let Ok(inspect) = docker.inspect_container(&id).await
    {
        found = Some((id, inspect));
    }
    let Some((id, inspect)) = found else {
        return Err(InfraError::OperationFailed(
            "the panel could not tell its own container: no candidate id resolves and no container carries its hostname"
                .to_owned(),
        ));
    };
    let endpoint = inspect
        .network_settings
        .as_ref()
        .and_then(|settings| settings.networks.as_ref())
        .and_then(|networks| networks.get(oxploy_domain::compose::OXPLOY_NETWORK));
    let mut aliases: Vec<String> =
        endpoint.and_then(|endpoint| endpoint.aliases.clone()).unwrap_or_default();
    if aliases.iter().any(|alias| alias == PANEL_UPSTREAM) {
        return Ok(());
    }
    let id = inspect.id.unwrap_or(id);
    // Already on the network without the alias (the usual compose case:
    // the panel service joins the shared network itself): reconnecting
    // is refused, so detach first, then attach under the panel's name,
    // keeping the aliases it already answers to. The proxy's
    // forward-auth and TLS-ask hooks resolve the panel by that alias
    // alone, so without it they fail every request.
    if endpoint.is_some() {
        docker
            .disconnect_container_from_network(oxploy_domain::compose::OXPLOY_NETWORK, &id, false)
            .await?;
    }
    aliases.push(PANEL_UPSTREAM.to_owned());
    docker.connect_container_to_network(oxploy_domain::compose::OXPLOY_NETWORK, &id, aliases).await
}
