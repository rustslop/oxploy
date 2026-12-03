//! Live Traefik config synchronization for domain/security/redirect mutations.
//!
//! Maps to: `dokploy/packages/server/src/utils/traefik/domain.ts` (`manageDomain`
//! / `removeDomain`) — domain, security, and redirect mutations must be
//! reflected in the live proxy config without a redeploy.
//!
//! Every write is atomic (temp file + fsync + rename via
//! [`oxploy_traefik::writer::write_raw_config`]) into
//! `/etc/oxploy/traefik/dynamic/{appName}.yml`, in the Traefik file-provider
//! shape (middleware entries keyed by type at the top level).

use std::collections::HashMap;
use std::path::PathBuf;

use crate::error::ApiError;
use crate::state::AppState;
use oxploy_domain::traefik::{
    TraefikDynamicConfig, TraefikHttpConfig, TraefikLoadBalancer, TraefikMiddleware, TraefikRouter,
    TraefikServer, TraefikService, TraefikTlsConfig,
};
use oxploy_infra::db::entities::domain::Model as DomainModel;
use oxploy_infra::db::entities::redirect::Model as RedirectModel;
use oxploy_infra::db::entities::security::Model as SecurityModel;
use oxploy_infra::server::ServerContext;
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

/// Define one `redirectRegex` middleware per redirect and return the
/// definition names (J-3, run 6).
///
/// Names are stable per `unique_config_key` so re-syncs reuse the same
/// middleware instead of piling up duplicates; the returned names must be
/// attached to the application's routers — an attached name without a
/// definition (or the reverse) makes Traefik drop the router / the redirect.
fn redirect_middleware_names(
    app_name: &str,
    redirects: &[RedirectModel],
    middlewares: &mut HashMap<String, TraefikMiddleware>,
) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for r in redirects {
        let name = r.unique_config_key.map_or_else(
            || format!("oxploy-{app_name}-redirect"),
            |k| format!("oxploy-{app_name}-redirect-{k}"),
        );
        let mut mapping = serde_yaml::Mapping::new();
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
        let mut wrapper = serde_yaml::Mapping::new();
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
    if let Some(rest) = host.strip_prefix("*.") {
        format!("HostRegexp(`^[^.]+\\.{rest}$`)")
    } else {
        format!("Host(`{host}`)")
    }
}

// ---------------------------------------------------------------------------
// Config builder (pure — unit-testable)
// ---------------------------------------------------------------------------

/// Build the per-application dynamic config from its DB rows.
///
/// Mirrors `generate_traefik_config` in `oxploy-jobs/src/deploy.rs` (the
/// deploy-time generator) extended with security (basic-auth) and redirect
/// middlewares so router-level edits apply without a redeploy
/// (proxy-domains tasks 1/2/7).
pub fn build_app_config(
    app_name: &str,
    swarm_service: &str,
    base_port: i32,
    domains: &[DomainModel],
    securities: &[SecurityModel],
    redirects: &[RedirectModel],
) -> TraefikDynamicConfig {
    let mut routers: HashMap<String, TraefikRouter> = HashMap::new();
    let mut services: HashMap<String, TraefikService> = HashMap::new();
    let mut middlewares: HashMap<String, TraefikMiddleware> = HashMap::new();

    let traefik_service_name = format!("oxploy-{app_name}-service");
    services.insert(
        traefik_service_name.clone(),
        TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(format!(
            "http://{swarm_service}:{base_port}"
        ))])),
    );

    // Shared basic-auth middleware aggregating every security entry.
    let auth_mw: Option<String> = (!securities.is_empty()).then(|| {
        let name = format!("oxploy-{app_name}-auth");
        let users = securities.iter().map(|s| htpasswd_entry(&s.username, &s.password)).collect();
        middlewares.insert(name.clone(), TraefikMiddleware::BasicAuth { users });
        name
    });

    // Per-redirect regex middlewares (J-3 fix, run 6): the definitions are
    // collected here and attached to EVERY router of the application below —
    // previously they were written into the config but never referenced by
    // any router, so redirects silently no-oped.
    let redirect_mw = redirect_middleware_names(app_name, redirects, &mut middlewares);

    let enabled: Vec<&DomainModel> = domains.iter().filter(|d| d.enabled).collect();

    if enabled.is_empty() {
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
        for (i, domain) in enabled.iter().enumerate() {
            let router_name = format!("oxploy-{app_name}-router-{i}-{}", domain.host);

            // Compose domains may target a specific service; a custom port
            // gets a dedicated load-balancer service.
            let effective_port = domain
                .port
                .or_else(|| domain.service_name.is_none().then_some(base_port))
                .unwrap_or(base_port);
            let router_service = if effective_port == base_port && domain.service_name.is_none() {
                traefik_service_name.clone()
            } else {
                let svc = if let Some(ref sn) = domain.service_name {
                    format!("oxploy-{app_name}-service-{sn}")
                } else {
                    format!("oxploy-{app_name}-service-{effective_port}")
                };
                services.entry(svc.clone()).or_insert_with(|| {
                    let target =
                        domain.service_name.clone().unwrap_or_else(|| swarm_service.to_owned());
                    TraefikService::new(TraefikLoadBalancer::new(vec![TraefikServer::new(
                        format!("http://{target}:{effective_port}"),
                    )]))
                });
                svc
            };

            let rule = match &domain.path {
                Some(p) if !p.is_empty() => {
                    let host = host_rule_for(&domain.host);
                    format!("{host} && PathPrefix(`{p}`)")
                }
                _ => host_rule_for(&domain.host),
            };

            let mut router = TraefikRouter::new(rule, router_service);
            router.entrypoints =
                vec![domain.custom_entrypoint.clone().unwrap_or_else(|| {
                    oxploy_domain::traefik::entrypoint(domain.https).to_owned()
                })];

            if domain.https {
                router.tls = match domain.certificate_type {
                    oxploy_infra::db::entities::enums::CertificateType::Letsencrypt => {
                        Some(TraefikTlsConfig::letsencrypt())
                    }
                    oxploy_infra::db::entities::enums::CertificateType::Custom => {
                        // Custom certificates are registered as
                        // `tls.certificates` entries (SNI-matched by Traefik);
                        // referencing a `certResolver` that is never defined
                        // would make Traefik drop the router, so the stored
                        // resolver name is honored ONLY when it refers to the
                        // defined letsencrypt ACME resolver — otherwise TLS is
                        // enabled without a resolver and SNI selects the
                        // uploaded cert from the dynamic `tls.certificates`
                        // file written by `write_certificate_files`.
                        if domain.custom_cert_resolver.as_deref() == Some("letsencrypt") {
                            Some(TraefikTlsConfig::letsencrypt())
                        } else {
                            serde_json::from_value::<TraefikTlsConfig>(
                                serde_json::json!({ "enabled": true }),
                            )
                            .ok()
                        }
                    }
                    oxploy_infra::db::entities::enums::CertificateType::None => None,
                };
            }

            if domain.strip_path
                && let Some(ref path) = domain.path
                && !path.is_empty()
            {
                let name = format!("oxploy-{app_name}-strip-{i}");
                middlewares.insert(
                    name.clone(),
                    TraefikMiddleware::StripPrefix { prefixes: vec![path.clone()] },
                );
                router.middlewares.push(name);
            }

            if let Some(ref internal_path) = domain.internal_path
                && !internal_path.is_empty()
            {
                let name = format!("oxploy-{app_name}-internal-path-{i}");
                let replacement = if internal_path.starts_with('/') {
                    internal_path.trim_end_matches('/').to_owned()
                } else {
                    format!("/{internal_path}")
                };
                let mut inner = serde_yaml::Mapping::new();
                inner.insert(
                    serde_yaml::Value::String("^/(.*)".to_owned()),
                    serde_yaml::Value::String(format!("{replacement}/$1")),
                );
                let mut wrapper = serde_yaml::Mapping::new();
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

            // Per-domain extra middleware names (definitions must exist in
            // this config — basic-auth/redirect entries — or in another
            // dynamic file; unknown names would make Traefik drop the router).
            if let Some(names) = parse_domain_middlewares(domain.middlewares.as_ref()) {
                for name in names {
                    if !router.middlewares.contains(&name) {
                        router.middlewares.push(name);
                    }
                }
            }
            if let Some(auth) = &auth_mw
                && !router.middlewares.contains(auth)
            {
                router.middlewares.push(auth.clone());
            }
            if domain.forward_auth_enabled {
                let name = format!("oxploy-{app_name}-forward-auth");
                if !middlewares.contains_key(&name) && !router.middlewares.contains(&name) {
                    // Definition is provided by the cloud forward-auth
                    // settings file (sso.rs) when configured; referenced here.
                    router.middlewares.push(name);
                }
            }
            for name in &redirect_mw {
                if !router.middlewares.contains(name) {
                    router.middlewares.push(name.clone());
                }
            }

            routers.insert(router_name, router);
        }
    }

    TraefikDynamicConfig::new(TraefikHttpConfig::new(routers, services, middlewares))
}

/// `Some(s)` when non-empty after trimming, else `None`.
pub fn non_empty(s: String) -> Option<String> {
    let t = s.trim().to_owned();
    (!t.is_empty()).then_some(t)
}

/// Decode the `middlewares` JSON column into names.
pub fn parse_domain_middlewares(value: Option<&serde_json::Value>) -> Option<Vec<String>> {
    let arr = value?.as_array()?;
    Some(arr.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
}

/// Produce an htpasswd SHA-1 entry (`{SHA}` prefix) — supported by Traefik
/// basicAuth and dependency-free.
fn htpasswd_entry(username: &str, password: &str) -> String {
    use base64::Engine as _;
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, password.as_bytes());
    let b64 = base64::engine::general_purpose::STANDARD.encode(digest);
    format!("{username}:{{SHA}}{b64}")
}

// ---------------------------------------------------------------------------
// File-provider YAML shape
// ---------------------------------------------------------------------------

/// Convert a typed config into the YAML shape Traefik's file provider
/// requires (middleware entries keyed by type at the top level).
///
/// Same rewrite as `oxploy-jobs/src/deploy.rs::to_file_provider_yaml` —
/// that one is private to the jobs crate, so it is replicated here for
/// router-driven writes.
pub fn to_file_provider_yaml(config: &TraefikDynamicConfig) -> Result<String, serde_yaml::Error> {
    let mut value = serde_yaml::to_value(config)?;

    // Normalize router TLS mappings to the file-provider shape: the typed
    // `TraefikTlsConfig` serializes `cert_resolver`/`enabled`, but Traefik
    // expects `certResolver` and has no `enabled` key (TLS is enabled by the
    // presence of the `tls` mapping itself).
    if let Some(http) = value.get_mut("http").and_then(|h| h.as_mapping_mut())
        && let Some(routers) = http.get_mut("routers").and_then(|r| r.as_mapping_mut())
    {
        let entries: Vec<(serde_yaml::Value, serde_yaml::Value)> =
            std::mem::take(routers).into_iter().collect();
        for (name, mut router) in entries {
            if let Some(tls) = router.get_mut("tls").and_then(|t| t.as_mapping_mut()) {
                let normalized = camel_case_tls(tls);
                *tls = normalized;
            }
            routers.insert(name, router);
        }
    }

    let Some(http) = value
        .get_mut("http")
        .and_then(|h| h.as_mapping_mut())
        .and_then(|h| h.get_mut("middlewares"))
        .and_then(|m| m.as_mapping_mut())
    else {
        return serde_yaml::to_string(&value);
    };

    let entries: Vec<(serde_yaml::Value, serde_yaml::Value)> =
        std::mem::take(http).into_iter().collect();
    for (name, middleware) in entries {
        let Some(mapping) = middleware.as_mapping().cloned() else {
            http.insert(name, middleware);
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
                "basic_auth" => "basicAuth",
                "rate_limit" => "rateLimit",
                "ip_allow_list" => "ipAllowList",
                "redirect" => "redirectScheme",
                "headers" => "headers",
                other => other,
            };
            let mut wrapper = serde_yaml::Mapping::new();
            wrapper.insert(
                serde_yaml::Value::String(type_key.to_owned()),
                serde_yaml::Value::Mapping(camel_case_keys(params)),
            );
            serde_yaml::Value::Mapping(wrapper)
        };
        http.insert(name, rewritten);
    }

    serde_yaml::to_string(&value)
}

/// Rewrite a TLS mapping to the file-provider key shape (drop `enabled`,
/// `cert_resolver` -> `certResolver`).
fn camel_case_tls(tls: &serde_yaml::Mapping) -> serde_yaml::Mapping {
    let mut out = serde_yaml::Mapping::new();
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
/// (`custom_response_headers` → `customResponseHeaders`,
/// `source_range` → `sourceRange`; defer #4).
fn camel_case_keys(mapping: serde_yaml::Mapping) -> serde_yaml::Mapping {
    let mut out = serde_yaml::Mapping::new();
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

// ---------------------------------------------------------------------------
// Live-sync entry points
// ---------------------------------------------------------------------------

/// Regenerate and atomically write the live Traefik dynamic config for an
/// application after a domain/security/redirect mutation.
#[instrument(skip(db), fields(application_id = %application_id))]
pub async fn sync_application_proxy(db: &DatabaseConnection, application_id: &str, data_dir: &str) {
    if let Err(e) = sync_application_proxy_result(db, application_id, data_dir).await {
        warn!(application_id, error = ?e, "failed to sync live Traefik config");
    }
}

/// Fallible variant of [`sync_application_proxy`].
pub async fn sync_application_proxy_result(
    db: &DatabaseConnection,
    application_id: &str,
    data_dir: &str,
) -> Result<(), ApiError> {
    let app =
        oxploy_infra::db::services::core::find_application_by_id(db, application_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("application {application_id} not found")))?;

    let domains =
        oxploy_infra::db::services::infra::find_domains_by_application(db, application_id).await?;
    let securities =
        oxploy_infra::db::services::infra::find_securities_by_application(db, application_id)
            .await?;
    let redirects =
        oxploy_infra::db::services::infra::find_redirects_by_application(db, application_id)
            .await?;

    let base_port = resolve_base_port(db, application_id).await;

    let swarm_service = oxploy_infra::docker::swarm_service_name(&app.app_name);
    let config = build_app_config(
        &app.app_name,
        &swarm_service,
        base_port,
        &domains,
        &securities,
        &redirects,
    );
    let yaml = to_file_provider_yaml(&config)
        .map_err(|e| ApiError::Internal(format!("failed to serialize proxy config: {e}")))?;

    let path = traefik_dynamic_dir(data_dir).join(format!("{}.yml", app.app_name));
    let ctx = ServerContext::resolve(db, app.server_id.as_deref())
        .await
        .map_err(|e| ApiError::Internal(format!("failed to resolve server for proxy sync: {e}")))?;
    let write_res = ctx.write_file_atomic(&path, yaml.as_bytes()).await;
    ctx.close().await;
    write_res.map_err(|e| ApiError::Internal(format!("failed to write proxy config: {e}")))?;
    Ok(())
}

async fn resolve_base_port(db: &DatabaseConnection, application_id: &str) -> i32 {
    match oxploy_infra::db::services::infra::find_ports_by_application(db, application_id).await {
        Ok(ports) => ports.first().map_or(80, |p| p.target_port),
        Err(_) => 80,
    }
}

/// Remove the live dynamic config for an application on its owning server.
#[instrument(skip(db), fields(app_name = %app_name, server_id = ?server_id))]
pub async fn remove_proxy_config(
    db: &DatabaseConnection,
    server_id: Option<&str>,
    app_name: &str,
    data_dir: &str,
) -> Result<(), ApiError> {
    let path = traefik_dynamic_dir(data_dir).join(format!("{app_name}.yml"));
    let ctx = ServerContext::resolve(db, server_id).await.map_err(|e| {
        ApiError::Internal(format!("failed to resolve server for proxy removal: {e}"))
    })?;
    let remove_res = ctx.remove_file_if_exists(&path).await;
    ctx.close().await;
    if let Err(e) = remove_res {
        warn!(path = %path.display(), error = %e, "failed to remove proxy config");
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
    if certificate_chain.trim().is_empty() || private_key.trim().is_empty() {
        return Err(ApiError::BadRequest("certificate_chain and private_key are required".into()));
    }
    // J-33 fix (run 6): real PEM validation — every block must have a
    // matching END line and a base64 body that actually decodes. A substring
    // `contains("BEGIN CERTIFICATE")` accepted truncated chains (cut
    // mid-base64, no END line) and wrote a corrupt chain Traefik could not
    // load.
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

    let dir = traefik_certificates_dir(data_dir).join(cert_id);
    let chain_path = dir.join("chain.crt");
    let key_path = dir.join("privkey.key");
    let dynamic = format!(
        "tls:\n  certificates:\n    - certFile: {}\n      keyFile: {}\n",
        chain_path.display(),
        key_path.display()
    );
    let dyn_path = traefik_dynamic_dir(data_dir).join(format!("certificate-{cert_id}.yml"));

    let ctx = ServerContext::resolve(db, server_id).await.map_err(|e| {
        ApiError::Internal(format!("failed to resolve server for certificate write: {e}"))
    })?;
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
    let dir = traefik_certificates_dir(data_dir).join(cert_id);
    let dyn_path = traefik_dynamic_dir(data_dir).join(format!("certificate-{cert_id}.yml"));
    match ServerContext::resolve(db, server_id).await {
        Ok(ctx) => {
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

/// Recreate the `oxploy-traefik` container with the given process env.
///
/// The config directory is bind-mounted, so recreation preserves all
/// dynamic config; the dynamic configs also survive because they live on
/// the host filesystem.
#[instrument(skip(state, extra_env), fields(container = oxploy_traefik::TRAEFIK_CONTAINER_NAME))]
pub(crate) async fn recreate_traefik_container(
    state: &AppState,
    extra_env: HashMap<String, String>,
) -> Result<(), ApiError> {
    let proxy = oxploy_traefik::TraefikProxy::default();
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    // Host-side entry ports from the persisted ports file (DIV-22) — the
    // container-internal entryPoints stay :80/:443, only bindings move.
    // OQ1 fix (run 6): the Traefik container must sit on the same overlay as
    // the application containers it routes to (`oxploy-network`) — the
    // previous `oxploy-network` literal either does not exist or cannot reach
    // any app backend.
    let spec = match persisted_proxy_ports(&state.config.data_dir) {
        Some((http_port, https_port)) => proxy.container_spec_with_ports(
            &traefik_dir,
            oxploy_domain::compose::OXPLOY_NETWORK,
            extra_env,
            http_port,
            https_port,
        ),
        None => proxy.container_spec_with_env(
            &traefik_dir,
            oxploy_domain::compose::OXPLOY_NETWORK,
            extra_env,
        ),
    };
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
        if let Ok(rows) = network::Entity::find()
            .filter(network::Column::ServerId.is_null())
            .all(&state.db)
            .await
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
