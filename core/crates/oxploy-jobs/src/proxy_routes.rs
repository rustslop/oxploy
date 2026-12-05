//! Routing config of an application, through the `ReverseProxy` its server
//! routes with (D-08).
//!
//! The rows become a proxy-neutral [`ProxyAppRoutes`], the proxy of the
//! server renders them into files, and they are written through the
//! `ServerContext` of that server (D-05). The deploy, the domain, redirect
//! and basic-auth sync, and a change of proxy all take this one path.

use std::path::{Path, PathBuf};

use oxploy_caddy::CaddyProxy;
use oxploy_domain::constants::DEFAULT_WILDCARD_DOMAIN;
use oxploy_infra::db::entities::{
    application, domain, forward_auth_settings, redirect, security, server,
};
use oxploy_infra::db::services::core::find_application_by_id;
use oxploy_infra::db::services::core::find_web_server_settings;
use oxploy_infra::error::InfraError;
use oxploy_infra::server::{ServerContext, is_local_server_id};
use oxploy_proxy::{
    FORWARD_AUTH_CONTAINER, FORWARD_AUTH_PORT, NoProxy, PANEL_PORT, PANEL_UPSTREAM,
    ProxyAppOptions, ProxyAppRoutes, ProxyAuthUser, ProxyCertificate, ProxyDisabledHost,
    ProxyError, ProxyForwardAuth, ProxyRedirect, ProxyRoute, ProxyType, ProxyWwwRedirect,
    ReverseProxy,
};
use oxploy_traefik::TraefikProxy;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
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
/// The local host reads `OXPLOY_PROXY` and then its `web_server_settings`
/// row; a remote server reads its `proxy_type` column. A value that is not a
/// proxy type counts as Traefik, the default of every install.
pub async fn proxy_type_for_server(db: &DatabaseConnection, server_id: Option<&str>) -> ProxyType {
    let stored: Option<String> = if is_local_server_id(server_id) {
        match std::env::var("OXPLOY_PROXY").ok().and_then(|v| ProxyType::from_str_ci(&v).ok()) {
            Some(proxy) => return proxy,
            None => {
                find_web_server_settings(db, "default").await.ok().flatten().map(|s| s.proxy_type)
            }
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
                custom_cert_resolver: d.custom_cert_resolver.clone(),
                extra_middlewares: parse_middleware_names(d.middlewares.as_ref()),
                forward_auth: d.forward_auth_enabled,
                primary: d.is_primary,
            })
            .collect(),
        disabled_hosts: domains
            .iter()
            .filter(|d| !d.enabled)
            .map(|d| ProxyDisabledHost { host: d.host.clone(), https: d.https })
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

/// The routes of the auth service of a server (P09.S04): its auth domain
/// answers at the service, over the scheme and with the certificate of its
/// settings. Nothing on it is protected by forward auth.
#[must_use]
pub fn forward_auth_routes(settings: &forward_auth_settings::Model) -> ProxyAppRoutes {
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
            custom_cert_resolver: settings.custom_cert_resolver.clone(),
            extra_middlewares: Vec::new(),
            forward_auth: false,
            primary: false,
        }],
        disabled_hosts: Vec::new(),
        redirects: Vec::new(),
        basic_auth: Vec::new(),
        options: ProxyAppOptions::default(),
        forward_auth: None,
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
    for file in proxy.render_app_routes(routes)? {
        let path = Path::new(data_dir).join(&file.path);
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
    let securities =
        oxploy_infra::db::services::infra::find_securities_by_application(db, application_id)
            .await
            .map_err(load)?;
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
            custom_cert_resolver: None,
            extra_middlewares: Vec::new(),
            forward_auth: false,
            primary: false,
        }],
        disabled_hosts: Vec::new(),
        redirects: Vec::new(),
        basic_auth: Vec::new(),
        options: ProxyAppOptions::default(),
        forward_auth: None,
    }
}

// ---------------------------------------------------------------------------
// The panel's own routes (DOM-015, DOM-017)
// ---------------------------------------------------------------------------

/// The routes of the panel: one per address it answers at, over HTTPS or
/// none of them (DOM-015, DOM-017). An HTTPS address is served a Let's
/// Encrypt certificate.
#[must_use]
pub fn panel_routes(addresses: &[String], https: bool) -> ProxyAppRoutes {
    ProxyAppRoutes {
        app_name: PANEL_UPSTREAM.to_owned(),
        upstream: PANEL_UPSTREAM.to_owned(),
        base_port: PANEL_PORT,
        routes: addresses
            .iter()
            .map(|host| ProxyRoute {
                host: host.clone(),
                https,
                path: None,
                strip_path: false,
                internal_path: None,
                service: None,
                port: PANEL_PORT,
                custom_entrypoint: None,
                certificate: if https {
                    ProxyCertificate::LetsEncrypt
                } else {
                    ProxyCertificate::None
                },
                custom_cert_resolver: None,
                extra_middlewares: Vec::new(),
                forward_auth: false,
                primary: false,
            })
            .collect(),
        disabled_hosts: Vec::new(),
        redirects: Vec::new(),
        basic_auth: Vec::new(),
        options: ProxyAppOptions::default(),
        forward_auth: None,
    }
}

/// The addresses the proxy routes the panel of this host to, and whether
/// they are served over HTTPS: the addresses its settings keep, else its
/// domain, else the nip.io name of the server's address.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] when the settings cannot be read.
pub async fn panel_addresses(db: &DatabaseConnection) -> Result<(Vec<String>, bool), ProxyError> {
    let settings = find_web_server_settings(db, "default")
        .await
        .map_err(|e| ProxyError::InvalidConfig(format!("web server settings: {e}")))?;
    let (host, server_ip, https) = settings
        .as_ref()
        .map_or((None, None, false), |s| (s.host.as_deref(), s.server_ip.as_deref(), s.https));
    let stored = settings
        .as_ref()
        .and_then(|s| s.panel_domains.as_ref())
        .map(|value| oxploy_domain::panel_domain::parse_stored_addresses(Some(value)));
    Ok((oxploy_domain::panel_domain::panel_addresses(stored.as_deref(), host, server_ip), https))
}

/// Write the routes of the panel through the proxy of the local host.
///
/// With no address to serve it at, the file an earlier one left is removed,
/// so nothing routes to the container of the panel.
///
/// # Errors
///
/// [`ProxyRouteError::Proxy`] when the settings cannot be read,
/// [`ProxyRouteError::Write`] and [`ProxyRouteError::Reload`] as for
/// [`write_routes`].
#[instrument(skip_all)]
pub async fn write_panel_routes(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    data_dir: &str,
) -> Result<ProxyType, ProxyRouteError> {
    let proxy_type = proxy_type_for_server(db, ctx.server_id()).await;
    if proxy_type == ProxyType::None {
        return Ok(proxy_type);
    }
    let proxy = proxy_of(proxy_type);
    let (addresses, https) = panel_addresses(db).await?;
    if addresses.is_empty() {
        for relative in proxy.app_route_files(PANEL_UPSTREAM) {
            let path = Path::new(data_dir).join(relative);
            ctx.remove_file_if_exists(&path)
                .await
                .map_err(|source| ProxyRouteError::Write { path, source: Box::new(source) })?;
        }
        return Ok(proxy_type);
    }
    write_routes(ctx, proxy.as_ref(), &panel_routes(&addresses, https), data_dir).await?;
    Ok(proxy_type)
}

/// The id of the container this server runs in: the hostname Docker gives a
/// container it was told none, which is the start of its id. `None` when the
/// hostname is something else, as a custom one is.
#[must_use]
pub fn own_container_id() -> Option<String> {
    let hostname = std::fs::read_to_string("/etc/hostname")
        .map_or_else(|_| String::new(), |file| file.trim().to_owned());
    (hostname.len() == 12 && hostname.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hostname)
}

/// Attach the container this server runs in to the shared network as
/// [`PANEL_UPSTREAM`], so the proxy reaches the panel (DOM-015). A container
/// already on the network is left as it is.
///
/// # Errors
///
/// When the container cannot be read or attached. `InfraError::Docker` for a
/// daemon that refused.
pub async fn attach_panel_container(
    docker: &oxploy_infra::docker::DockerClient,
) -> Result<(), InfraError> {
    let Some(id) = own_container_id() else {
        return Err(InfraError::OperationFailed(
            "the panel could not tell its own container: its hostname is not the start of a container id"
                .to_owned(),
        ));
    };
    let inspect = docker.inspect_container(&id).await?;
    let attached = inspect
        .network_settings
        .as_ref()
        .and_then(|settings| settings.networks.as_ref())
        .is_some_and(|networks| networks.contains_key(oxploy_domain::compose::OXPLOY_NETWORK));
    if attached {
        return Ok(());
    }
    let id = inspect.id.unwrap_or(id);
    docker
        .connect_container_to_network(
            oxploy_domain::compose::OXPLOY_NETWORK,
            &id,
            vec![PANEL_UPSTREAM.to_owned()],
        )
        .await
}
