//! Pure builders for Docker Compose deploys: command sanitization, env-file
//! content, and Traefik domain-label injection into a compose specification.
//!
//! Maps to: dokploy/packages/server/src/utils/builders/compose.ts
//!           dokploy/packages/server/src/utils/docker/domain.ts
//!           (compose-templates tasks 2, 4, 5, 6)
//!
//! Everything here is pure (no I/O, no Docker) so it is unit-testable; the
//! deploy pipeline in [`crate::deploy`] orchestrates the actual clone/write/
//! exec steps around these builders.

use oxploy_domain::compose::ComposeSpecification;
use oxploy_infra::db::entities::enums::CertificateType;

use crate::JobError;
use std::fmt::Write as _;

/// The Traefik entrypoint used for plain HTTP.
const WEB_ENTRYPOINT: &str = "web";
/// The Traefik entrypoint used for HTTPS.
const WEBSECURE_ENTRYPOINT: &str = "websecure";

/// A domain row projected into the shape the label builder needs
/// (compose-templates task 2).
#[derive(Debug, Clone)]
pub struct ComposeDomainInput {
    /// Hostname routed to the service.
    pub host: String,
    /// Whether HTTPS is enabled on the domain.
    pub https: bool,
    /// Target container port.
    pub port: i32,
    /// Optional custom Traefik entrypoint.
    pub custom_entrypoint: Option<String>,
    /// Optional URL path prefix.
    pub path: Option<String>,
    /// Compose service the domain routes to.
    pub service_name: String,
    /// Per-domain disambiguator used in Traefik object names.
    pub unique_config_key: i32,
    /// Certificate strategy for the websecure router.
    pub certificate_type: CertificateType,
    /// Custom cert resolver name (certificateType = custom).
    pub custom_cert_resolver: Option<String>,
    /// Whether to strip the path prefix.
    pub strip_path: bool,
    /// Internal path rewritten onto the request (addprefix).
    pub internal_path: Option<String>,
    /// Extra middlewares (names) attached to the router.
    pub middlewares: Vec<String>,
    /// Whether the domain is enabled.
    pub enabled: bool,
}

/// A resolved `serviceNetworks` entry (compose-templates task 6 / schema
/// `serviceNetworks` jsonb): docker network *names* already resolved from the
/// `network` table.
#[derive(Debug, Clone)]
pub struct ResolvedServiceNetwork {
    /// Compose service the networks attach to.
    pub service_name: String,
    /// Docker network names to attach.
    pub network_names: Vec<String>,
    /// Remove oxploy-network / default from the service when true.
    pub detach_default_network: bool,
}

/// Options controlling domain-label injection.
#[derive(Debug, Clone)]
pub struct DomainInjectionOptions {
    /// `"stack"` or `"docker-compose"` — decides label placement
    /// (`deploy.labels` vs `labels`) and the Traefik network label key.
    pub compose_type: String,
    /// Isolated deployments use their own network instead of
    /// `oxploy-network`.
    pub isolated: bool,
    /// The network name used for isolated deployments (suffix or app name).
    pub isolated_network: String,
    /// Resolved per-service network attachments.
    pub service_networks: Vec<ResolvedServiceNetwork>,
    /// Named deploy-target network (RUN-024); defaults to `oxploy-network` when `None`.
    pub target_network: Option<String>,
}

// ---------------------------------------------------------------------------
// Path traversal guard (judge compose-templates round 10, finding 1)
// ---------------------------------------------------------------------------

/// Validate a user-controlled relative path (`composePath`, mount file paths)
/// before it is joined to a base directory.
///
/// Rejects absolute paths, any `..` component, and NUL bytes — the same
/// defense as `file_mount_host_path` in apps-builds. `.` and normal relative
/// components are allowed.
///
/// # Errors
///
/// [`JobError::DeployFailed`] when the path could escape the base directory.
pub fn ensure_relative_path(path: &str) -> Result<(), JobError> {
    let invalid =
        || JobError::DeployFailed(format!("path rejected (traversal or invalid): {path}"));
    if path.is_empty() // empty would join to the base dir itself (defer #12)
        || path.contains('\0')
        || std::path::Path::new(path).is_absolute()
        || std::path::Path::new(path)
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(invalid());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Custom command sanitization (task 5)
// ---------------------------------------------------------------------------

/// Sanitize a user-provided compose command.
///
/// Port of upstream `sanitizeCommand`: rejects shell control characters
/// (`;|`$(){}<>\n\\`), single `&` (backgrounding) and malformed chains, and
/// requires every chained segment after the first to start with
/// `docker compose ` / `docker-compose `.
///
/// # Errors
///
/// [`JobError::DeployFailed`] when the command contains injection attempts.
pub fn sanitize_command(command: &str) -> Result<String, JobError> {
    let sanitized = command.trim();

    if sanitized.chars().any(is_unsafe_command_char) {
        return Err(JobError::DeployFailed(
            "Invalid characters in compose command: shell control characters are not allowed"
                .to_owned(),
        ));
    }

    if sanitized.contains('&') {
        // Single '&' (not part of '&&') or malformed '&&&'.
        if has_single_ampersand(sanitized) || sanitized.contains("&&&") {
            return Err(JobError::DeployFailed(
                "Single '&' is not allowed. Use '&&' for chaining.".to_owned(),
            ));
        }

        let chains: Vec<&str> = sanitized.split("&&").map(str::trim).collect();
        let safe_chain = chains
            .iter()
            .skip(1)
            .all(|cmd| cmd.starts_with("docker compose ") || cmd.starts_with("docker-compose "));
        if !safe_chain {
            return Err(JobError::DeployFailed(
                "Chained commands must strictly start with 'docker compose '".to_owned(),
            ));
        }
    }

    Ok(sanitized.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Characters that must never appear in a user compose command.
fn is_unsafe_command_char(c: char) -> bool {
    matches!(c, ';' | '|' | '`' | '$' | '(' | ')' | '{' | '}' | '<' | '>' | '\n' | '\\')
}

/// True when any `&` is not part of an `&&` pair.
fn has_single_ampersand(s: &str) -> bool {
    let bytes: Vec<char> = s.chars().collect();
    for (i, &c) in bytes.iter().enumerate() {
        if c != '&' {
            continue;
        }
        let prev = if i > 0 { Some(bytes[i - 1]) } else { None };
        let next = bytes.get(i + 1).copied();
        let part_of_pair = prev == Some('&') || next == Some('&');
        if !part_of_pair {
            return true;
        }
    }
    false
}

/// Split a sanitized command into per-invocation argument vectors.
///
/// `&&`-chained segments become separate invocations executed in order (the
/// deploy pipeline runs them sequentially without a shell).
pub fn command_to_invocations(sanitized: &str) -> Vec<Vec<String>> {
    sanitized
        .split("&&")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|seg| seg.split_whitespace().map(str::to_owned).collect())
        .collect()
}

// ---------------------------------------------------------------------------
// .env file content (task 4)
// ---------------------------------------------------------------------------

/// Build the `.env` file content written next to the compose file when
/// `createEnvFile` is enabled.
///
/// Port of upstream `getCreateEnvFileCommand`: `APP_NAME`,
/// `COMPOSE_PROJECT_NAME`, the stored env blob, `DOCKER_CONFIG` fallback, and
/// `COMPOSE_PREFIX` when randomization is on.
#[must_use]
pub fn build_env_file_content(
    app_name: &str,
    env: Option<&str>,
    randomize: bool,
    suffix: &str,
) -> String {
    let mut content = format!("APP_NAME={app_name}\n");
    let _ = writeln!(content, "COMPOSE_PROJECT_NAME={app_name}");
    if let Some(env) = env.filter(|e| !e.is_empty()) {
        // Lines pass through as written. Older rows hold JSON, which would make
        // the whole .env file invalid, so those are read as variables first.
        if env.trim_start().starts_with(['{', '[', '"']) {
            for (key, value) in oxploy_domain::env::parse_stored_env(env) {
                let _ = writeln!(content, "{key}={value}");
            }
        } else {
            content.push_str(env);
            if !env.ends_with('\n') {
                content.push('\n');
            }
        }
    }
    if !content.contains("DOCKER_CONFIG") {
        content.push_str("\nDOCKER_CONFIG=/root/.docker\n");
    }
    if randomize {
        let _ = writeln!(content, "\nCOMPOSE_PREFIX={suffix}");
    }
    content
}

/// A stored env blob with its encrypted values in the clear, for the `.env`
/// file (P06.S03).
///
/// A value stored as `enc:...` is decrypted, and is written single-quoted
/// when a character of it would otherwise be read by the `.env` parser. Lines
/// that hold no encrypted value stay as they are.
///
/// # Errors
///
/// [`JobError::DeployFailed`] when a stored value cannot be decrypted. Writing
/// the ciphertext instead would hand the container a password that is not its
/// own, so the deploy stops here.
pub fn decrypt_env_values(env: Option<&str>) -> Result<Option<String>, JobError> {
    let Some(env) = env.filter(|env| env.contains(ENV_VALUE_PREFIX)) else {
        return Ok(env.map(str::to_owned));
    };
    let mut plain = Vec::new();
    for line in env.lines() {
        let Some((key, value)) =
            line.split_once('=').filter(|(_, value)| value.starts_with(ENV_VALUE_PREFIX))
        else {
            plain.push(line.to_owned());
            continue;
        };
        let value = crate::secrets::decrypt_stored(value).map_err(|e| {
            JobError::DeployFailed(format!("the stored value of {key} cannot be decrypted: {e}"))
        })?;
        plain.push(env_file_line(key, &value));
    }
    Ok(Some(plain.join("\n")))
}

/// The prefix of an encrypted value at rest (`oxploy_api::crypto`).
const ENV_VALUE_PREFIX: &str = "enc:";

/// One `.env` line: the value as it is, or single-quoted when the parser would
/// otherwise interpolate it, cut it at a comment, or read its quotes.
fn env_file_line(key: &str, value: &str) -> String {
    let quoted = value.is_empty()
        || value.starts_with(char::is_whitespace)
        || value.ends_with(char::is_whitespace)
        || value.contains(['$', '#', '\'', '"', '\\', '`']);
    if quoted {
        format!("{key}='{}'", value.replace('\'', r"'\''"))
    } else {
        format!("{key}={value}")
    }
}

// ---------------------------------------------------------------------------
// Default docker args (task 1/4/8)
// ---------------------------------------------------------------------------

/// Default `docker` CLI argument vector for a compose deploy.
///
/// Port of upstream `createCommand` for both compose types. Paths are
/// container-relative and executed with the compose code directory as cwd, so
/// no shell quoting is needed.
#[must_use]
pub fn default_compose_args(
    app_name: &str,
    compose_file_rel: &str,
    compose_type: &str,
    env_file: Option<&str>,
) -> Vec<String> {
    if compose_type == "stack" {
        return [
            "stack".to_owned(),
            "deploy".to_owned(),
            "-c".to_owned(),
            compose_file_rel.to_owned(),
            app_name.to_owned(),
            "--prune".to_owned(),
            "--with-registry-auth".to_owned(),
        ]
        .to_vec();
    }
    let mut args = vec!["compose".to_owned(), "-p".to_owned(), app_name.to_owned()];
    if let Some(env_file) = env_file {
        args.push("--env-file".to_owned());
        args.push(env_file.to_owned());
    }
    args.extend([
        "-f".to_owned(),
        compose_file_rel.to_owned(),
        "up".to_owned(),
        "-d".to_owned(),
        "--build".to_owned(),
        "--remove-orphans".to_owned(),
    ]);
    args
}

/// `docker` CLI argument vector for the start of a compose deploy that has
/// its own build command (CMP-012): [`default_compose_args`] without
/// `--build`.
///
/// The custom build command already made the images, with the flags it chose.
/// A `--build` on the start would build again from the compose file alone and
/// so replace an image that was built with other arguments or no cache. A
/// Swarm stack deploy never builds and is returned as it is.
#[must_use]
pub fn default_start_args_after_build(
    app_name: &str,
    compose_file_rel: &str,
    compose_type: &str,
    env_file: Option<&str>,
) -> Vec<String> {
    let mut args = default_compose_args(app_name, compose_file_rel, compose_type, env_file);
    if compose_type != "stack" {
        args.retain(|arg| arg != "--build");
    }
    args
}

/// `docker` CLI argument vector that tears down a standalone compose project
/// with its volumes, ahead of a fresh-volumes deploy (CMP-011).
///
/// It carries the same `-p`, `--env-file` and `-f` flags as
/// [`default_compose_args`], so the teardown reads the very file the deploy
/// then starts, and `--remove-orphans`, as the start does.
#[must_use]
pub fn fresh_volumes_args(
    app_name: &str,
    compose_file_rel: &str,
    env_file: Option<&str>,
) -> Vec<String> {
    let mut args = vec!["compose".to_owned(), "-p".to_owned(), app_name.to_owned()];
    if let Some(env_file) = env_file {
        args.push("--env-file".to_owned());
        args.push(env_file.to_owned());
    }
    args.extend([
        "-f".to_owned(),
        compose_file_rel.to_owned(),
        "down".to_owned(),
        "--volumes".to_owned(),
        "--remove-orphans".to_owned(),
    ]);
    args
}

// ---------------------------------------------------------------------------
// Raw mode (CMP-013)
// ---------------------------------------------------------------------------

/// An option of a compose that raw mode cannot honor: the request field that
/// sets it, and why the two do not go together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawModeConflict {
    /// The API field that sets the option.
    pub field: &'static str,
    /// Why raw mode and the option cannot both be on.
    pub reason: String,
}

/// The options of a compose that do nothing under raw mode.
///
/// Raw mode writes the compose file as it was given, so nothing may be
/// suffixed, labelled or attached. An option that would do one of those is
/// not skipped quietly: the API answers 422 with each entry, and a deploy
/// stops on the first. Empty when raw mode is off, or when nothing conflicts.
/// The arguments are the compose's `rawMode`, `randomize`,
/// `isolatedDeployment` and `networkId` as they would stand after the change.
#[must_use]
pub fn raw_mode_conflicts(
    raw_mode: bool,
    randomize: bool,
    isolated_deployment: bool,
    network_id: Option<&str>,
) -> Vec<RawModeConflict> {
    if !raw_mode {
        return Vec::new();
    }
    let mut conflicts = Vec::new();
    if randomize {
        conflicts.push(RawModeConflict {
            field: "randomize",
            reason: "raw mode deploys the compose file unchanged, so it cannot suffix service, \
                     volume and network names; turn raw mode or randomize off"
                .to_owned(),
        });
    }
    if isolated_deployment {
        conflicts.push(RawModeConflict {
            field: "isolated_deployment",
            reason: "raw mode deploys the compose file unchanged and leaves every network to \
                     it, so there is no isolated network to create or connect the proxy to; \
                     turn raw mode or isolated deployment off"
                .to_owned(),
        });
    }
    if network_id.is_some_and(|id| !id.trim().is_empty()) {
        conflicts.push(RawModeConflict {
            field: "network_id",
            reason: "raw mode attaches no deploy-target network to the services and connects \
                     no proxy to one; clear network_id or turn raw mode off"
                .to_owned(),
        });
    }
    conflicts
}

// ---------------------------------------------------------------------------
// Domain label creation (task 2)
// ---------------------------------------------------------------------------

/// Create the Traefik labels for one domain on one entrypoint.
///
/// Port of upstream `createDomainLabels`.
#[must_use]
pub fn create_domain_labels(
    app_name: &str,
    domain: &ComposeDomainInput,
    entrypoint: &str,
) -> Vec<String> {
    let router_name = format!("{}-{}-{entrypoint}", app_name, domain.unique_config_key);
    let path_clause = match domain.path.as_deref() {
        Some(path) if path != "/" => format!(" && PathPrefix(`{path}`)"),
        _ => String::new(),
    };
    let mut labels = vec![
        format!("traefik.http.routers.{router_name}.rule=Host(`{}`){path_clause}", domain.host),
        format!("traefik.http.routers.{router_name}.entrypoints={entrypoint}"),
        format!("traefik.http.routers.{router_name}.service={router_name}"),
        format!("traefik.http.services.{router_name}.loadbalancer.server.port={}", domain.port),
    ];

    let mut middlewares: Vec<String> = Vec::new();
    let is_redirect_router =
        entrypoint == WEB_ENTRYPOINT && domain.https && domain.custom_entrypoint.is_none();

    if is_redirect_router {
        middlewares.push("redirect-to-https@file".to_owned());
    }

    if domain.strip_path
        && domain.path.as_deref().is_some_and(|p| p != "/")
        && entrypoint == WEB_ENTRYPOINT
    {
        let middleware_name = format!("stripprefix-{app_name}-{}", domain.unique_config_key);
        if let Some(path) = domain.path.as_deref() {
            labels.push(format!(
                "traefik.http.middlewares.{middleware_name}.stripprefix.prefixes={path}"
            ));
        }
        if !is_redirect_router {
            middlewares.push(middleware_name);
        }
    }

    if let Some(internal) = domain.internal_path.as_deref()
        && internal != "/"
        && internal.starts_with('/')
    {
        let middleware_name = format!("addprefix-{app_name}-{}", domain.unique_config_key);
        if entrypoint == WEB_ENTRYPOINT || domain.custom_entrypoint.is_some() {
            labels.push(format!(
                "traefik.http.middlewares.{middleware_name}.addprefix.prefix={internal}"
            ));
        }
        if !is_redirect_router {
            middlewares.push(middleware_name);
        }
    }

    if !is_redirect_router {
        middlewares.extend(domain.middlewares.iter().cloned());
    }

    if !middlewares.is_empty() {
        labels.push(format!(
            "traefik.http.routers.{router_name}.middlewares={}",
            middlewares.join(",")
        ));
    }

    if entrypoint == WEBSECURE_ENTRYPOINT || (domain.custom_entrypoint.is_some() && domain.https) {
        match domain.certificate_type {
            CertificateType::Letsencrypt => {
                labels.push(format!(
                    "traefik.http.routers.{router_name}.tls.certresolver=letsencrypt"
                ));
            }
            CertificateType::Custom => {
                if let Some(resolver) = domain.custom_cert_resolver.as_deref() {
                    labels.push(format!(
                        "traefik.http.routers.{router_name}.tls.certresolver={resolver}"
                    ));
                }
            }
            CertificateType::None => {
                if domain.https {
                    labels.push(format!("traefik.http.routers.{router_name}.tls=true"));
                }
            }
        }
    }

    labels
}

/// Remove previously injected domain labels from a service's label value.
fn remove_domain_labels(
    labels: &mut Option<serde_yaml::Value>,
    app_name: &str,
    unique_config_key: i32,
) {
    let prefixes = [
        format!("traefik.http.routers.{app_name}-{unique_config_key}-"),
        format!("traefik.http.services.{app_name}-{unique_config_key}-"),
        format!("traefik.http.middlewares.stripprefix-{app_name}-{unique_config_key}."),
        format!("traefik.http.middlewares.addprefix-{app_name}-{unique_config_key}."),
    ];
    let belongs = |label: &str| prefixes.iter().any(|p| label.starts_with(p.as_str()));

    match labels {
        Some(serde_yaml::Value::Sequence(seq)) => {
            seq.retain(|v| !v.as_str().is_some_and(belongs));
        }
        Some(serde_yaml::Value::Mapping(map)) => {
            let keys: Vec<serde_yaml::Value> =
                map.keys().filter(|k| k.as_str().is_some_and(belongs)).cloned().collect();
            for key in keys {
                map.remove(key);
            }
        }
        _ => {}
    }
}

/// Ensure a network name is present on a service's `networks` value (array or
/// mapping form), plus the compose `default` network.
fn add_network_to_service(networks: &mut Option<serde_yaml::Value>, network: &str) {
    let value = networks.get_or_insert_with(|| serde_yaml::Value::Sequence(Vec::new()));
    match value {
        serde_yaml::Value::Sequence(seq) => {
            let has = seq.iter().any(|v| v.as_str() == Some(network));
            if !has {
                seq.push(serde_yaml::Value::String(network.to_owned()));
            }
            if !seq.iter().any(|v| v.as_str() == Some("default")) {
                seq.push(serde_yaml::Value::String("default".to_owned()));
            }
        }
        serde_yaml::Value::Mapping(map) => {
            let key = serde_yaml::Value::String(network.to_owned());
            if !map.contains_key(&key) {
                map.insert(key, serde_yaml::Value::Mapping(serde_yaml::Mapping::new()));
            }
            let default = serde_yaml::Value::String("default".to_owned());
            if !map.contains_key(&default) {
                map.insert(default, serde_yaml::Value::Mapping(serde_yaml::Mapping::new()));
            }
        }
        _ => {
            // Nonstandard shape: replace with an array carrying the network.
            *networks = Some(serde_yaml::Value::Sequence(vec![
                serde_yaml::Value::String(network.to_owned()),
                serde_yaml::Value::String("default".to_owned()),
            ]));
        }
    }
}

/// Remove a network from a service's `networks` value.
fn remove_network_from_service(networks: &mut Option<serde_yaml::Value>, network: &str) {
    match networks {
        Some(serde_yaml::Value::Sequence(seq)) => {
            seq.retain(|v| v.as_str() != Some(network));
        }
        Some(serde_yaml::Value::Mapping(map)) => {
            map.remove(serde_yaml::Value::String(network.to_owned()));
        }
        _ => {}
    }
}

/// Remove the oxploy-network Traefik label from a service.
fn remove_default_network_label(labels: &mut Option<serde_yaml::Value>) {
    if let Some(serde_yaml::Value::Sequence(seq)) = labels {
        seq.retain(|v| {
            !matches!(
                v.as_str(),
                Some(
                    "traefik.docker.network=oxploy-network"
                        | "traefik.swarm.network=oxploy-network"
                )
            )
        });
    }
}

/// Declare a network as external in the compose root `networks` mapping.
fn declare_network_in_root(spec: &mut ComposeSpecification, network: &str) {
    let networks = spec.networks.get_or_insert_with(std::collections::HashMap::new);
    networks.entry(network.to_owned()).or_insert_with(|| {
        oxploy_domain::compose::NetworkDefinition {
            external: Some(serde_yaml::Value::Bool(true)),
            ..Default::default()
        }
    });
}

/// Whether any service references `network` in its `networks` value.
fn network_is_used(spec: &ComposeSpecification, network: &str) -> bool {
    spec.services.as_ref().is_some_and(|services| {
        services.values().any(|svc| match &svc.networks {
            Some(serde_yaml::Value::Sequence(seq)) => {
                seq.iter().any(|v| v.as_str() == Some(network))
            }
            Some(serde_yaml::Value::Mapping(map)) => {
                map.contains_key(&serde_yaml::Value::String(network.to_owned()))
            }
            _ => false,
        })
    })
}

/// Inject Traefik domain labels (and network attachments) into a compose
/// specification. Port of upstream `addDomainToCompose`.
///
/// # Errors
///
/// [`JobError::DeployFailed`] when a domain references a service that does
/// not exist in the compose file.
pub fn add_domains_to_compose(
    spec: &mut ComposeSpecification,
    app_name: &str,
    domains: &[ComposeDomainInput],
    opts: &DomainInjectionOptions,
) -> Result<(), JobError> {
    let default_network = opts
        .target_network
        .as_deref()
        .filter(|n| !n.is_empty())
        .unwrap_or(oxploy_domain::compose::OXPLOY_NETWORK);
    let app_name_network =
        if opts.isolated { opts.isolated_network.clone() } else { default_network.to_owned() };

    let Some(services) = spec.services.as_mut() else {
        return Ok(());
    };

    // Strip previously injected domain labels first (idempotent redeploys).
    for domain in domains {
        for service in services.values_mut() {
            let key = domain.unique_config_key;
            if opts.compose_type == "stack" {
                // Stack labels live under deploy.labels (a yaml value).
                if let Some(deploy) = service.deploy.as_mut() {
                    remove_domain_labels_yaml(deploy, app_name, key);
                }
            } else {
                remove_domain_labels(&mut service.labels, app_name, key);
            }
        }
    }

    for domain in domains.iter().filter(|d| d.enabled) {
        let Some(service) = services.get_mut(&domain.service_name) else {
            return Err(JobError::DeployFailed(format!(
                "Domain \"{}\" is attached to service \"{}\" which does not exist in the compose",
                domain.host, domain.service_name
            )));
        };

        let entrypoint =
            domain.custom_entrypoint.clone().unwrap_or_else(|| WEB_ENTRYPOINT.to_owned());
        let mut http_labels = create_domain_labels(app_name, domain, &entrypoint);
        if domain.custom_entrypoint.is_none() && domain.https {
            http_labels.extend(create_domain_labels(app_name, domain, WEBSECURE_ENTRYPOINT));
        }

        let network_label = if opts.compose_type == "stack" {
            "traefik.swarm.network"
        } else {
            "traefik.docker.network"
        };
        let network_entry = format!("{network_label}={app_name_network}");

        if opts.compose_type == "stack" {
            let deploy = service
                .deploy
                .get_or_insert_with(|| serde_yaml::Value::Mapping(serde_yaml::Mapping::new()));
            if let Some(mapping) = deploy.as_mapping_mut() {
                let mut labels = match mapping.remove("labels") {
                    Some(serde_yaml::Value::Sequence(seq)) => seq,
                    Some(serde_yaml::Value::Mapping(map)) => {
                        // Normalize mapping form to sequence form.
                        map.into_iter()
                            .map(|(k, v)| match (k.as_str(), v.as_str()) {
                                (Some(k), Some(v)) => serde_yaml::Value::String(format!("{k}={v}")),
                                _ => serde_yaml::Value::String(String::new()),
                            })
                            .collect()
                    }
                    _ => Vec::new(),
                };
                if !labels.iter().any(|v| v.as_str() == Some("traefik.enable=true")) {
                    labels.push(serde_yaml::Value::String("traefik.enable=true".to_owned()));
                }
                for label in http_labels {
                    labels.push(serde_yaml::Value::String(label));
                }
                if !labels.iter().any(|v| v.as_str() == Some(&network_entry)) {
                    labels.insert(0, serde_yaml::Value::String(network_entry));
                }
                mapping.insert(
                    serde_yaml::Value::String("labels".to_owned()),
                    serde_yaml::Value::Sequence(labels),
                );
            }
        } else {
            let labels =
                service.labels.get_or_insert_with(|| serde_yaml::Value::Sequence(Vec::new()));
            if let serde_yaml::Value::Sequence(seq) = labels {
                if !seq.iter().any(|v| v.as_str() == Some("traefik.enable=true")) {
                    seq.push(serde_yaml::Value::String("traefik.enable=true".to_owned()));
                }
                for label in http_labels {
                    seq.push(serde_yaml::Value::String(label));
                }
                if !seq.iter().any(|v| v.as_str() == Some(&network_entry)) {
                    seq.insert(0, serde_yaml::Value::String(network_entry));
                }
            }
        }

        if !opts.isolated {
            add_network_to_service(&mut service.networks, default_network);
        }
    }

    // When a custom deploy-target network is selected (RUN-024), attach every
    // service in the compose stack to it (replacing any default oxploy-network
    // attachment) so services share the target network while staying isolated
    // from other networks.
    if !opts.isolated && opts.target_network.as_deref().is_some_and(|n| !n.is_empty()) {
        for service in services.values_mut() {
            add_network_to_service(&mut service.networks, default_network);
            if default_network != oxploy_domain::compose::OXPLOY_NETWORK {
                remove_network_from_service(
                    &mut service.networks,
                    oxploy_domain::compose::OXPLOY_NETWORK,
                );
            }
        }
    }

    // Per-service network attachments from `serviceNetworks`.
    for config in &opts.service_networks {
        let Some(service) = services.get_mut(&config.service_name) else {
            continue;
        };
        for name in &config.network_names {
            add_network_to_service(&mut service.networks, name);
        }
        if config.detach_default_network {
            remove_network_from_service(&mut service.networks, default_network);
            remove_network_from_service(
                &mut service.networks,
                oxploy_domain::compose::OXPLOY_NETWORK,
            );
            remove_network_from_service(&mut service.networks, "default");
            remove_default_network_label(&mut service.labels);
        }
    }

    // Declare used networks in the root so docker compose accepts them.
    if !opts.isolated {
        let injected: Vec<String> =
            opts.service_networks.iter().flat_map(|c| c.network_names.iter().cloned()).collect();
        if network_is_used(spec, default_network) {
            declare_network_in_root(spec, default_network);
        }
        if default_network != oxploy_domain::compose::OXPLOY_NETWORK
            && network_is_used(spec, oxploy_domain::compose::OXPLOY_NETWORK)
        {
            declare_network_in_root(spec, oxploy_domain::compose::OXPLOY_NETWORK);
        }
        for name in injected {
            if network_is_used(spec, &name) {
                declare_network_in_root(spec, &name);
            }
        }
    }

    Ok(())
}

/// Remove domain labels from a raw `deploy:` yaml value (stack form).
fn remove_domain_labels_yaml(
    deploy: &mut serde_yaml::Value,
    app_name: &str,
    unique_config_key: i32,
) {
    let Some(mapping) = deploy.as_mapping_mut() else {
        return;
    };
    if let Some(serde_yaml::Value::Sequence(seq)) =
        mapping.get_mut(&serde_yaml::Value::String("labels".to_owned()))
    {
        let mut labels = Some(serde_yaml::Value::Sequence(std::mem::take(seq)));
        remove_domain_labels(&mut labels, app_name, unique_config_key);
        if let Some(serde_yaml::Value::Sequence(cleaned)) = labels {
            mapping.insert(
                serde_yaml::Value::String("labels".to_owned()),
                serde_yaml::Value::Sequence(cleaned),
            );
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic, clippy::needless_collect)]
mod tests {
    use super::*;

    fn domain(host: &str, service: &str, key: i32) -> ComposeDomainInput {
        ComposeDomainInput {
            host: host.to_owned(),
            https: false,
            port: 3000,
            custom_entrypoint: None,
            path: None,
            service_name: service.to_owned(),
            unique_config_key: key,
            certificate_type: CertificateType::None,
            custom_cert_resolver: None,
            strip_path: false,
            internal_path: None,
            middlewares: vec![],
            enabled: true,
        }
    }

    fn opts(compose_type: &str) -> DomainInjectionOptions {
        DomainInjectionOptions {
            compose_type: compose_type.to_owned(),
            isolated: false,
            isolated_network: String::new(),
            service_networks: vec![],
            target_network: None,
        }
    }

    fn parse(yaml: &str) -> ComposeSpecification {
        oxploy_domain::compose::parse_compose(yaml).unwrap()
    }

    // -------------------------------------------------------------------
    // ensure_relative_path
    // -------------------------------------------------------------------

    #[test]
    fn relative_path_accepts_normal_paths() {
        assert!(ensure_relative_path("docker-compose.yml").is_ok());
        assert!(ensure_relative_path("deploy/compose.yaml").is_ok());
        assert!(ensure_relative_path("./docker-compose.yml").is_ok());
    }

    #[test]
    fn relative_path_rejects_traversal() {
        // Judge compose-templates round 10, finding 1.
        assert!(ensure_relative_path("../../etc/cron.d/x").is_err());
        assert!(ensure_relative_path("a/../../../../../etc/passwd").is_err());
        assert!(ensure_relative_path("..").is_err());
    }

    #[test]
    fn relative_path_rejects_absolute_and_nul() {
        assert!(ensure_relative_path("/etc/passwd").is_err());
        assert!(ensure_relative_path("a\0b").is_err());
    }

    #[test]
    fn relative_path_rejects_empty() {
        // Defer #12: an empty path has no components, so the old component
        // scan passed it through — it joins to the base directory itself.
        assert!(ensure_relative_path("").is_err());
        assert!(ensure_relative_path("docker-compose.yml").is_ok());
        assert!(ensure_relative_path("./sub/dir").is_ok());
    }

    // -------------------------------------------------------------------
    // sanitize_command
    // -------------------------------------------------------------------

    #[test]
    fn sanitize_accepts_plain_compose_command() {
        let out = sanitize_command("compose -p myapp up -d").unwrap();
        assert_eq!(out, "compose -p myapp up -d");
    }

    #[test]
    fn sanitize_collapses_whitespace() {
        let out = sanitize_command("  compose   -p\tmyapp   up -d ").unwrap();
        assert_eq!(out, "compose -p myapp up -d");
    }

    #[test]
    fn sanitize_rejects_semicolon_injection() {
        assert!(sanitize_command("compose up; rm -rf /").is_err());
    }

    #[test]
    fn sanitize_rejects_backtick_injection() {
        assert!(sanitize_command("compose up `rm -rf /`").is_err());
    }

    #[test]
    fn sanitize_rejects_subshell() {
        assert!(sanitize_command("compose up $(whoami)").is_err());
    }

    #[test]
    fn sanitize_rejects_single_ampersand() {
        assert!(sanitize_command("compose up -d & sleep 100").is_err());
    }

    #[test]
    fn sanitize_rejects_malformed_chain() {
        assert!(sanitize_command("compose up &&& sleep").is_err());
    }

    #[test]
    fn sanitize_accepts_compose_chain() {
        let out = sanitize_command("compose -p a up -d && docker compose -p a logs").unwrap();
        assert_eq!(out, "compose -p a up -d && docker compose -p a logs");
    }

    #[test]
    fn sanitize_rejects_unsafe_chain_tail() {
        assert!(sanitize_command("compose up && rm -rf /").is_err());
    }

    #[test]
    fn command_to_invocations_splits_chains() {
        let invocations = command_to_invocations("compose up -d && docker compose logs");
        assert_eq!(invocations.len(), 2);
        assert_eq!(invocations[0], vec!["compose", "up", "-d"]);
        assert_eq!(invocations[1], vec!["docker", "compose", "logs"]);
    }

    // -------------------------------------------------------------------
    // env file
    // -------------------------------------------------------------------

    #[test]
    fn env_file_contains_required_keys() {
        let content = build_env_file_content("myapp", Some("FOO=bar\n"), true, "a1b2c3d4");
        assert!(content.contains("APP_NAME=myapp"));
        assert!(content.contains("COMPOSE_PROJECT_NAME=myapp"));
        assert!(content.contains("FOO=bar"));
        assert!(content.contains("DOCKER_CONFIG=/root/.docker"));
        assert!(content.contains("COMPOSE_PREFIX=a1b2c3d4"));
    }

    #[test]
    fn env_file_preserves_existing_docker_config() {
        let content = build_env_file_content("app", Some("DOCKER_CONFIG=/custom\n"), false, "");
        assert_eq!(content.matches("DOCKER_CONFIG").count(), 1);
        assert!(!content.contains("COMPOSE_PREFIX"));
    }

    // -------------------------------------------------------------------
    // default args
    // -------------------------------------------------------------------

    #[test]
    fn default_args_compose_type_includes_env_file() {
        let args =
            default_compose_args("app", "docker-compose.yml", "docker-compose", Some(".env"));
        assert_eq!(&args[..3], &["compose", "-p", "app"]);
        assert!(args.contains(&"--env-file".to_owned()));
        assert!(args.windows(2).any(|w| w == ["-f", "docker-compose.yml"]));
        assert!(args.contains(&"--build".to_owned()));
    }

    #[test]
    fn default_args_stack_type() {
        let args = default_compose_args("app", "compose.yaml", "stack", None);
        assert_eq!(args[0], "stack");
        assert!(args.contains(&"--prune".to_owned()));
        assert!(args.contains(&"--with-registry-auth".to_owned()));
        assert!(!args.contains(&"--env-file".to_owned()));
    }

    // -------------------------------------------------------------------
    // domain labels
    // -------------------------------------------------------------------

    #[test]
    fn domain_labels_basic_rule() {
        let d = domain("app.example.com", "web", 1);
        let labels = create_domain_labels("myapp", &d, "web");
        assert!(labels.iter().any(|l| l.contains("Host(`app.example.com`)")));
        assert!(labels.iter().any(|l| l.contains("loadbalancer.server.port=3000")));
    }

    #[test]
    fn domain_labels_path_prefix() {
        let mut d = domain("app.example.com", "web", 1);
        d.path = Some("/api".to_owned());
        let labels = create_domain_labels("myapp", &d, "web");
        assert!(labels.iter().any(|l| l.contains("PathPrefix(`/api`)")));
    }

    #[test]
    fn domain_labels_https_adds_redirect_and_tls() {
        let mut d = domain("app.example.com", "web", 1);
        d.https = true;
        d.certificate_type = CertificateType::Letsencrypt;
        let web = create_domain_labels("myapp", &d, "web");
        assert!(web.iter().any(|l| l.contains("redirect-to-https@file")));
        let websecure = create_domain_labels("myapp", &d, "websecure");
        assert!(websecure.iter().any(|l| l.contains("tls.certresolver=letsencrypt")));
    }

    // -------------------------------------------------------------------
    // add_domains_to_compose
    // -------------------------------------------------------------------

    #[test]
    fn injects_labels_and_network_for_compose_type() {
        let mut spec = parse("services:\n  web:\n    image: nginx\n");
        add_domains_to_compose(
            &mut spec,
            "myapp",
            &[domain("x.test", "web", 1)],
            &opts("docker-compose"),
        )
        .unwrap();
        let svc = spec.services.as_ref().unwrap().get("web").unwrap();
        match &svc.labels {
            Some(serde_yaml::Value::Sequence(seq)) => {
                let joined: Vec<&str> = seq.iter().filter_map(|v| v.as_str()).collect();
                assert!(joined.iter().any(|l| l.starts_with("traefik.http.routers.")));
                assert!(joined.iter().any(|l| l.starts_with("traefik.docker.network=")));
            }
            other => panic!("expected label sequence, got {other:?}"),
        }
        match &svc.networks {
            Some(serde_yaml::Value::Sequence(seq)) => {
                let names: Vec<&str> = seq.iter().filter_map(|v| v.as_str()).collect();
                assert!(names.contains(&oxploy_domain::compose::OXPLOY_NETWORK));
            }
            other => panic!("expected network sequence, got {other:?}"),
        }
        // Root networks declares oxploy-network as external.
        let root = spec.networks.as_ref().unwrap();
        assert!(root.contains_key(oxploy_domain::compose::OXPLOY_NETWORK));
    }

    #[test]
    fn injects_labels_under_deploy_for_stack_type() {
        let mut spec = parse("services:\n  web:\n    image: nginx\n");
        add_domains_to_compose(&mut spec, "myapp", &[domain("x.test", "web", 1)], &opts("stack"))
            .unwrap();
        let svc = spec.services.as_ref().unwrap().get("web").unwrap();
        assert!(svc.deploy.is_some());
        match &svc.deploy {
            Some(serde_yaml::Value::Mapping(deploy)) => {
                assert!(deploy.get(&serde_yaml::Value::String("labels".to_owned())).is_some());
            }
            other => panic!("expected deploy mapping, got {other:?}"),
        }
    }

    #[test]
    fn unknown_service_is_an_error() {
        let mut spec = parse("services:\n  web:\n    image: nginx\n");
        let err = add_domains_to_compose(
            &mut spec,
            "myapp",
            &[domain("x.test", "missing", 1)],
            &opts("docker-compose"),
        );
        assert!(err.is_err());
    }

    #[test]
    fn reinjection_is_idempotent() {
        let mut spec = parse("services:\n  web:\n    image: nginx\n");
        let d = domain("x.test", "web", 1);
        add_domains_to_compose(
            &mut spec,
            "myapp",
            std::slice::from_ref(&d),
            &opts("docker-compose"),
        )
        .unwrap();
        add_domains_to_compose(&mut spec, "myapp", &[d], &opts("docker-compose")).unwrap();
        let svc = spec.services.as_ref().unwrap().get("web").unwrap();
        if let Some(serde_yaml::Value::Sequence(seq)) = &svc.labels {
            let router_rules = seq
                .iter()
                .filter(|v| {
                    v.as_str().is_some_and(|l| {
                        l.starts_with("traefik.http.routers.") && l.contains(".rule=")
                    })
                })
                .count();
            assert_eq!(router_rules, 1, "duplicate router rule labels after re-inject");
        } else {
            panic!("expected labels");
        }
    }

    #[test]
    fn disabled_domains_only_clean_labels() {
        let mut spec = parse("services:\n  web:\n    image: nginx\n");
        let mut d = domain("x.test", "web", 1);
        d.enabled = false;
        add_domains_to_compose(&mut spec, "myapp", &[d], &opts("docker-compose")).unwrap();
        let svc = spec.services.as_ref().unwrap().get("web").unwrap();
        assert!(svc.labels.is_none());
    }

    #[test]
    fn service_networks_attach_and_detach() {
        let mut spec = parse("services:\n  web:\n    image: nginx\n");
        let mut o = opts("docker-compose");
        o.service_networks = vec![ResolvedServiceNetwork {
            service_name: "web".to_owned(),
            network_names: vec!["extra-net".to_owned()],
            detach_default_network: true,
        }];
        add_domains_to_compose(&mut spec, "myapp", &[], &o).unwrap();
        let svc = spec.services.as_ref().unwrap().get("web").unwrap();
        match &svc.networks {
            Some(serde_yaml::Value::Sequence(seq)) => {
                let names: Vec<&str> = seq.iter().filter_map(|v| v.as_str()).collect();
                assert!(names.contains(&"extra-net"));
                assert!(!names.contains(&oxploy_domain::compose::OXPLOY_NETWORK));
            }
            other => panic!("expected network sequence, got {other:?}"),
        }
        let root = spec.networks.as_ref().unwrap();
        assert!(root.contains_key("extra-net"));
    }
}
