//! Traefik rendering of the proxy-neutral [`ProxyAppRoutes`], the one path
//! the deploy and the domain, redirect and basic-auth sync both take (D-08).
//!
//! [`app_config`] turns the routes into a [`TraefikDynamicConfig`] and
//! [`to_file_provider_yaml`] into the YAML the file provider reads. Both are
//! pure: the caller writes the file through the `ServerContext` of the
//! application's server.

use std::collections::HashMap;
use std::path::PathBuf;

use oxploy_proxy::{
    ProxyAppRoutes, ProxyConfigFile, ProxyError, ProxyFeature, ProxyForwardAuth, ProxyType,
};
use serde_yaml::Mapping;

/// The port the Traefik API listens on inside the proxy container, where
/// `api.insecure` puts it whatever ports the daemon publishes.
pub const API_PORT: u16 = 8080;

/// The command the watchdog runs inside the proxy container (PRX-019): it
/// ends with `0` while the Traefik API answers on the container's loopback.
pub const PROBE_COMMAND: &str = "wget -qO- -T 5 http://127.0.0.1:8080/api/version";

use crate::middleware::{
    AddPrefixConfig, StripPrefixConfig, build_add_prefix_middleware,
    build_redirect_regex_middleware, build_redirect_scheme_middleware,
    build_strip_prefix_middleware,
};
use crate::{
    TraefikDynamicConfig, TraefikHttpConfig, TraefikLoadBalancer, TraefikMiddleware, TraefikRouter,
    TraefikServer, TraefikService, TraefikTlsConfig,
};

/// Build the per-application dynamic config from its routes.
///
/// With no enabled domain, one router on the application name keeps the
/// service reachable inside the network. Every router carries the basic-auth
/// middleware and every redirect middleware: a definition no router
/// references is dropped by Traefik, and a name no definition backs makes it
/// drop the router.
///
/// The application's own options (P09.S03) come on top: the `www.` redirect
/// is the first middleware of a router it applies to, so nothing else runs;
/// the added prefix follows the route's own strip and internal path; gzip is
/// the last; and force HTTPS adds one plain-HTTP router per host served over
/// HTTPS, which answers with a `301` and nothing else.
///
/// A disabled domain gets no router: nothing matches its host, and Traefik
/// answers `404` on an address no router takes (P09.S05).
///
/// The primary domain (DOM-018) is routed as any other, and every other
/// domain of the application is a router carrying only a permanent redirect
/// to it, path and query kept.
pub fn app_config(app_routes: &ProxyAppRoutes) -> TraefikDynamicConfig {
    let app_name = app_routes.app_name.as_str();
    let mut routers: HashMap<String, TraefikRouter> = HashMap::new();
    let mut services: HashMap<String, TraefikService> = HashMap::new();
    let mut middlewares: HashMap<String, TraefikMiddleware> = HashMap::new();

    let traefik_service_name = format!("oxploy-{app_name}-service");
    services.insert(
        traefik_service_name.clone(),
        TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(format!(
            "http://{}:{}",
            app_routes.upstream, app_routes.base_port
        ))])),
    );

    // One basic-auth middleware holding every user of the application.
    let auth_mw: Option<String> = (!app_routes.basic_auth.is_empty()).then(|| {
        let name = format!("oxploy-{app_name}-auth");
        let users = app_routes
            .basic_auth
            .iter()
            .map(|s| htpasswd_entry(&s.username, &s.password))
            .collect();
        middlewares.insert(name.clone(), TraefikMiddleware::BasicAuth { users });
        name
    });

    let redirect_mw = redirect_middleware_names(app_name, &app_routes.redirects, &mut middlewares);

    let options = &app_routes.options;
    let gzip_mw = options.gzip.then(|| {
        let name = format!("oxploy-{app_name}-gzip");
        middlewares.insert(name.clone(), compress_middleware());
        name
    });
    let add_prefix_mw = options.path_prefix().map(|prefix| {
        let name = format!("oxploy-{app_name}-add-prefix");
        middlewares.insert(
            name.clone(),
            build_add_prefix_middleware(&AddPrefixConfig { prefix: prefix.to_owned() }),
        );
        name
    });

    // Forward auth (P09.S04): the hook on every protected router, wrapped in
    // an error page that sends an unauthenticated user to sign in. A router is
    // written only when the server runs an auth service; `render_app_routes`
    // refuses the routes otherwise.
    let forward_auth_mw = app_routes
        .routes
        .iter()
        .any(|r| r.forward_auth)
        .then_some(app_routes.forward_auth.as_ref())
        .flatten()
        .map(|auth| {
            let check = format!("oxploy-{app_name}-forward-auth");
            middlewares.insert(check.clone(), forward_auth_middleware(auth));
            let sign_in = format!("oxploy-{app_name}-forward-auth-sign-in");
            middlewares.insert(sign_in.clone(), sign_in_middleware());
            services.insert(
                FORWARD_AUTH_SIGN_IN_SERVICE.to_owned(),
                TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(format!(
                    "http://{}:{}",
                    oxploy_proxy::FORWARD_AUTH_CONTAINER,
                    oxploy_proxy::FORWARD_AUTH_PORT
                ))])),
            );
            (check, sign_in)
        });

    // The edge hook (P25.S01, O-8): the panel's edge endpoint is asked
    // about every request to a route whose project has edge
    // configuration. Its non-2xx answers (block, redirect, the
    // proof-of-work page, the gate sign-in) are returned to the visitor
    // as they stand, which is why this hook carries no error-page
    // wrapper: the endpoint builds the page itself.
    let edge_auth_mw = app_routes
        .routes
        .iter()
        .any(|r| r.edge_forward_auth)
        .then_some(app_routes.edge_forward_auth.as_ref())
        .flatten()
        .map(|auth| {
            let check = format!("oxploy-{app_name}-edge-auth");
            middlewares.insert(check.clone(), forward_auth_middleware(auth));
            check
        });

    if app_routes.routes.is_empty() {
        let router_name = format!("oxploy-{app_name}-router");
        let mut router = TraefikRouter::new(host_rule_for(app_name), traefik_service_name);
        if let Some(auth) = &auth_mw {
            router.middlewares.push(auth.clone());
        }
        for name in &redirect_mw {
            if !router.middlewares.contains(name) {
                router.middlewares.push(name.clone());
            }
        }
        routers.insert(router_name, router);
    } else {
        for (i, route) in app_routes.routes.iter().enumerate() {
            let router_name = format!("oxploy-{app_name}-router-{i}-{}", route.host);

            // A route with its own port or its own service gets a
            // load-balancer service of its own.
            let router_service = if route.port == app_routes.base_port && route.service.is_none() {
                traefik_service_name.clone()
            } else {
                let svc = route.service.as_ref().map_or_else(
                    || format!("oxploy-{app_name}-service-{}", route.port),
                    |sn| format!("oxploy-{app_name}-service-{sn}"),
                );
                services.entry(svc.clone()).or_insert_with(|| {
                    let target =
                        route.service.clone().unwrap_or_else(|| app_routes.upstream.clone());
                    TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(
                        format!("http://{target}:{}", route.port),
                    )]))
                });
                svc
            };

            let rule = match &route.path {
                Some(p) if !p.is_empty() => {
                    format!("{} && PathPrefix(`{p}`)", host_rule_for(&route.host))
                }
                _ => host_rule_for(&route.host),
            };

            let mut router = TraefikRouter::new(rule, router_service);
            router.entrypoints = vec![
                route
                    .custom_entrypoint
                    .clone()
                    .unwrap_or_else(|| oxploy_domain::traefik::entrypoint(route.https).to_owned()),
            ];

            if route.https {
                router.tls = match route.certificate {
                    oxploy_proxy::ProxyCertificate::LetsEncrypt => {
                        Some(TraefikTlsConfig::letsencrypt())
                    }
                    oxploy_proxy::ProxyCertificate::Custom => {
                        // Custom certificates are registered as
                        // `tls.certificates` entries (SNI-matched by Traefik);
                        // referencing a `certResolver` that is never defined
                        // would make Traefik drop the router, so the stored
                        // resolver name is honored ONLY when it refers to the
                        // defined letsencrypt ACME resolver — otherwise TLS is
                        // enabled without a resolver and SNI selects the
                        // uploaded cert from the dynamic `tls.certificates`
                        // file written beside the certificate.
                        if route.custom_cert_resolver.as_deref() == Some("letsencrypt") {
                            Some(TraefikTlsConfig::letsencrypt())
                        } else {
                            serde_json::from_value::<TraefikTlsConfig>(
                                serde_json::json!({ "enabled": true }),
                            )
                            .ok()
                        }
                    }
                    oxploy_proxy::ProxyCertificate::None => None,
                };
            }

            // A secondary domain only sends its requests to the primary one.
            // The redirect answers before any service, so the router names
            // the application's own; Traefik drops a router without one.
            if let Some(target) = app_routes.primary_redirect(route) {
                let name = format!("oxploy-{app_name}-primary-{i}");
                let scheme = if route.https { "https" } else { "http" };
                middlewares.insert(
                    name.clone(),
                    build_redirect_regex_middleware(
                        &format!("^{scheme}://[^/]+(/.*)?$"),
                        &format!("{target}${{1}}"),
                        true,
                    ),
                );
                router.service.clone_from(&traefik_service_name);
                router.middlewares = vec![name];
                routers.insert(router_name, router);
                continue;
            }

            if route.strip_path
                && let Some(ref path) = route.path
                && !path.is_empty()
            {
                let name = format!("oxploy-{app_name}-strip-{i}");
                middlewares.insert(
                    name.clone(),
                    TraefikMiddleware::StripPrefix { prefixes: vec![path.clone()] },
                );
                router.middlewares.push(name);
            }

            if let Some(ref internal_path) = route.internal_path
                && !internal_path.is_empty()
            {
                let name = format!("oxploy-{app_name}-internal-path-{i}");
                let replacement = if internal_path.starts_with('/') {
                    internal_path.trim_end_matches('/').to_owned()
                } else {
                    format!("/{internal_path}")
                };
                let mut inner = Mapping::new();
                inner.insert(
                    serde_yaml::Value::String("^/(.*)".to_owned()),
                    serde_yaml::Value::String(format!("{replacement}/$1")),
                );
                let mut wrapper = Mapping::new();
                wrapper.insert(
                    serde_yaml::Value::String("replacePathRegex".to_owned()),
                    serde_yaml::Value::Mapping(inner),
                );
                middlewares.insert(
                    name.clone(),
                    TraefikMiddleware::Custom { config: serde_yaml::Value::Mapping(wrapper) },
                );
                router.middlewares.push(name);
            }

            // The application's prefix, on a route with no internal path of
            // its own: after the strip, so the prefix is what the app gets.
            if route.internal_path.as_deref().is_none_or(str::is_empty)
                && let Some(name) = &add_prefix_mw
            {
                router.middlewares.push(name.clone());
            }

            // Middleware names defined in another dynamic file.
            for name in &route.extra_middlewares {
                if !router.middlewares.contains(name) {
                    router.middlewares.push(name.clone());
                }
            }
            if let Some(auth) = &auth_mw
                && !router.middlewares.contains(auth)
            {
                router.middlewares.push(auth.clone());
            }
            if route.edge_forward_auth
                && let Some(check) = &edge_auth_mw
                && !router.middlewares.contains(check)
            {
                // Before the sign-in forward auth: a blocked or
                // challenged request never reaches the auth service.
                router.middlewares.push(check.clone());
            }
            if route.forward_auth
                && let Some((check, sign_in)) = &forward_auth_mw
            {
                // The error page wraps the hook, so it sees the hook's `401`.
                router.middlewares.push(sign_in.clone());
                router.middlewares.push(check.clone());
            }
            for name in &redirect_mw {
                if !router.middlewares.contains(name) {
                    router.middlewares.push(name.clone());
                }
            }
            if let Some(name) = &gzip_mw {
                router.middlewares.push(name.clone());
            }

            // The `www.` option sends the host away before anything else runs.
            if let Some(target) = options.www_target(&route.host) {
                let name = format!("oxploy-{app_name}-www-{i}");
                let scheme = if route.https { "https" } else { "http" };
                middlewares.insert(
                    name.clone(),
                    build_redirect_regex_middleware(
                        &format!("^{scheme}://[^/]+(/.*)?$"),
                        &format!("{scheme}://{target}${{1}}"),
                        true,
                    ),
                );
                router.middlewares.insert(0, name);
            }

            routers.insert(router_name, router);
        }
    }

    // The same-host edge entry (P25.S02/S03): `/.oxploy/api/v1/edge/...`
    // on each edge route's host is served by the panel itself (the
    // strip prefix makes the path the panel's own), so the challenge
    // page and the gate handoff run on the application's origin and
    // their cookies stick to it. This router carries no edge hook.
    if edge_auth_mw.is_some() {
        let panel_service = format!("oxploy-{app_name}-edge-panel");
        // The panel base the hook address names (scheme and authority):
        // the entry router reaches the panel where the hook does, which
        // an override may have moved off the shared network.
        let panel_base = app_routes.edge_forward_auth.as_ref().map_or_else(
            || format!("http://{}:{}", oxploy_proxy::PANEL_UPSTREAM, oxploy_proxy::PANEL_PORT),
            |auth| match auth.address.split_once("://") {
                Some((scheme, rest)) => {
                    format!("{scheme}://{}", rest.split('/').next().unwrap_or_default())
                }
                None => {
                    format!("http://{}:{}", oxploy_proxy::PANEL_UPSTREAM, oxploy_proxy::PANEL_PORT)
                }
            },
        );
        services.insert(
            panel_service.clone(),
            TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(panel_base)])),
        );
        let strip = format!("oxploy-{app_name}-edge-strip");
        middlewares.insert(
            strip.clone(),
            build_strip_prefix_middleware(&StripPrefixConfig {
                prefixes: vec!["/.oxploy".to_owned()],
            }),
        );
        for (i, route) in app_routes.routes.iter().enumerate().filter(|(_, r)| r.edge_forward_auth)
        {
            let mut entry_router = TraefikRouter::new(
                format!("{} && PathPrefix(`/.oxploy/`)", host_rule_for(&route.host)),
                panel_service.clone(),
            );
            entry_router.entrypoints = vec![
                route
                    .custom_entrypoint
                    .clone()
                    .unwrap_or_else(|| oxploy_domain::traefik::entrypoint(route.https).to_owned()),
            ];
            if route.https {
                entry_router.tls = match route.certificate {
                    oxploy_proxy::ProxyCertificate::LetsEncrypt => {
                        Some(TraefikTlsConfig::letsencrypt())
                    }
                    oxploy_proxy::ProxyCertificate::Custom => {
                        if route.custom_cert_resolver.as_deref() == Some("letsencrypt") {
                            Some(TraefikTlsConfig::letsencrypt())
                        } else {
                            serde_json::from_value::<TraefikTlsConfig>(
                                serde_json::json!({ "enabled": true }),
                            )
                            .ok()
                        }
                    }
                    oxploy_proxy::ProxyCertificate::None => None,
                };
            }
            entry_router.middlewares.push(strip.clone());
            routers.insert(format!("oxploy-{app_name}-edge-entry-{i}"), entry_router);
        }
    }

    // Static-asset cache (P25.S04, EDG-009): route cacheable assets to the
    // panel cache endpoint, which serves a stored body on a hit and
    // fetches/stores on a miss. The endpoint enforces the edge decision
    // itself, so this router carries no forward-auth middleware.
    if app_routes.routes.iter().any(|r| r.edge_cache) {
        let panel_base = app_routes.edge_forward_auth.as_ref().map_or_else(
            || format!("http://{}:{}", oxploy_proxy::PANEL_UPSTREAM, oxploy_proxy::PANEL_PORT),
            |auth| match auth.address.split_once("://") {
                Some((scheme, rest)) => {
                    format!("{scheme}://{}", rest.split('/').next().unwrap_or_default())
                }
                None => {
                    format!("http://{}:{}", oxploy_proxy::PANEL_UPSTREAM, oxploy_proxy::PANEL_PORT)
                }
            },
        );
        let cache_service = format!("oxploy-{app_name}-edge-cache");
        services.insert(
            cache_service.clone(),
            TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(panel_base)])),
        );
        let rewrite = format!("oxploy-{app_name}-edge-cache-rewrite");
        let mut inner = Mapping::new();
        inner.insert(
            serde_yaml::Value::String("path".to_owned()),
            serde_yaml::Value::String("/api/v1/edge/cache".to_owned()),
        );
        let mut wrapper = Mapping::new();
        wrapper.insert(
            serde_yaml::Value::String("replacePath".to_owned()),
            serde_yaml::Value::Mapping(inner),
        );
        middlewares.insert(
            rewrite.clone(),
            TraefikMiddleware::Custom { config: serde_yaml::Value::Mapping(wrapper) },
        );
        let ext_re = r"(?i)\.(css|js|mjs|map|png|jpg|jpeg|gif|svg|webp|avif|ico|woff2?|ttf|otf|eot|pdf|wasm)(\?.*)?$";
        for (i, route) in app_routes.routes.iter().enumerate().filter(|(_, r)| r.edge_cache) {
            let mut cache_router = TraefikRouter::new(
                format!(
                    "{} && (Method(`GET`) || Method(`HEAD`)) && PathRegexp(`{ext_re}`) && !HeaderRegexp(`X-Oxploy-Cache-Fetch`, `.+`)",
                    host_rule_for(&route.host)
                ),
                cache_service.clone(),
            );
            cache_router.entrypoints = vec![
                route
                    .custom_entrypoint
                    .clone()
                    .unwrap_or_else(|| oxploy_domain::traefik::entrypoint(route.https).to_owned()),
            ];
            if route.https {
                cache_router.tls = match route.certificate {
                    oxploy_proxy::ProxyCertificate::LetsEncrypt => {
                        Some(TraefikTlsConfig::letsencrypt())
                    }
                    oxploy_proxy::ProxyCertificate::Custom => {
                        if route.custom_cert_resolver.as_deref() == Some("letsencrypt") {
                            Some(TraefikTlsConfig::letsencrypt())
                        } else {
                            serde_json::from_value::<TraefikTlsConfig>(
                                serde_json::json!({ "enabled": true }),
                            )
                            .ok()
                        }
                    }
                    oxploy_proxy::ProxyCertificate::None => None,
                };
            }
            cache_router.middlewares.push(rewrite.clone());
            routers.insert(format!("oxploy-{app_name}-edge-cache-{i}"), cache_router);
        }
    }

    if options.force_https {
        force_https_routers(app_name, app_routes, &mut routers, &mut middlewares);
    }

    TraefikDynamicConfig::new(TraefikHttpConfig::new(routers, services, middlewares))
}

/// The service of the auth service of a server (P09.S04), as the `errors`
/// middleware of every application on it reaches it.
const FORWARD_AUTH_SIGN_IN_SERVICE: &str = "oxploy-forward-auth-sign-in";

/// The `forwardAuth` middleware: every request is checked at the auth
/// service, and the user's headers of the `200` answer are set on it.
fn forward_auth_middleware(auth: &ProxyForwardAuth) -> TraefikMiddleware {
    let mut config = Mapping::new();
    config.insert(
        serde_yaml::Value::String("address".to_owned()),
        serde_yaml::Value::String(auth.address.clone()),
    );
    let headers: Vec<serde_yaml::Value> =
        auth.response_headers.iter().map(|h| serde_yaml::Value::String(h.clone())).collect();
    config.insert(
        serde_yaml::Value::String("authResponseHeaders".to_owned()),
        serde_yaml::Value::Sequence(headers),
    );
    let mut wrapper = Mapping::new();
    wrapper.insert(
        serde_yaml::Value::String("forwardAuth".to_owned()),
        serde_yaml::Value::Mapping(config),
    );
    TraefikMiddleware::Custom { config: serde_yaml::Value::Mapping(wrapper) }
}

/// The `errors` middleware around the hook: the `401` it answers for a user
/// who is not signed in is replaced by what the auth service answers at its
/// sign-in path, a redirect to the provider, with the original address to
/// return to as `rd`.
fn sign_in_middleware() -> TraefikMiddleware {
    let mut config = Mapping::new();
    config.insert(
        serde_yaml::Value::String("status".to_owned()),
        serde_yaml::Value::Sequence(vec![serde_yaml::Value::String("401-403".to_owned())]),
    );
    config.insert(
        serde_yaml::Value::String("service".to_owned()),
        serde_yaml::Value::String(FORWARD_AUTH_SIGN_IN_SERVICE.to_owned()),
    );
    config.insert(
        serde_yaml::Value::String("query".to_owned()),
        serde_yaml::Value::String("/oauth2/start?rd={url}".to_owned()),
    );
    let mut wrapper = Mapping::new();
    wrapper
        .insert(serde_yaml::Value::String("errors".to_owned()), serde_yaml::Value::Mapping(config));
    TraefikMiddleware::Custom { config: serde_yaml::Value::Mapping(wrapper) }
}

/// The gzip option's middleware: `compress` with Traefik's own defaults.
fn compress_middleware() -> TraefikMiddleware {
    let mut wrapper = Mapping::new();
    wrapper.insert(
        serde_yaml::Value::String("compress".to_owned()),
        serde_yaml::Value::Mapping(Mapping::new()),
    );
    TraefikMiddleware::Custom { config: serde_yaml::Value::Mapping(wrapper) }
}

/// The force-HTTPS option: one router on `web` per host the application
/// serves over HTTPS on `websecure`, carrying a permanent redirect to HTTPS.
///
/// A router of that host on plain HTTP is turned into the redirect, so the
/// host is no longer served over plain HTTP at all. A route with its own
/// entrypoint is left alone: the redirect could not say where it goes. Nor is
/// the plain-HTTP router of a secondary domain, which already sends its
/// requests to the primary domain over HTTPS (DOM-018).
fn force_https_routers(
    app_name: &str,
    app_routes: &ProxyAppRoutes,
    routers: &mut HashMap<String, TraefikRouter>,
    middlewares: &mut HashMap<String, TraefikMiddleware>,
) {
    let middleware = format!("oxploy-{app_name}-force-https");
    middlewares.insert(middleware.clone(), build_redirect_scheme_middleware(true));
    let router_name = |i: usize, host: &str| format!("oxploy-{app_name}-router-{i}-{host}");
    // The hosts that already have their redirect.
    let mut forced: Vec<&str> = Vec::new();

    for (i, route) in app_routes.routes.iter().enumerate() {
        if !route.https
            || route.custom_entrypoint.is_some()
            || forced.contains(&route.host.as_str())
        {
            continue;
        }
        forced.push(route.host.as_str());
        let mut redirected = false;
        for (j, other) in app_routes.routes.iter().enumerate() {
            if other.https || other.custom_entrypoint.is_some() || other.host != route.host {
                continue;
            }
            if let Some(router) = routers.get_mut(&router_name(j, &other.host)) {
                if app_routes.primary_redirect(other).is_none() {
                    router.middlewares = vec![middleware.clone()];
                }
                redirected = true;
            }
        }
        let name = format!("oxploy-{app_name}-force-https-{i}-{}", route.host);
        let service = routers
            .get(&router_name(i, &route.host))
            .map_or_else(String::new, |router| router.service.clone());
        if redirected {
            continue;
        }
        let mut router = TraefikRouter::new(host_rule_for(&route.host), service);
        router.entrypoints = vec!["web".to_owned()];
        router.middlewares = vec![middleware.clone()];
        // The router needs a service to be kept by Traefik; the redirect
        // answers before it is reached, so the HTTPS router's own is named.
        routers.entry(name).or_insert(router);
    }
}

/// Define one `redirectRegex` middleware per redirect and return the
/// definition names, which every router of the application then carries.
fn redirect_middleware_names(
    app_name: &str,
    redirects: &[oxploy_proxy::ProxyRedirect],
    middlewares: &mut HashMap<String, TraefikMiddleware>,
) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for r in redirects {
        let name = r.unique_config_key.map_or_else(
            || format!("oxploy-{app_name}-redirect"),
            |k| format!("oxploy-{app_name}-redirect-{k}"),
        );
        let mut mapping = Mapping::new();
        mapping.insert(
            serde_yaml::Value::String("regex".to_owned()),
            serde_yaml::Value::String(r.regex.clone()),
        );
        mapping.insert(
            serde_yaml::Value::String("replacement".to_owned()),
            serde_yaml::Value::String(r.replacement.clone()),
        );
        if r.permanent {
            mapping.insert(
                serde_yaml::Value::String("permanent".to_owned()),
                serde_yaml::Value::Bool(true),
            );
        }
        let mut wrapper = Mapping::new();
        wrapper.insert(
            serde_yaml::Value::String("redirectRegex".to_owned()),
            serde_yaml::Value::Mapping(mapping),
        );
        middlewares.insert(
            name.clone(),
            TraefikMiddleware::Custom { config: serde_yaml::Value::Mapping(wrapper) },
        );
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Build the Traefik router rule for a host, honoring wildcard labels.
///
/// Traefik's `Host()` rule does not support wildcards; a `*.example.com`
/// domain becomes a `HostRegexp` matching any single leading label.
pub fn host_rule_for(host: &str) -> String {
    host.strip_prefix("*.")
        .map_or_else(|| format!("Host(`{host}`)"), |rest| format!("HostRegexp(`^[^.]+\\.{rest}$`)"))
}

/// Produce an htpasswd SHA-1 entry (`{SHA}` prefix) — supported by Traefik
/// basicAuth and dependency-free.
pub fn htpasswd_entry(username: &str, password: &str) -> String {
    use base64::Engine as _;
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, password.as_bytes());
    let b64 = base64::engine::general_purpose::STANDARD.encode(digest);
    format!("{username}:{{SHA}}{b64}")
}

/// Convert a typed config into the YAML shape Traefik's file provider
/// requires (middleware entries keyed by type at the top level).
pub fn to_file_provider_yaml(config: &TraefikDynamicConfig) -> Result<String, serde_yaml::Error> {
    let mut value = serde_yaml::to_value(config)?;

    // Router TLS mappings: the typed `TraefikTlsConfig` serializes
    // `cert_resolver`/`enabled`, Traefik expects `certResolver` and has no
    // `enabled` key (TLS is enabled by the presence of the `tls` mapping).
    if let Some(routers) =
        value.get_mut("http").and_then(|h| h.get_mut("routers")).and_then(|r| r.as_mapping_mut())
    {
        let entries: Vec<(serde_yaml::Value, serde_yaml::Value)> =
            std::mem::take(routers).into_iter().collect();
        for (name, mut router) in entries {
            if let Some(tls) = router.get_mut("tls").and_then(|t| t.as_mapping_mut()) {
                *tls = camel_case_tls(tls);
            }
            routers.insert(name, router);
        }
    }

    let Some(middlewares) = value
        .get_mut("http")
        .and_then(|h| h.get_mut("middlewares"))
        .and_then(|m| m.as_mapping_mut())
    else {
        return serde_yaml::to_string(&value);
    };

    let entries: Vec<(serde_yaml::Value, serde_yaml::Value)> =
        std::mem::take(middlewares).into_iter().collect();
    for (name, middleware) in entries {
        let Some(mapping) = middleware.as_mapping().cloned() else {
            middlewares.insert(name, middleware);
            continue;
        };
        let type_tag = mapping
            .get(serde_yaml::Value::String("type".to_owned()))
            .and_then(|t| t.as_str())
            .unwrap_or_default()
            .to_owned();
        let mut params = mapping;
        params.remove(serde_yaml::Value::String("type".to_owned()));

        let rewritten = if type_tag == "custom" {
            params
                .get(serde_yaml::Value::String("config".to_owned()))
                .cloned()
                .unwrap_or(serde_yaml::Value::Mapping(params.clone()))
        } else {
            let type_key = match type_tag.as_str() {
                "strip_prefix" => "stripPrefix",
                "add_prefix" => "addPrefix",
                "basic_auth" => "basicAuth",
                "rate_limit" => "rateLimit",
                "ip_allow_list" => "ipAllowList",
                "redirect" => "redirectScheme",
                "headers" => "headers",
                other => other,
            };
            let mut wrapper = Mapping::new();
            wrapper.insert(
                serde_yaml::Value::String(type_key.to_owned()),
                serde_yaml::Value::Mapping(camel_case_keys(params)),
            );
            serde_yaml::Value::Mapping(wrapper)
        };
        middlewares.insert(name, rewritten);
    }

    serde_yaml::to_string(&value)
}

/// Rewrite a TLS mapping to the file-provider key shape (drop `enabled`,
/// `cert_resolver` -> `certResolver`).
fn camel_case_tls(tls: &Mapping) -> Mapping {
    let mut out = Mapping::new();
    for (k, v) in tls {
        let key = k.as_str().map_or_default(str::to_owned);
        match key.as_str() {
            "enabled" => {}
            "cert_resolver" => {
                out.insert(serde_yaml::Value::String("certResolver".to_owned()), v.clone());
            }
            other => {
                out.insert(serde_yaml::Value::String(other.to_owned()), v.clone());
            }
        }
    }
    out
}

/// CamelCase known snake_case param keys inside a middleware body
/// (`custom_response_headers` → `customResponseHeaders`, `source_range` →
/// `sourceRange`).
fn camel_case_keys(mapping: Mapping) -> Mapping {
    let mut out = Mapping::new();
    for (k, v) in mapping {
        let key = k.as_str().map_or_default(str::to_owned);
        let renamed = match key.as_str() {
            "custom_response_headers" => "customResponseHeaders".to_owned(),
            "source_range" => "sourceRange".to_owned(),
            other => other.to_owned(),
        };
        out.insert(serde_yaml::Value::String(renamed), v);
    }
    out
}

/// Drop what could take a file name out of the dynamic-config directory.
fn file_stem(app_name: &str) -> String {
    let stem: String = app_name.chars().filter(|c| !matches!(c, '/' | '\\' | '\0')).collect();
    if stem.trim_matches('.').is_empty() { "unnamed".to_owned() } else { stem }
}

/// The dynamic-config file of an application, relative to the data dir.
#[must_use]
pub fn app_route_file(app_name: &str) -> PathBuf {
    PathBuf::from("traefik").join("dynamic").join(format!("{}.yml", file_stem(app_name)))
}

/// Render the routes into the one file Traefik's file provider reads.
///
/// # Errors
///
/// [`ProxyError::Unsupported`] for a protected route on a server that runs
/// no auth service, and [`ProxyError::Yaml`] when the config does not
/// serialize.
pub fn render_app_routes(routes: &ProxyAppRoutes) -> Result<Vec<ProxyConfigFile>, ProxyError> {
    if routes.routes.iter().any(|r| r.forward_auth) && routes.forward_auth.is_none() {
        return Err(ProxyError::Unsupported(
            ProxyFeature::ForwardAuth.as_str(),
            ProxyType::Traefik,
        ));
    }
    if routes.routes.iter().any(|r| r.edge_forward_auth) && routes.edge_forward_auth.is_none() {
        return Err(ProxyError::Unsupported("edge_forward_auth", ProxyType::Traefik));
    }
    let yaml =
        to_file_provider_yaml(&app_config(routes)).map_err(|e| ProxyError::Yaml(e.to_string()))?;
    Ok(vec![ProxyConfigFile { path: app_route_file(&routes.app_name), content: yaml.into_bytes() }])
}
