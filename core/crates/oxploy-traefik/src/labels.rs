//! Traefik Docker / Compose label generation.
//!
//! Provides convenience functions that build a `HashMap<String, String>` of
//! Traefik labels suitable for inclusion in Docker Compose service
//! definitions or Swarm deploy specs.
//!
//! The domain crate already provides [`oxploy_domain::traefik::TraefikLabels`]
//! as a builder; this module adds thinner, targeted helpers for common
//! patterns (compose labels, redirects) that mirror dokploy's
//! `createDomainLabels`.

#![allow(clippy::redundant_clone, clippy::branches_sharing_code)]

use std::collections::HashMap;

use crate::TraefikDynamicConfig;
use tracing::instrument;

/// Generate a full set of Docker Compose / Swarm labels for a service.
///
/// This creates labels that configure:
/// - Traefik enable flag
/// - Router with `Host` rule pointing at `domain`
/// - Service load-balancer targeting the container's `port`
/// - Optional TLS (when `https` is true)
/// - Optional `web` -> `websecure` redirect middleware
///
/// # Arguments
///
/// * `name` - Application / service identifier (used in router/service names).
/// * `domain` - The external hostname (e.g., `"app.example.com"`).
/// * `port`  - The internal container port the service listens on.
/// * `https` - Whether to configure TLS and a redirect-to-HTTPS rule.
///
/// # Example
///
/// ```ignore
/// let labels = generate_compose_labels("myapp", "app.example.com", 3000, true);
/// assert_eq!(labels.get("traefik.enable").unwrap(), "true");
/// ```
#[must_use]
#[instrument(skip_all)]
pub fn generate_compose_labels(
    name: &str,
    domain: &str,
    port: u16,
    https: bool,
) -> HashMap<String, String> {
    let mut labels = HashMap::new();
    let router_secure = format!("oxploy-{name}-websecure");
    let router_web = format!("oxploy-{name}-web");

    // Enable Traefik
    labels.insert("traefik.enable".to_owned(), "true".to_owned());

    // Common: web router rule + entrypoint
    labels.insert(format!("traefik.http.routers.{router_web}.rule"), format!("Host(`{domain}`)"));
    labels.insert(format!("traefik.http.routers.{router_web}.entrypoints"), "web".to_owned());

    if https {
        // Web router: redirect to HTTPS
        labels.insert(
            format!("traefik.http.routers.{router_web}.middlewares"),
            "redirect-to-https@file".to_owned(),
        );

        // Websecure router (HTTPS)
        labels.insert(
            format!("traefik.http.routers.{router_secure}.rule"),
            format!("Host(`{domain}`)"),
        );
        labels.insert(
            format!("traefik.http.routers.{router_secure}.entrypoints"),
            "websecure".to_owned(),
        );
        labels.insert(
            format!("traefik.http.routers.{router_secure}.tls.certresolver"),
            "letsencrypt".to_owned(),
        );
        labels
            .insert(format!("traefik.http.routers.{router_secure}.service"), router_secure.clone());
        labels.insert(
            format!("traefik.http.services.{router_secure}.loadbalancer.server.port"),
            port.to_string(),
        );
    } else {
        // Plain HTTP: route directly to web service
        labels.insert(format!("traefik.http.routers.{router_web}.service"), router_web.clone());
        labels.insert(
            format!("traefik.http.services.{router_web}.loadbalancer.server.port"),
            port.to_string(),
        );
    }

    labels
}

/// Generate labels for a domain redirect router.
///
/// Creates a Traefik router that redirects all requests from `from_domain`
/// to `to_domain`.  When `permanent` is true a 301 is issued; otherwise 302.
///
/// # Arguments
///
/// * `name`      - Identifier for the redirect (used in router name).
/// * `from`      - The source hostname to match on.
/// * `to`        - The target URL to redirect to.
/// * `permanent` - Use 301 (permanent) vs 302 (temporary).
///
/// # Example
///
/// ```ignore
/// let labels = generate_redirect_labels("legacy", "old.example.com", "https://new.example.com", true);
/// assert!(labels.values().any(|v| v.contains("old.example.com")));
/// ```
#[must_use]
#[instrument(skip_all)]
pub fn generate_redirect_labels(
    name: &str,
    from: &str,
    to: &str,
    permanent: bool,
) -> HashMap<String, String> {
    let mut labels = HashMap::new();
    let router = format!("oxploy-redirect-{name}");

    labels.insert("traefik.enable".to_owned(), "true".to_owned());
    labels.insert(format!("traefik.http.routers.{router}.rule"), format!("Host(`{from}`)"));
    labels.insert(format!("traefik.http.routers.{router}.entrypoints"), "web".to_owned());

    let middleware = format!("{router}-redirect");
    labels.insert(
        format!("traefik.http.middlewares.{middleware}.redirectregex.regex"),
        format!("^https?://{from}/(.*)"),
    );
    labels.insert(
        format!("traefik.http.middlewares.{middleware}.redirectregex.replacement"),
        format!("{to}/$1"),
    );
    labels.insert(
        format!("traefik.http.middlewares.{middleware}.redirectregex.permanent"),
        if permanent { "true" } else { "false" }.to_owned(),
    );
    labels.insert(format!("traefik.http.routers.{router}.middlewares"), middleware);

    labels
}

/// Generate a Traefik dynamic config (YAML-ready struct) for a simple
/// file-based redirect service.
///
/// Unlike [`generate_redirect_labels`] which produces Docker labels, this
/// builds a [`TraefikDynamicConfig`] that can be written to a `.yml` file
/// in the dynamic config directory.
#[must_use]
pub fn generate_redirect_config(
    name: &str,
    from: &str,
    to: &str,
    permanent: bool,
) -> TraefikDynamicConfig {
    use crate::{TraefikHttpConfig, TraefikMiddleware, TraefikRouter, TraefikService};
    use oxploy_domain::traefik::{TraefikLoadBalancer, TraefikServer};

    let router_name = format!("redirect-{name}");
    let middleware_name = format!("redirect-{name}-regex");

    let mut routers = HashMap::new();
    let mut middlewares = HashMap::new();

    routers.insert(router_name.clone(), {
        let mut r = TraefikRouter::new(format!("Host(`{from}`)"), format!("noop-{name}"));
        r.entrypoints = vec!["web".to_owned()];
        r.middlewares = vec![middleware_name.clone()];
        r
    });

    middlewares.insert(
        middleware_name,
        TraefikMiddleware::Custom {
            config: serde_yaml::Value::Mapping(serde_yaml::Mapping::from_iter([(
                serde_yaml::Value::String("redirectRegex".to_owned()),
                serde_yaml::Value::Mapping(serde_yaml::Mapping::from_iter([
                    (
                        serde_yaml::Value::String("regex".to_owned()),
                        serde_yaml::Value::String(format!("^https?://{from}/(.*)")),
                    ),
                    (
                        serde_yaml::Value::String("replacement".to_owned()),
                        serde_yaml::Value::String(format!("{to}/$1")),
                    ),
                    (
                        serde_yaml::Value::String("permanent".to_owned()),
                        serde_yaml::Value::Bool(permanent),
                    ),
                ])),
            )])),
        },
    );

    let mut services = HashMap::new();
    services.insert(
        format!("noop-{name}"),
        TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(
            "http://127.0.0.1:65535".to_owned(),
        )])),
    );

    TraefikDynamicConfig::new(TraefikHttpConfig::new(routers, services, middlewares))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn compose_labels_http_only() {
        let labels = generate_compose_labels("myapp", "app.example.com", 3000, false);

        assert_eq!(labels.get("traefik.enable").unwrap(), "true");
        assert!(
            labels
                .get("traefik.http.routers.oxploy-myapp-web.rule")
                .unwrap()
                .contains("app.example.com")
        );
        assert_eq!(labels.get("traefik.http.routers.oxploy-myapp-web.entrypoints").unwrap(), "web");
    }

    #[test]
    fn compose_labels_with_https() {
        let labels = generate_compose_labels("myapp", "app.example.com", 3000, true);

        // Should have a redirect middleware on the web router
        assert_eq!(
            labels.get("traefik.http.routers.oxploy-myapp-web.middlewares").unwrap(),
            "redirect-to-https@file"
        );

        // Should have TLS config on the secure router
        assert!(
            labels.contains_key("traefik.http.routers.oxploy-myapp-websecure.tls.certresolver")
        );
    }

    #[test]
    fn redirect_labels_permanent() {
        let labels = generate_redirect_labels("legacy", "old.com", "https://new.com", true);

        assert_eq!(labels.get("traefik.enable").unwrap(), "true");
        assert!(labels.values().any(|v| v.contains("old.com")));
    }

    #[test]
    fn redirect_labels_temporary() {
        let labels = generate_redirect_labels("legacy", "old.com", "https://new.com", false);

        assert!(labels.values().any(|v| v == "false"));
    }

    #[test]
    fn redirect_config_serializes() {
        let config = generate_redirect_config("test", "old.com", "https://new.com", true);
        let yaml = serde_yaml::to_string(&config).unwrap();
        assert!(yaml.contains("redirect-test"));
        assert!(yaml.contains("old.com"));
    }

    // -----------------------------------------------------------------------
    // HTTPS redirect-to-https middleware (mirrors Dokploy labels.test.ts)
    // -----------------------------------------------------------------------

    #[test]
    fn compose_labels_https_adds_redirect_middleware() {
        let labels = generate_compose_labels("myapp", "example.com", 3000, true);
        // Web router should have redirect-to-https middleware
        assert_eq!(
            labels.get("traefik.http.routers.oxploy-myapp-web.middlewares").unwrap(),
            "redirect-to-https@file"
        );
    }

    #[test]
    fn compose_labels_http_no_redirect_middleware() {
        let labels = generate_compose_labels("myapp", "example.com", 3000, false);
        // HTTP-only should NOT have redirect-to-https
        assert!(
            !labels.contains_key("traefik.http.routers.oxploy-myapp-web.middlewares")
                || labels
                    .get("traefik.http.routers.oxploy-myapp-web.middlewares")
                    .is_none_or(|v| v != "redirect-to-https@file")
        );
    }
}
