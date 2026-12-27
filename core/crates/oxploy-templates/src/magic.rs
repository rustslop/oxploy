//! Magic variables of a raw compose file: the `SERVICE_*` names a
//! Coolify-style template leaves for the platform to fill in.
//!
//! The behaviour follows three Coolify helpers, read and rebuilt here rather
//! than translated: `serviceParser` in `bootstrap/helpers/parsers.php`,
//! `parseServiceEnvironmentVariable` in `bootstrap/helpers/services.php`, and
//! `generateEnvValue`, `generateFqdn` and `generateUrl` in
//! `bootstrap/helpers/shared.php`.
//!
//! Nothing here touches a database. [`scan_compose`] reads a compose file and
//! [`resolve`] turns the scan into values and domains, generating only what
//! `existing` does not hold. The caller stores what it gets back and passes
//! the stored rows in again on the next deploy, so a value is generated once
//! and a redeploy never rotates a password.
//!
//! # Forms
//!
//! | Variable | Value |
//! |---|---|
//! | `SERVICE_PASSWORD_NAME`, `SERVICE_PASSWORD_64_NAME` | 16 or 64 letters and digits |
//! | `SERVICE_PASSWORDWITHSYMBOLS_NAME`, `..._64_NAME` | the same, with symbols |
//! | `SERVICE_USER_NAME`, `SERVICE_LOWERCASEUSER_NAME` | 16 letters and digits |
//! | `SERVICE_BASE64_NAME`, `..._32_NAME`, `..._64_NAME`, `..._128_NAME` | 32, 32, 64 or 128 letters and digits (not base64) |
//! | `SERVICE_REALBASE64_NAME`, `..._32_NAME`, `..._64_NAME`, `..._128_NAME` | base64 of 32, 32, 64 or 128 random bytes |
//! | `SERVICE_HEX_32_NAME`, `SERVICE_HEX_64_NAME`, `SERVICE_HEX_128_NAME` | 32, 64 or 128 hex characters |
//! | `SERVICE_SUPABASEANON_NAME`, `SERVICE_SUPABASESERVICE_NAME` | a JWT signed with `SERVICE_PASSWORD_JWT` |
//! | `SERVICE_FQDN_NAME`, `SERVICE_URL_NAME` | a host on the server, and `http://` on it |
//! | `SERVICE_FQDN_NAME_3000`, `SERVICE_URL_NAME_3000` | the same host with the port |
//!
//! `NAME` may contain underscores. A name is found where a service's
//! `environment` or `build.args` lists it without a value
//! (`- SERVICE_URL_APP_3000`), gives it a path (`- SERVICE_URL_APPWRITE=/v1`)
//! or reads it in another value
//! (`postgres://$SERVICE_USER_DB:$SERVICE_PASSWORD_DB@db`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasher, DefaultHasher, Hash, Hasher};

use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STANDARD};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use rand::Rng;
use serde::Serialize;
use time::OffsetDateTime;

use crate::{TemplateError, TemplateResult};

/// The prefix every magic variable starts with.
const MAGIC_PREFIX: &str = "SERVICE_";

/// The key whose value signs the Supabase tokens (`SERVICE_PASSWORD_JWT`).
const SUPABASE_SIGNING_KEY: &str = "SERVICE_PASSWORD_JWT";

/// Letters and digits: the alphabet of passwords, users and `BASE64` values.
const ALPHANUMERIC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// Symbols of `PASSWORDWITHSYMBOLS`. Quotes, backslash and backtick are left
/// out: a `.env` file cannot hold them as they are.
const SYMBOLS: &[u8] = b"!@#$%^&*-_=+?.,;:()[]{}";

/// The most characters a password or a random text is generated at.
const MAX_RANDOM_LENGTH: usize = 4096;

/// The characters a host label gives to a name and to the app name. Both
/// together with the dash between them stay inside one DNS label of 63.
const LABEL_PART: usize = 30;

/// The role a Supabase token is issued for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupabaseRole {
    /// `SERVICE_SUPABASEANON_*`: the public, anonymous role.
    Anon,
    /// `SERVICE_SUPABASESERVICE_*`: the role that bypasses row-level security.
    ServiceRole,
}

impl SupabaseRole {
    /// The `role` claim of the token.
    fn claim(self) -> &'static str {
        match self {
            Self::Anon => "anon",
            Self::ServiceRole => "service_role",
        }
    }
}

/// What a magic variable asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MagicKind {
    /// Letters and digits, with symbols when asked.
    Password {
        /// Characters.
        length: usize,
        /// Whether symbols are mixed in.
        symbols: bool,
    },
    /// Random letters and digits. Upstream calls it base64 without it being so.
    Random {
        /// Characters.
        length: usize,
    },
    /// Base64 of random bytes.
    RealBase64 {
        /// Random bytes, before encoding.
        bytes: usize,
    },
    /// Hexadecimal characters.
    Hex {
        /// Characters, so twice the random bytes.
        chars: usize,
    },
    /// A username: random letters and digits, lowercased when asked.
    User {
        /// Whether the name is lowercased.
        lowercase: bool,
    },
    /// A JWT signed with `SERVICE_PASSWORD_JWT`.
    SupabaseJwt {
        /// The `role` claim of the token.
        role: SupabaseRole,
    },
    /// `SERVICE_FQDN_*`: a host, with the port when the key has one.
    Fqdn,
    /// `SERVICE_URL_*`: `http://` and the host of the same name.
    Url,
}

impl MagicKind {
    /// Whether the value is a credential. Credentials are the rows a caller
    /// encrypts; hosts and URLs are not.
    #[must_use]
    pub fn is_secret(self) -> bool {
        !matches!(self, Self::Fqdn | Self::Url)
    }
}

/// One magic variable of a compose file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagicVariable {
    /// The variable as the compose file names it, for example
    /// `SERVICE_URL_APP_3000`.
    pub key: String,
    /// What it asks for.
    pub kind: MagicKind,
    /// The compose service that declares it, or that first reads it in a
    /// value. A domain is created on this service.
    pub service: String,
    /// `SERVICE_FQDN_*` and `SERVICE_URL_*`: the name after the command, as
    /// the key spells it (`APP` in `SERVICE_URL_APP_3000`).
    pub name: Option<String>,
    /// `SERVICE_FQDN_*` and `SERVICE_URL_*`: the port suffix of the key.
    pub port: Option<u16>,
    /// The path given as the declared value (`- SERVICE_URL_APPWRITE=/v1`).
    pub path: Option<String>,
    /// Whether an `environment` or `build.args` entry names the variable, so
    /// Docker Compose resolves it from the `.env` file.
    pub declared: bool,
}

impl MagicVariable {
    /// Whether the variable is a host or a URL, and so needs a domain.
    #[must_use]
    pub fn is_domain(&self) -> bool {
        matches!(self.kind, MagicKind::Fqdn | MagicKind::Url)
    }
}

/// What a compose file asks for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MagicScan {
    /// Every magic variable, once, in the order the file first names it.
    pub variables: Vec<MagicVariable>,
    /// The port of the `# port:` header comment: the port of a service whose
    /// variables do not spell one out.
    pub default_port: Option<u16>,
    /// The container ports each service publishes, the first one first.
    service_ports: HashMap<String, Vec<u16>>,
}

impl MagicScan {
    /// Add a variable, or move a known one to the service that declares it.
    fn insert(&mut self, var: MagicVariable) {
        match self.variables.iter_mut().find(|known| known.key == var.key) {
            Some(known) if var.declared && !known.declared => {
                known.service = var.service;
                known.declared = true;
                known.path = var.path;
            }
            Some(_) => {}
            None => self.variables.push(var),
        }
    }
}

/// Read every magic variable of a compose file.
///
/// A file that names no magic variable gives a scan with nothing in it.
///
/// # Errors
///
/// [`TemplateError::Render`] when the file is not YAML.
pub fn scan_compose(compose_yaml: &str) -> TemplateResult<MagicScan> {
    let root: serde_yaml::Value = serde_yaml::from_str(compose_yaml).map_err(|e| {
        TemplateError::Render(format!("magic variables: the compose file does not parse: {e}"))
    })?;
    let mut scan = MagicScan { default_port: header_port(compose_yaml), ..Default::default() };

    let Some(services) = root.get("services").and_then(serde_yaml::Value::as_mapping) else {
        return Ok(scan);
    };
    for (service_key, service) in services {
        let (Some(service_name), Some(service)) = (service_key.as_str(), service.as_mapping())
        else {
            continue;
        };
        let build_args = service
            .get("build")
            .and_then(serde_yaml::Value::as_mapping)
            .and_then(|build| build.get("args"));
        let entries = environment_entries(service.get("environment"))
            .into_iter()
            .chain(environment_entries(build_args));
        for (name, value) in entries {
            let asked = parse_key(&name).and_then(|(kind, var_name, port)| {
                let path = match (&kind, value.as_deref()) {
                    (MagicKind::Fqdn | MagicKind::Url, Some(path)) if path.starts_with('/') => {
                        Some(path.to_owned())
                    }
                    (_, Some(_)) => return None,
                    _ => None,
                };
                Some((kind, var_name, port, path))
            });
            let found = match asked {
                Some((kind, var_name, port, path)) => {
                    vec![MagicVariable {
                        key: name,
                        kind,
                        service: service_name.to_owned(),
                        name: var_name,
                        port,
                        path,
                        declared: true,
                    }]
                }
                None => value
                    .as_deref()
                    .filter(|value| value.contains('$'))
                    .into_iter()
                    .flat_map(references)
                    .filter_map(|reference| {
                        let (kind, var_name, port) = parse_key(&reference)?;
                        Some(MagicVariable {
                            declared: reference == name,
                            key: reference,
                            kind,
                            service: service_name.to_owned(),
                            name: var_name,
                            port,
                            path: None,
                        })
                    })
                    .collect(),
            };
            for var in found {
                scan.insert(var);
            }
        }
        scan.service_ports.insert(service_name.to_owned(), published_ports(service.get("ports")));
    }
    Ok(scan)
}

/// The `environment` or `build.args` entries of a service as `(name, value)`
/// pairs. The list form gives `- NAME` and `- NAME=value`; the map form gives
/// `NAME: value`, where a number or a flag counts as that text. An empty
/// value counts as none.
fn environment_entries(value: Option<&serde_yaml::Value>) -> Vec<(String, Option<String>)> {
    fn entry(name: &str, value: Option<String>) -> (String, Option<String>) {
        (name.trim().to_owned(), value.filter(|value| !value.is_empty()))
    }
    match value {
        Some(serde_yaml::Value::Sequence(sequence)) => sequence
            .iter()
            .filter_map(|item| {
                let text = item.as_str()?;
                let (name, value) = text.split_once('=').unwrap_or((text, ""));
                Some(entry(name, Some(value.to_owned())))
            })
            .collect(),
        Some(serde_yaml::Value::Mapping(mapping)) => mapping
            .iter()
            .filter_map(|(name, value)| {
                let value = match value {
                    serde_yaml::Value::Null => None,
                    serde_yaml::Value::String(text) => Some(text.clone()),
                    serde_yaml::Value::Number(number) => Some(number.to_string()),
                    serde_yaml::Value::Bool(flag) => Some(flag.to_string()),
                    _ => return None,
                };
                Some(entry(name.as_str()?, value))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The container ports a service publishes, in the order of the file.
fn published_ports(ports: Option<&serde_yaml::Value>) -> Vec<u16> {
    ports
        .and_then(serde_yaml::Value::as_sequence)
        .map_or_else(Vec::new, |sequence| sequence.iter().filter_map(container_port).collect())
}

/// The container port of one `ports` entry, in the short or the long syntax.
fn container_port(port: &serde_yaml::Value) -> Option<u16> {
    let text = match port {
        serde_yaml::Value::String(text) => text.as_str(),
        serde_yaml::Value::Mapping(mapping) => {
            return mapping
                .get("target")
                .and_then(serde_yaml::Value::as_u64)
                .and_then(|target| u16::try_from(target).ok());
        }
        _ => return None,
    };
    let container = text.rsplit_once(':').map_or(text, |(_, container)| container);
    container.split('/').next().and_then(|port| port.parse().ok())
}

/// The port of the `# port:` header comment, above the first content of the
/// file.
fn header_port(compose_yaml: &str) -> Option<u16> {
    compose_yaml
        .lines()
        .take_while(|line| line.trim().is_empty() || line.trim_start().starts_with('#'))
        .find_map(|line| {
            line.trim_start().strip_prefix('#')?.trim().strip_prefix("port:")?.trim().parse().ok()
        })
}

/// The `SERVICE_...` names that a value reads from the environment: `$NAME`,
/// or `${NAME` with or without a default. `$$NAME` is escaped and is not read.
fn references(value: &str) -> Vec<String> {
    let bytes = value.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(dollar) = value[at..].find('$') {
        let start = at + dollar;
        at = start + 1;
        if (start > 0 && bytes[start - 1] == b'$') || bytes.get(at) == Some(&b'$') {
            continue;
        }
        let brace = usize::from(bytes.get(at) == Some(&b'{'));
        let rest = &value[at + brace..];
        let length =
            rest.bytes().take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_').count();
        let name = &rest[..length];
        if name.starts_with(MAGIC_PREFIX) {
            found.push(name.to_owned());
        }
        at += brace + length;
    }
    found
}

/// Whether a part of a key is digits only.
fn digits(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
}

/// Split `NAME`, or `SIZE_NAME`, into the size and the name. `NAME` alone
/// takes the default size, and a size above `max` is no size at all.
fn sized(tail: &str, default: usize, max: usize) -> Option<(usize, &str)> {
    match tail.split_once('_') {
        Some((size, name)) if digits(size) && !name.is_empty() => {
            let size = size.parse::<usize>().ok().filter(|size| (1..=max).contains(size))?;
            Some((size, name))
        }
        _ => Some((default, tail)),
    }
}

/// Read a variable name as a magic variable: what it asks for, and for a host
/// or a URL the name and the port it spells.
fn parse_key(key: &str) -> Option<(MagicKind, Option<String>, Option<u16>)> {
    let (command, tail) = key.strip_prefix(MAGIC_PREFIX)?.split_once('_')?;
    if tail.is_empty() || !tail.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_') {
        return None;
    }
    match command {
        "FQDN" | "URL" => {
            let (name, port) = match tail.rsplit_once('_') {
                Some((name, last)) if digits(last) => {
                    (name, last.parse::<u16>().ok().filter(|port| *port > 0))
                }
                _ => (tail, None),
            };
            let kind = if command == "FQDN" { MagicKind::Fqdn } else { MagicKind::Url };
            Some((kind, Some(name.to_owned()), port))
        }
        "PASSWORD" | "PASSWORDWITHSYMBOLS" => {
            let (length, name) = sized(tail, 16, MAX_RANDOM_LENGTH)?;
            Some((
                MagicKind::Password { length, symbols: command == "PASSWORDWITHSYMBOLS" },
                Some(name.to_owned()),
                None,
            ))
        }
        "BASE64" => {
            let (length, name) = sized(tail, 32, MAX_RANDOM_LENGTH)?;
            Some((MagicKind::Random { length }, Some(name.to_owned()), None))
        }
        "REALBASE64" => {
            let (bytes, name) = sized(tail, 32, MAX_RANDOM_LENGTH)?;
            Some((MagicKind::RealBase64 { bytes }, Some(name.to_owned()), None))
        }
        "HEX" => {
            let (chars, name) = sized(tail, 32, MAX_RANDOM_LENGTH)?;
            Some((MagicKind::Hex { chars }, Some(name.to_owned()), None))
        }
        "USER" => Some((MagicKind::User { lowercase: false }, None, None)),
        "LOWERCASEUSER" => Some((MagicKind::User { lowercase: true }, None, None)),
        "SUPABASEANON" => Some((MagicKind::SupabaseJwt { role: SupabaseRole::Anon }, None, None)),
        "SUPABASESERVICE" => {
            Some((MagicKind::SupabaseJwt { role: SupabaseRole::ServiceRole }, None, None))
        }
        _ => None,
    }
}

/// What the values of a scan are made for.
#[derive(Debug, Clone, Copy)]
pub struct MagicContext<'a> {
    /// The app name of the compose. It ends every host, so two composes that
    /// name a service alike do not share one.
    pub app_name: &'a str,
    /// The IP address of the server the compose deploys on. Dots and colons
    /// become dashes, as `sslip.io` reads them.
    pub server_ip: &'a str,
}

/// A variable with the value it takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagicEnvRow {
    /// The variable, as the compose file names it.
    pub key: String,
    /// Its value: the one that was stored, or a new one.
    pub value: String,
    /// Whether the value is a credential, which a caller stores encrypted.
    pub secret: bool,
    /// Whether the value is new. A stored value is never made again.
    pub generated: bool,
}

/// The domain a host or URL variable needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MagicDomain {
    /// The first variable that asked for the domain.
    pub key: String,
    /// The host.
    pub host: String,
    /// The port the proxy routes to: the one in the key, the one of the
    /// `# port:` header, or the first one the service publishes. `None`
    /// leaves the port to the proxy's default.
    pub port: Option<u16>,
    /// The path of the declared value.
    pub path: Option<String>,
    /// The compose service the domain routes to.
    pub service_name: String,
}

/// The values and domains of a scan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MagicResolution {
    /// Every variable of the scan, and the pair a host or URL variable comes
    /// in, each with a stored or a new value.
    pub env: Vec<MagicEnvRow>,
    /// One domain for each name of a host or URL variable.
    pub domains: Vec<MagicDomain>,
}

/// Give every variable of a scan its value, and say which domains they need.
///
/// A value that `existing` holds is kept as it is, whatever it is, and comes
/// back with `generated` off. Only a variable that has no stored value is
/// generated. A Supabase token is signed with the stored or the new value of
/// `SERVICE_PASSWORD_JWT`; a compose without that variable gives it none, and
/// the token is left out.
///
/// The host and the URL of one name share that host, and so do their forms
/// with a port: `SERVICE_URL_APP_3000` fills `SERVICE_FQDN_APP`,
/// `SERVICE_URL_APP`, `SERVICE_FQDN_APP_3000` and `SERVICE_URL_APP_3000`. A
/// stored base pair decides the host for all of them.
#[must_use]
pub fn resolve<S: BuildHasher>(
    scan: &MagicScan,
    ctx: &MagicContext<'_>,
    existing: &HashMap<String, String, S>,
) -> MagicResolution {
    let mut values: BTreeMap<String, String> = existing
        .iter()
        .filter(|(key, _)| parse_key(key).is_some())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut generated: HashSet<String> = HashSet::new();
    let mut touched: Vec<String> = Vec::new();

    // Credentials first, then the tokens they sign: a token that is made now
    // needs a signing key that is made now too.
    for tokens in [false, true] {
        for var in &scan.variables {
            if var.is_domain() || matches!(var.kind, MagicKind::SupabaseJwt { .. }) != tokens {
                continue;
            }
            if values.contains_key(&var.key) {
                touched.push(var.key.clone());
                continue;
            }
            let value = match var.kind {
                MagicKind::SupabaseJwt { role } => {
                    values.get(SUPABASE_SIGNING_KEY).and_then(|secret| supabase_jwt(secret, role))
                }
                kind => Some(generate(kind)),
            };
            if let Some(value) = value {
                generated.insert(var.key.clone());
                touched.push(var.key.clone());
                values.insert(var.key.clone(), value);
            }
        }
    }

    let mut domains: Vec<MagicDomain> = Vec::new();
    let mut seen_names: HashSet<&str> = HashSet::new();
    for var in scan.variables.iter().filter(|var| var.is_domain()) {
        let Some(name) = var.name.as_deref() else {
            continue;
        };
        let base = (format!("SERVICE_FQDN_{name}"), format!("SERVICE_URL_{name}"));
        let port_pair = var.port.map(|port| {
            (format!("SERVICE_FQDN_{name}_{port}"), format!("SERVICE_URL_{name}_{port}"), port)
        });

        let stored_fqdn = values.get(&base.0).cloned();
        let stored_url = values.get(&base.1).cloned();
        let stored =
            stored_fqdn.as_deref().map(split_host).or_else(|| stored_url.as_deref().map(split_url));
        let (host, path) = stored
            .unwrap_or_else(|| (host_for(name, ctx), var.path.clone().filter(|path| path != "/")));
        let scheme = stored_url
            .as_deref()
            .and_then(|url| url.split_once("://"))
            .map_or_else(|| "http".to_owned(), |(scheme, _)| scheme.to_owned());

        let port_pair =
            port_pair.iter().map(|(fqdn, url, port)| (fqdn.as_str(), url.as_str(), Some(*port)));
        for (fqdn_key, url_key, port) in
            std::iter::once((base.0.as_str(), base.1.as_str(), None)).chain(port_pair)
        {
            let with_port = port.map_or(String::new(), |port| format!(":{port}"));
            let path_text = path.as_deref().unwrap_or("");
            for (key, value) in [
                (fqdn_key, format!("{host}{path_text}{with_port}")),
                (url_key, format!("{scheme}://{host}{path_text}{with_port}")),
            ] {
                if !values.contains_key(key) {
                    generated.insert(key.to_owned());
                    touched.push(key.to_owned());
                    values.insert(key.to_owned(), value);
                }
            }
        }

        // One domain for a name. The service that declares the variable owns
        // it; a name that is only read in values goes to the service that
        // first reads it.
        if seen_names.insert(name)
            && !domains.iter().any(|domain| domain.host == host && domain.path == path)
        {
            let owner = scan
                .variables
                .iter()
                .find(|other| other.declared && other.name.as_deref() == Some(name))
                .unwrap_or(var);
            let port = var.port.or(scan.default_port).or_else(|| {
                scan.service_ports.get(&owner.service).and_then(|ports| ports.first().copied())
            });
            domains.push(MagicDomain {
                key: var.key.clone(),
                host,
                port,
                path,
                service_name: owner.service.clone(),
            });
        }
    }

    let mut seen_keys = HashSet::new();
    touched.retain(|key| seen_keys.insert(key.clone()));
    let env = touched
        .iter()
        .map(|key| MagicEnvRow {
            secret: parse_key(key).is_some_and(|(kind, ..)| kind.is_secret()),
            value: values.get(key).cloned().unwrap_or_default(),
            generated: generated.contains(key),
            key: key.clone(),
        })
        .collect();
    MagicResolution { env, domains }
}

/// Split a stored `SERVICE_FQDN_*` value into its host and path. The port is
/// dropped: it comes from the key that asks.
fn split_host(fqdn: &str) -> (String, Option<String>) {
    let end = fqdn.find(['/', ':']).unwrap_or(fqdn.len());
    let path = match fqdn.get(end..) {
        Some(path) if path.len() > 1 => Some(path.to_owned()),
        _ => None,
    };
    (fqdn[..end].to_owned(), path)
}

/// Split a stored `SERVICE_URL_*` value the same way, after its scheme.
fn split_url(url: &str) -> (String, Option<String>) {
    split_host(url.split_once("://").map_or(url, |(_, rest)| rest))
}

/// The host of a name: the name and the app name as one DNS label, on the
/// server's address at `sslip.io`.
fn host_for(name: &str, ctx: &MagicContext<'_>) -> String {
    let slug = |text: &str| -> String {
        text.chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_owned()
    };
    let name = slug(name);
    // A long name keeps its first characters and a digest of the whole, so
    // that two long names which start alike do not end up on one host.
    let name_part = if name.len() > LABEL_PART {
        let mut hasher = DefaultHasher::new();
        name.hash(&mut hasher);
        format!("{}-{:04x}", &name[..LABEL_PART - 5], hasher.finish() & 0xffff)
    } else {
        name
    };
    let app_part = slug(ctx.app_name);
    let app_part = app_part.get(..LABEL_PART).unwrap_or(&app_part).trim_end_matches('-').to_owned();
    let address = ctx.server_ip.replace(['.', ':'], "-");
    let address = if address.is_empty() { "127-0-0-1" } else { address.as_str() };
    match (name_part.is_empty(), app_part.is_empty()) {
        (false, false) => format!("{name_part}-{app_part}.{address}.sslip.io"),
        (false, true) => format!("{name_part}.{address}.sslip.io"),
        (true, false) => format!("{app_part}.{address}.sslip.io"),
        (true, true) => format!("{address}.sslip.io"),
    }
}

pub(crate) fn is_generated_host(name: &str, app_name: &str, host: &str) -> bool {
    let marked = host_for(name, &MagicContext { app_name, server_ip: " " });
    marked.split_once(' ').is_some_and(|(before, after)| {
        host.strip_prefix(before)
            .and_then(|rest| rest.strip_suffix(after))
            .is_some_and(|address| !address.is_empty() && !address.contains('.'))
    })
}

/// Make the value a variable asks for.
fn generate(kind: MagicKind) -> String {
    let random = |length: usize| -> String {
        let mut rng = rand::rng();
        (0..length)
            .map(|_| {
                let index = rng.random_range(0..ALPHANUMERIC.len());
                ALPHANUMERIC[index] as char
            })
            .collect()
    };
    let bytes = |length: usize| -> Vec<u8> {
        let mut bytes = vec![0u8; length];
        rand::rng().fill(&mut bytes[..]);
        bytes
    };
    match kind {
        MagicKind::Password { length, symbols } => {
            let mut rng = rand::rng();
            (0..length)
                .map(|_| {
                    if symbols && rng.random_range(0..3) == 0 {
                        let index = rng.random_range(0..SYMBOLS.len());
                        SYMBOLS[index] as char
                    } else {
                        let index = rng.random_range(0..ALPHANUMERIC.len());
                        ALPHANUMERIC[index] as char
                    }
                })
                .collect()
        }
        MagicKind::Random { length } => random(length),
        MagicKind::RealBase64 { bytes: count } => BASE64_STANDARD.encode(bytes(count)),
        MagicKind::Hex { chars } => {
            let mut hex = hex::encode(bytes(chars.div_ceil(2)));
            hex.truncate(chars);
            hex
        }
        MagicKind::User { lowercase } => {
            let user = random(16);
            if lowercase { user.to_ascii_lowercase() } else { user }
        }
        MagicKind::SupabaseJwt { .. } | MagicKind::Fqdn | MagicKind::Url => String::new(),
    }
}

/// The claims of a Supabase token.
#[derive(Serialize)]
struct SupabaseClaims<'a> {
    iss: &'a str,
    iat: i64,
    exp: i64,
    role: &'a str,
}

/// A Supabase token: HS256, issued by `supabase`, carrying the role, and
/// running out a hundred years from now.
fn supabase_jwt(secret: &str, role: SupabaseRole) -> Option<String> {
    let now = OffsetDateTime::now_utc();
    let iat = now.unix_timestamp();
    let exp = now
        .replace_year(now.year() + 100)
        .map_or(iat + 100 * 365 * 86_400, |then| then.unix_timestamp());
    let claims = SupabaseClaims { iss: "supabase", iat, exp, role: role.claim() };
    jsonwebtoken::encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A file naming each form the catalog uses, bare, valued and by reference.
    const FILE: &str = "services:\n  db:\n    image: postgres:16-alpine\n    environment:\n      - SERVICE_PASSWORD_DB\n      - SERVICE_USER_DB\n      - SERVICE_PASSWORD_64_API_KEY\n      - SERVICE_BASE64_TOKEN\n      - SERVICE_REALBASE64_64_SECRET\n      - SERVICE_HEX_64_HASH\n      - DATABASE_URL=postgres://$SERVICE_USER_DB:$SERVICE_PASSWORD_DB@db/app\n  web:\n    image: busybox\n    build:\n      args:\n        - SERVICE_PASSWORDWITHSYMBOLS_APP\n    environment:\n      - SERVICE_URL_MY_APP_3000=/v1\n      - SERVICE_FQDN_MY_APP_3000\n";

    fn by_key<'a>(scan: &'a MagicScan, key: &str) -> &'a MagicVariable {
        let found = scan.variables.iter().find(|v| v.key == key);
        assert!(found.is_some(), "no variable {key}");
        found.expect("the assertion above guarantees the variable")
    }

    #[test]
    fn magic_scan_reads_every_form() {
        let scan = scan_compose(FILE).unwrap();
        assert_eq!(
            by_key(&scan, "SERVICE_PASSWORD_DB").kind,
            MagicKind::Password { length: 16, symbols: false }
        );
        assert_eq!(
            by_key(&scan, "SERVICE_PASSWORD_64_API_KEY").kind,
            MagicKind::Password { length: 64, symbols: false }
        );
        assert_eq!(by_key(&scan, "SERVICE_USER_DB").kind, MagicKind::User { lowercase: false });
        assert_eq!(by_key(&scan, "SERVICE_BASE64_TOKEN").kind, MagicKind::Random { length: 32 });
        assert_eq!(
            by_key(&scan, "SERVICE_REALBASE64_64_SECRET").kind,
            MagicKind::RealBase64 { bytes: 64 }
        );
        assert_eq!(by_key(&scan, "SERVICE_HEX_64_HASH").kind, MagicKind::Hex { chars: 64 });
        let symbols = by_key(&scan, "SERVICE_PASSWORDWITHSYMBOLS_APP");
        assert_eq!(symbols.kind, MagicKind::Password { length: 16, symbols: true });
        assert_eq!(symbols.service, "web");
        let url = by_key(&scan, "SERVICE_URL_MY_APP_3000");
        assert_eq!(url.kind, MagicKind::Url);
        assert_eq!(url.name.as_deref(), Some("MY_APP"));
        assert_eq!(url.port, Some(3000));
        assert_eq!(url.path.as_deref(), Some("/v1"));
        assert!(url.declared);
        assert_eq!(by_key(&scan, "SERVICE_PASSWORD_DB").service, "db");
    }

    #[test]
    fn magic_resolve_generates_once_and_keeps_what_is_stored() {
        let scan = scan_compose(FILE).unwrap();
        let ctx = MagicContext { app_name: "myapp", server_ip: "192.0.2.10" };
        let mut existing: HashMap<String, String> = HashMap::new();
        existing.insert("SERVICE_PASSWORD_DB".to_owned(), "kept-password".to_owned());
        let first = resolve(&scan, &ctx, &existing);
        let kept = first.env.iter().find(|r| r.key == "SERVICE_PASSWORD_DB").unwrap();
        assert_eq!(kept.value, "kept-password");
        assert!(!kept.generated);
        assert!(kept.secret);
        let api_key = first.env.iter().find(|r| r.key == "SERVICE_PASSWORD_64_API_KEY").unwrap();
        assert_eq!(api_key.value.len(), 64);
        assert!(api_key.value.bytes().all(|b| b.is_ascii_alphanumeric()));
        let secret = first.env.iter().find(|r| r.key == "SERVICE_REALBASE64_64_SECRET").unwrap();
        assert_eq!(BASE64_STANDARD.decode(&secret.value).unwrap().len(), 64);
        let hash = first.env.iter().find(|r| r.key == "SERVICE_HEX_64_HASH").unwrap();
        assert_eq!(hash.value.len(), 64);
        assert!(hash.value.bytes().all(|b| b.is_ascii_hexdigit()));
        // A second resolve over the first one's rows generates nothing new.
        let stored: HashMap<String, String> =
            first.env.iter().map(|r| (r.key.clone(), r.value.clone())).collect();
        let second = resolve(&scan, &ctx, &stored);
        assert!(second.env.iter().all(|r| !r.generated));
        // Every credential the first resolve made is kept as it was. (The
        // host/URL rows are re-derived from their stored base pair, so
        // only the keys both resolves answer are compared.)
        for row in &second.env {
            let before = first.env.iter().find(|r| r.key == row.key).unwrap();
            assert_eq!(before.value, row.value, "{}", row.key);
        }
        // One domain for the name, on the port its key spells, with its path.
        assert_eq!(first.domains.len(), 1);
        let domain = &first.domains[0];
        assert_eq!(domain.port, Some(3000));
        assert_eq!(domain.path.as_deref(), Some("/v1"));
        assert_eq!(domain.service_name, "web");
        assert!(domain.host.contains("192-0-2-10.sslip.io"));
        let url = first.env.iter().find(|r| r.key == "SERVICE_URL_MY_APP_3000").unwrap();
        assert!(url.value.starts_with("http://"));
        assert!(!url.secret);
    }

    #[test]
    fn magic_uptime_kuma_shape_gets_a_domain_on_its_port() {
        let file = "services:\n  uptime-kuma:\n    image: louislam/uptime-kuma:2\n    environment:\n      - SERVICE_FQDN_UPTIMEKUMA_3001\n    volumes:\n      - uptime-kuma-data:/app/data\n";
        let scan = scan_compose(file).unwrap();
        let var = by_key(&scan, "SERVICE_FQDN_UPTIMEKUMA_3001");
        assert_eq!(var.kind, MagicKind::Fqdn);
        assert_eq!(var.port, Some(3001));
        let ctx = MagicContext { app_name: "kuma", server_ip: "192.0.2.10" };
        let resolved = resolve(&scan, &ctx, &HashMap::new());
        assert_eq!(resolved.domains.len(), 1);
        assert_eq!(resolved.domains[0].port, Some(3001));
        assert_eq!(resolved.domains[0].service_name, "uptime-kuma");
    }
}
