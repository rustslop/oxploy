//! Caddy reverse proxy implementation for Oxploy.
//!
//! Implements the [`ReverseProxy`] trait from `oxploy-proxy` using Caddy as
//! the reverse proxy. Routing is file-based via Caddyfile snippets rather
//! than Docker labels.

#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod error;
pub mod routes;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use oxploy_proxy::{
    ProxyAppConfig, ProxyAppRoutes, ProxyContainerSpec, ProxyError, ProxyInitialConfig,
    ProxyInitialFile, ProxyLabelInput, ProxyType, ReverseProxy,
};
use std::fmt::Write as _;
use tracing::{debug, info};

/// Caddy reverse proxy implementation.
#[derive(Debug, Clone)]
pub struct CaddyProxy {
    /// Caddy container image.
    pub image: String,
}

/// The site files, under the data dir of the server, which the main Caddyfile
/// imports.
const SITES_DIRECTORY: &str = "caddy/sites";

/// Where Caddy keeps the certificates it manages, under the data dir.
const DATA_DIRECTORY: &str = "caddy/data";

/// The main Caddyfile, under the data dir of a server.
pub const MAIN_CADDYFILE: &str = "caddy/Caddyfile";

/// The option of the global options that says what the listeners of Caddy
/// do, in a block.
const SERVERS_DIRECTIVE: &str = "servers";

/// The directive of a `servers` block that names the proxies Caddy takes
/// `X-Forwarded-For` from.
const TRUSTED_PROXIES_DIRECTIVE: &str = "trusted_proxies";

impl Default for CaddyProxy {
    fn default() -> Self {
        Self { image: "caddy:2-alpine".to_owned() }
    }
}

impl ReverseProxy for CaddyProxy {
    fn proxy_type(&self) -> ProxyType {
        ProxyType::Caddy
    }

    fn container_name(&self) -> &'static str {
        "oxploy-caddy"
    }

    fn generate_labels(&self, _input: &ProxyLabelInput) -> HashMap<String, String> {
        // Caddy uses file-based routing (Caddyfile snippets), not Docker labels.
        HashMap::from([
            ("com.oxploy.proxy".to_owned(), "caddy".to_owned()),
            ("com.oxploy.managed".to_owned(), "true".to_owned()),
        ])
    }

    fn write_initial_config(&self, base_path: &Path) -> Result<(), ProxyError> {
        for directory in [SITES_DIRECTORY, DATA_DIRECTORY] {
            std::fs::create_dir_all(base_path.join(directory)).map_err(ProxyError::Io)?;
        }

        // The admin API stays on the container's own loopback: `caddy reload`
        // goes through it after a site file is written, and the port is
        // never published. On-demand TLS asks the panel first (DOM-016).
        let path = base_path.join(MAIN_CADDYFILE);
        let existing = std::fs::read(&path).ok();
        let content = first_caddyfile(existing.as_deref(), &oxploy_proxy::on_demand_ask_url());
        if existing.as_deref() == Some(content.as_slice()) {
            debug!("Caddyfile already exists");
            return Ok(());
        }
        atomic_write(&path, &content)?;
        info!(rewritten = existing.is_some(), "wrote main Caddyfile");

        Ok(())
    }

    fn initial_config(&self) -> ProxyInitialConfig {
        ProxyInitialConfig {
            directories: [SITES_DIRECTORY, DATA_DIRECTORY].into_iter().map(PathBuf::from).collect(),
            files: vec![ProxyInitialFile {
                path: PathBuf::from(MAIN_CADDYFILE),
                content: first_caddyfile(None, &oxploy_proxy::on_demand_ask_url()),
                mode: None,
                replace_existing: Some(|existing| {
                    Some(first_caddyfile(Some(existing), &oxploy_proxy::on_demand_ask_url()))
                }),
            }],
        }
    }

    fn container_spec(&self, base_path: &Path, network_name: &str) -> ProxyContainerSpec {
        let caddy_dir = base_path.join("caddy").to_string_lossy().to_string();
        let data_dir = base_path.join(DATA_DIRECTORY).to_string_lossy().to_string();
        // The uploaded certificates a domain names (PRX-023), read-only.
        let certificates =
            base_path.join("traefik").join("certificates").to_string_lossy().to_string();

        ProxyContainerSpec {
            name: self.container_name().to_owned(),
            image: self.image.clone(),
            env: HashMap::new(),
            labels: HashMap::from([
                ("com.oxploy.managed".to_owned(), "true".to_owned()),
                ("com.oxploy.proxy".to_owned(), "caddy".to_owned()),
            ]),
            binds: vec![
                format!("{caddy_dir}:/etc/caddy:rw"),
                format!("{data_dir}:/data:rw"),
                format!("{certificates}:{}:ro", routes::CONTAINER_CERTIFICATES_DIR),
            ],
            port_bindings: vec![
                (80, 80, "tcp".to_owned()),
                (443, 443, "tcp".to_owned()),
                (443, 443, "udp".to_owned()),
            ],
            network: Some(network_name.to_owned()),
            restart_policy: Some("always".to_owned()),
            cmd: vec![],
        }
    }

    fn write_app_config(
        &self,
        base_path: &Path,
        app_name: &str,
        config: &ProxyAppConfig,
    ) -> Result<(), ProxyError> {
        let sites_dir = base_path.join("caddy/sites");
        std::fs::create_dir_all(&sites_dir).map_err(ProxyError::Io)?;

        let domains = if config.domains.is_empty() {
            return Err(ProxyError::InvalidConfig("At least one domain is required".to_owned()));
        } else {
            config.domains.join(", ")
        };

        let mut content = format!("{domains} {{\n");
        let _ = writeln!(content, "    reverse_proxy {app_name}:{}", config.port);

        if config.https {
            // Caddy auto-HTTPS by default — no extra config needed.
        } else {
            content.push_str("    tls internal\n");
        }

        content.push_str("}\n");

        let path = sites_dir.join(format!("{app_name}.caddy"));
        atomic_write(&path, content.as_bytes())?;
        info!(app = app_name, "wrote Caddy site config");

        Ok(())
    }

    fn remove_app_config(&self, base_path: &Path, app_name: &str) -> Result<(), ProxyError> {
        let path = base_path.join("caddy/sites").join(format!("{app_name}.caddy"));
        match std::fs::remove_file(&path) {
            Ok(()) => {
                debug!(app = app_name, "removed Caddy site config");
                Ok(())
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(ProxyError::Io(e)),
        }
    }

    fn capabilities(&self) -> &'static oxploy_proxy::ProxyCapabilities {
        &oxploy_proxy::ProxyCapabilities::CADDY
    }

    fn render_app_routes(
        &self,
        routes: &ProxyAppRoutes,
    ) -> Result<Vec<oxploy_proxy::ProxyConfigFile>, ProxyError> {
        routes::render_app_routes(routes)
    }

    fn app_route_files(&self, app_name: &str) -> Vec<std::path::PathBuf> {
        vec![routes::app_route_file(app_name)]
    }

    fn reload_command(&self) -> Option<String> {
        Some(routes::RELOAD_COMMAND.to_owned())
    }

    fn probe_command(&self) -> Option<String> {
        Some(routes::PROBE_COMMAND.to_owned())
    }
}

/// The main Caddyfile Oxploy writes: the admin API on the container's own
/// loopback, the ask endpoint of on-demand TLS (DOM-016), and the site files.
#[must_use]
pub fn main_caddyfile(ask_url: &str) -> String {
    format!(
        "{{\n    admin 127.0.0.1:2019\n    on_demand_tls {{\n        ask {ask_url}\n    }}\n}}\n\nimport sites/*.caddy\n"
    )
}

/// The main Caddyfile as the first config leaves it (PRX-025).
///
/// Where none is there, it is the one Oxploy writes. One that keeps the admin
/// API off is replaced, since `caddy reload` goes through it. One written
/// before on-demand TLS keeps what it has, an admin's edits included, and
/// gains the ask endpoint, without which Caddy would get a certificate for
/// any name pointed at the server. One that already asks is left as it is.
#[must_use]
pub fn first_caddyfile(existing: Option<&[u8]>, ask_url: &str) -> Vec<u8> {
    let Some(existing) = existing.and_then(|bytes| std::str::from_utf8(bytes).ok()) else {
        return main_caddyfile(ask_url).into_bytes();
    };
    if existing.contains("admin off") {
        return main_caddyfile(ask_url).into_bytes();
    }
    if existing.contains("on_demand_tls") {
        return existing.as_bytes().to_vec();
    }
    with_on_demand(existing, ask_url).into_bytes()
}

/// A Caddyfile that predates on-demand TLS, with the ask endpoint added to
/// its global options. Everything it had, an admin's edits included, stays.
#[must_use]
pub fn with_on_demand(existing: &str, ask_url: &str) -> String {
    let block = format!("    on_demand_tls {{\n        ask {ask_url}\n    }}\n");
    if existing.trim_start().starts_with('{')
        && let Some(end) = existing.lines().position(|line| line.trim() == "}")
    {
        let mut out = String::with_capacity(existing.len() + block.len());
        for (n, line) in existing.lines().enumerate() {
            if n == end {
                out.push_str(&block);
            }
            out.push_str(line);
            out.push('\n');
        }
        return out;
    }
    format!("{{\n{block}}}\n\n{existing}")
}

/// The line as Caddy reads it: without the comment that ends it, or that is
/// the whole of it.
fn code(line: &str) -> &str {
    let body = line.trim();
    let end = if body.starts_with('#') { 0 } else { body.find(" #").unwrap_or(body.len()) };
    body[..end].trim_end()
}

/// The whitespace a line starts with.
fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// The arguments of the directive of a line, where its first word is
/// `directive`; `None` for any other line, and for one that opens a block.
fn args_of<'a>(line: &'a str, directive: &str) -> Option<Vec<&'a str>> {
    let text = code(line);
    if text.ends_with('{') {
        return None;
    }
    let mut words = text.split_whitespace();
    words.next().filter(|first| *first == directive)?;
    Some(words.collect())
}

/// Whether a line opens the `servers` block that names no listener, which is
/// the one that holds for every listener that has no block of its own.
fn opens_all_listeners(text: &str) -> bool {
    let mut words = text.split_whitespace();
    words.next() == Some(SERVERS_DIRECTIVE) && words.next() == Some("{") && words.next().is_none()
}

/// The directive that names `trusted`, the proxies Caddy takes
/// `X-Forwarded-For` from (OBS-031).
fn trusted_proxies_directive(trusted: &[String]) -> String {
    format!("{TRUSTED_PROXIES_DIRECTIVE} static {}", trusted.join(" "))
}

/// A `servers` block that names no listener with nothing but the directive
/// that names `trusted`, indented by `indent`.
fn servers_block(indent: &str, trusted: &[String]) -> String {
    format!(
        "{indent}{SERVERS_DIRECTIVE} {{\n{indent}    {}\n{indent}}}",
        trusted_proxies_directive(trusted)
    )
}

/// Where the trusted proxies of a Caddyfile are (OBS-031).
#[derive(Debug, PartialEq, Eq)]
struct TrustedProxiesPlace {
    /// The line that closes the global options block.
    close: usize,
    /// The whitespace the options of the block start with.
    indent: String,
    /// The line that opens the `servers` block which names no listener, and
    /// the one that closes it.
    servers: Option<(usize, usize)>,
    /// The directive in that block that names the proxies, with its
    /// arguments.
    directive: Option<(usize, Vec<String>)>,
}

/// Find where the trusted proxies of a Caddyfile are in the global options
/// block that opens at `open`; `None` where the block does not close.
fn trusted_proxies_in(lines: &[&str], open: usize) -> Option<TrustedProxiesPlace> {
    let mut indent = String::new();
    let mut servers = None;
    let mut servers_close = None;
    let mut directive = None;
    let mut depth = 1usize;
    for (n, line) in lines.iter().enumerate().skip(open + 1) {
        let text = code(line);
        if text.is_empty() {
            continue;
        }
        if text == "}" {
            depth -= 1;
            match depth {
                0 => {
                    return Some(TrustedProxiesPlace {
                        close: n,
                        indent,
                        servers: servers.zip(servers_close),
                        directive,
                    });
                }
                1 if servers.is_some() && servers_close.is_none() => servers_close = Some(n),
                _ => {}
            }
            continue;
        }
        let opens = text.ends_with('{');
        if depth == 1 && indent.is_empty() {
            indent_of(line).clone_into(&mut indent);
        }
        match depth {
            1 if opens && opens_all_listeners(text) && servers.is_none() => servers = Some(n),
            2 if servers.is_some() && servers_close.is_none() && directive.is_none() => {
                directive = args_of(line, TRUSTED_PROXIES_DIRECTIVE)
                    .map(|args| (n, args.into_iter().map(str::to_owned).collect()));
            }
            _ => {}
        }
        if opens {
            depth += 1;
        }
    }
    None
}

/// Whether the `servers` block from `open` to `close` holds nothing but the
/// line `directive`.
fn holds_only(lines: &[&str], open: usize, directive: usize, close: usize) -> bool {
    (open + 1..close).filter(|&n| n != directive).all(|n| code(lines[n]).is_empty())
}

/// The change that writes the proxies of a Caddyfile: what to put in place
/// of its lines `start..=end`, which `with` empty takes out, and which gains
/// `with` before `start` where `start` is past `end`.
type Edit = (usize, usize, Vec<String>);

/// The change that makes `trusted` the proxies a Caddyfile names in place of
/// `previous`; `None` where nothing changes.
fn edit_for(
    lines: &[&str],
    place: &TrustedProxiesPlace,
    trusted: &[String],
    previous: &[String],
) -> Option<Edit> {
    let named = |names: &[String]| -> Vec<String> {
        std::iter::once("static".to_owned()).chain(names.iter().cloned()).collect()
    };
    if let Some((at, args)) = &place.directive {
        if trusted.is_empty() {
            if previous.is_empty() || *args != named(previous) {
                return None;
            }
            // The block goes with the directive where it held nothing else.
            return Some(match place.servers {
                Some((open, close)) if holds_only(lines, open, *at, close) => {
                    (open, close, Vec::new())
                }
                _ => (*at, *at, Vec::new()),
            });
        }
        if *args == named(trusted) {
            return None;
        }
        let line = format!("{}{}", indent_of(lines[*at]), trusted_proxies_directive(trusted));
        return Some((*at, *at, vec![line]));
    }
    if trusted.is_empty() {
        return None;
    }
    let directive = trusted_proxies_directive(trusted);
    if let Some((open, _)) = place.servers {
        let line = format!("{}    {directive}", indent_of(lines[open]));
        return Some((open + 1, open, vec![line]));
    }
    let block = servers_block(&place.indent, trusted);
    Some((place.close, place.close - 1, block.lines().map(str::to_owned).collect()))
}

/// The main Caddyfile with the proxies Caddy takes `X-Forwarded-For` from
/// (OBS-031).
///
/// They are written as `trusted_proxies static ...` into the `servers` block
/// of the global options, the one that names no listener, which holds for
/// every listener that has no block of its own; there Caddy takes the
/// client's address from the header behind one of them. A block that is not
/// there is made, and so is the global options block of a file that has
/// none. What is answered is the text to write, `None` where nothing
/// changes.
///
/// A list that is not empty takes the place of what the directive named. An
/// empty list takes the directive out only where it names `previous`, what
/// Oxploy wrote last, and the block with it where it held nothing else: one
/// the admin wrote by hand is left as it is. Nothing else of the file is
/// touched, an admin's edits included.
///
/// # Errors
///
/// [`ProxyError::InvalidConfig`] where the global options block does not
/// close.
pub fn with_trusted_proxies(
    existing: &str,
    trusted: &[String],
    previous: &[String],
) -> Result<Option<String>, ProxyError> {
    let lines: Vec<&str> = existing.lines().collect();
    let open = lines
        .iter()
        .position(|line| !code(line).is_empty())
        .filter(|&open| code(lines[open]) == "{");
    let Some(open) = open else {
        return Ok((!trusted.is_empty())
            .then(|| format!("{{\n{}}}\n\n{existing}", servers_block("    ", trusted))));
    };
    let place = trusted_proxies_in(&lines, open).ok_or_else(|| {
        ProxyError::InvalidConfig(
            "the global options block of the Caddyfile does not close".to_owned(),
        )
    })?;
    let Some((start, end, with)) = edit_for(&lines, &place, trusted, previous) else {
        return Ok(None);
    };
    let mut out = String::with_capacity(existing.len() + 64);
    for (n, line) in lines.iter().enumerate() {
        if n == start {
            for new in &with {
                out.push_str(new);
                out.push('\n');
            }
        }
        if (start..=end).contains(&n) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    Ok(Some(out))
}

/// Atomic write — temp file + rename, same pattern as traefik crate.
fn atomic_write(path: &Path, content: &[u8]) -> Result<(), ProxyError> {
    use std::io::Write;

    let parent = path.parent().ok_or_else(|| {
        ProxyError::InvalidConfig(format!("no parent directory for {}", path.display()))
    })?;

    let mut tmp = tempfile::Builder::new()
        .prefix(".oxploy-caddy-")
        .suffix(".tmp")
        .tempfile_in(parent)
        .map_err(ProxyError::Io)?;

    tmp.write_all(content).map_err(ProxyError::Io)?;
    tmp.flush().map_err(ProxyError::Io)?;

    let tmp_path = tmp.into_temp_path();
    tmp_path.persist(path).map_err(|e| ProxyError::Io(e.error))?;

    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn caddy_proxy_type() {
        let proxy = CaddyProxy::default();
        assert_eq!(proxy.proxy_type(), ProxyType::Caddy);
        assert_eq!(proxy.container_name(), "oxploy-caddy");
    }

    #[test]
    fn caddy_labels_are_minimal() {
        let proxy = CaddyProxy::default();
        let input = ProxyLabelInput {
            app_name: "test".to_owned(),
            domain: "test.com".to_owned(),
            port: 3000,
            https: true,
        };
        let labels = proxy.generate_labels(&input);
        assert_eq!(labels.get("com.oxploy.proxy").unwrap(), "caddy");
    }

    #[test]
    fn write_initial_config_creates_dirs_and_caddyfile() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.write_initial_config(dir.path()).unwrap();

        assert!(dir.path().join("caddy/Caddyfile").exists());
        assert!(dir.path().join("caddy/sites").is_dir());
        assert!(dir.path().join("caddy/data").is_dir());
        assert!(dir.path().join("caddy/Caddyfile").exists());

        let content = std::fs::read_to_string(dir.path().join("caddy/Caddyfile")).unwrap();
        assert!(content.contains("import sites/*.caddy"));
    }

    #[test]
    fn write_initial_config_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.write_initial_config(dir.path()).unwrap();
        proxy.write_initial_config(dir.path()).unwrap();

        // Content should be unchanged
        let content = std::fs::read_to_string(dir.path().join("caddy/Caddyfile")).unwrap();
        assert!(content.contains("import sites/*.caddy"));
    }

    #[test]
    fn write_app_config_creates_site_file() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.write_initial_config(dir.path()).unwrap();

        let config =
            ProxyAppConfig { domains: vec!["app.example.com".to_owned()], port: 3000, https: true };
        proxy.write_app_config(dir.path(), "myapp", &config).unwrap();

        let path = dir.path().join("caddy/sites/myapp.caddy");
        assert!(path.exists());

        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("app.example.com"));
        assert!(content.contains("reverse_proxy myapp:3000"));
        // HTTPS = no "tls internal" line
        assert!(!content.contains("tls internal"));
    }

    #[test]
    fn write_app_config_http_only() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.write_initial_config(dir.path()).unwrap();

        let config =
            ProxyAppConfig { domains: vec!["dev.local".to_owned()], port: 8080, https: false };
        proxy.write_app_config(dir.path(), "devapp", &config).unwrap();

        let content = std::fs::read_to_string(dir.path().join("caddy/sites/devapp.caddy")).unwrap();
        assert!(content.contains("tls internal"));
    }

    #[test]
    fn remove_app_config_deletes_file() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.write_initial_config(dir.path()).unwrap();

        let config =
            ProxyAppConfig { domains: vec!["rm.local".to_owned()], port: 3000, https: false };
        proxy.write_app_config(dir.path(), "rmme", &config).unwrap();
        assert!(dir.path().join("caddy/sites/rmme.caddy").exists());

        proxy.remove_app_config(dir.path(), "rmme").unwrap();
        assert!(!dir.path().join("caddy/sites/rmme.caddy").exists());
    }

    #[test]
    fn remove_nonexistent_app_is_ok() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        proxy.remove_app_config(dir.path(), "ghost").unwrap();
    }

    #[test]
    fn container_spec_has_correct_ports() {
        let dir = tempfile::tempdir().unwrap();
        let proxy = CaddyProxy::default();
        let spec = proxy.container_spec(dir.path(), "oxploy-network");

        assert_eq!(spec.image, "caddy:2-alpine");
        assert_eq!(spec.name, "oxploy-caddy");
        assert_eq!(spec.port_bindings.len(), 3);
        assert!(spec.binds.iter().any(|b| b.contains("/etc/caddy")));
        assert!(
            !spec.binds.iter().any(|b| b.contains("docker.sock")),
            "Caddy should not mount docker.sock"
        );
    }
}
