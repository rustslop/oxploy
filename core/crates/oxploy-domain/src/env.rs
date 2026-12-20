//! Environment variable types and the scoped resolver.
//!
//! Provides types for representing environment variable values (plain, secret,
//! reference) and a resolver that substitutes variable references in strings.
//!
//! ## Five scopes
//!
//! A bare name takes the value of the scope that comes first here:
//!
//! 1. **Service** scope — the variables of the application (highest priority)
//! 2. **Environment** scope — per-environment overrides
//! 3. **Project** scope — shared across the environments of a project
//! 4. **Server** scope — the variables of the server the application deploys
//!    on (ENV-004)
//! 5. **Team** scope — the variables of the team, the organization the project
//!    belongs to (lowest priority, ENV-004)
//!
//! ## Reference syntax
//!
//! - `${{project.VAR}}` — resolve from project-level variables
//! - `${{environment.VAR}}` — resolve from environment-level variables
//! - `${{server.VAR}}` — resolve from the variables of the server
//! - `${{team.VAR}}` — resolve from the variables of the team
//! - `${{VAR}}` — the first scope of the five that has the name
//! - `${{vault.provider/name}}` — a secret of a vault provider (P15.S05,
//!   SEC-006): see [`VaultReference`]
//! - `[[VAR]]` — an instance variable, put in before anything else is read
//!   (P15.S06, ENV-011): see [`interpolate_instance`]. A name that is not one
//!   is an error, never an empty value.
//!
//! Legacy `$VAR` and `${VAR}` patterns are also supported (resolved from the
//! merged flat scope).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use crate::error::DomainError;

// ---------------------------------------------------------------------------
// EnvValue
// ---------------------------------------------------------------------------

/// Represents the kind of an environment variable value.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum EnvValue {
    /// A plain-text value.
    Plain {
        /// The literal value.
        value: String,
    },
    /// A value stored as a secret (to be looked up from a vault).
    Secret {
        /// The secret reference / key.
        key: String,
    },
    /// A reference to another environment variable.
    Reference {
        /// The name of the referenced variable.
        name: String,
    },
}

impl EnvValue {
    /// Create a new plain environment value.
    #[must_use]
    pub const fn plain(value: String) -> Self {
        Self::Plain { value }
    }

    /// Create a new secret environment value.
    #[must_use]
    pub const fn secret(key: String) -> Self {
        Self::Secret { key }
    }

    /// Create a new reference environment value.
    #[must_use]
    pub const fn reference(name: String) -> Self {
        Self::Reference { name }
    }
}

// ---------------------------------------------------------------------------
// EnvPair
// ---------------------------------------------------------------------------

/// A single environment variable key-value pair with optional metadata.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EnvPair {
    /// Variable name.
    pub name: String,
    /// Variable value (may contain references).
    pub value: String,
}

// ---------------------------------------------------------------------------
// EnvScopes
// ---------------------------------------------------------------------------

/// The variable scopes for environment resolution.
///
/// Variables at lower priority scopes are overridden by higher priority scopes
/// when performing bare `${{VAR}}` lookups: service, environment, project,
/// server, team.
#[derive(Debug, Clone, Default)]
pub struct EnvScopes {
    /// Project-level variables, over the server and the team.
    pub project: HashMap<String, String>,
    /// Environment-level variables, over the project.
    pub environment: HashMap<String, String>,
    /// Service-level variables (highest priority).
    pub service: HashMap<String, String>,
    /// The variables of the server the application deploys on, over the team.
    pub server: HashMap<String, String>,
    /// The variables of the team, the organization of the project (lowest
    /// priority).
    pub team: HashMap<String, String>,
    /// The values of the secrets that references name, by [`VaultReference::key`]
    /// (P15.S05). A deploy reads them from the vault providers first and hands
    /// them here; the resolver looks no secret up itself.
    pub vault: HashMap<String, String>,
}

impl EnvScopes {
    /// Create an empty scope set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Create scopes from three individual maps.
    #[must_use]
    pub fn from_maps(
        project: HashMap<String, String>,
        environment: HashMap<String, String>,
        service: HashMap<String, String>,
    ) -> Self {
        Self { project, environment, service, ..Self::default() }
    }

    /// The same scopes with the variables of the server the application
    /// deploys on and of its team (ENV-004).
    #[must_use]
    pub fn with_shared(
        mut self,
        server: HashMap<String, String>,
        team: HashMap<String, String>,
    ) -> Self {
        self.server = server;
        self.team = team;
        self
    }

    /// The same scopes with the secrets that references name, as a deploy read
    /// them (P15.S05).
    #[must_use]
    pub fn with_vault(mut self, vault: HashMap<String, String>) -> Self {
        self.vault = vault;
        self
    }

    /// Build a flat merged map (team → server → project → environment →
    /// service override).
    #[must_use]
    pub fn merged(&self) -> HashMap<String, String> {
        let mut out = self.team.clone();
        for (k, v) in &self.server {
            out.insert(k.clone(), v.clone());
        }
        for (k, v) in &self.project {
            out.insert(k.clone(), v.clone());
        }
        for (k, v) in &self.environment {
            out.insert(k.clone(), v.clone());
        }
        for (k, v) in &self.service {
            out.insert(k.clone(), v.clone());
        }
        out
    }

    /// Look up a variable by scope prefix.
    fn scoped_lookup(&self, scope: &str, name: &str) -> Option<String> {
        match scope {
            "project" => self.project.get(name).cloned(),
            "environment" => self.environment.get(name).cloned(),
            "server" => self.server.get(name).cloned(),
            "team" => self.team.get(name).cloned(),
            _ => None,
        }
    }

    /// Look up a variable with fallback: service → environment → project →
    /// server → team.
    fn fallback_lookup(&self, name: &str) -> Option<String> {
        if let Some(v) = self.service.get(name) {
            return Some(v.clone());
        }
        if let Some(v) = self.environment.get(name) {
            return Some(v.clone());
        }
        if let Some(v) = self.project.get(name) {
            return Some(v.clone());
        }
        if let Some(v) = self.server.get(name) {
            return Some(v.clone());
        }
        self.team.get(name).cloned()
    }
}

// ---------------------------------------------------------------------------
// VaultReference
// ---------------------------------------------------------------------------

/// One reference to a secret of a vault provider, as `${{vault.provider/name}}`
/// names it (P15.S05, SEC-006).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultReference {
    /// The vault provider, by its id or by its name.
    pub provider: String,
    /// The secret in it, as the reference writes it.
    pub name: String,
}

impl VaultReference {
    /// What a table of values knows the secret by: the reference as it is
    /// written, without `vault.`.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}/{}", self.provider, self.name)
    }

    /// The secret as its manager reads it, which is a name of
    /// `GET /vault-providers/{id}/secrets`. Where one secret holds several
    /// values that name ends in `:field`, and a reference may write that `:`
    /// as `#`.
    #[must_use]
    pub fn secret_name(&self) -> Cow<'_, str> {
        let split_at = |separator: char| {
            self.name
                .rsplit_once(separator)
                .filter(|(path, field)| !path.is_empty() && !field.is_empty())
        };
        if split_at(':').is_some() {
            return Cow::Borrowed(&self.name);
        }
        match split_at('#') {
            Some((path, field)) => Cow::Owned(format!("{path}:{field}")),
            None => Cow::Borrowed(&self.name),
        }
    }
}

/// The text between `${{vault.` and `}}`.
#[allow(clippy::expect_used)]
static VAULT_REFERENCE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$\{\{vault\.([^}]*)\}\}").expect("the vault reference regex is a valid constant")
});

/// The reference in the text between `${{vault.` and `}}`.
fn parse_vault_reference(text: &str) -> Result<VaultReference, DomainError> {
    let invalid = || DomainError::InvalidVaultReference { reference: format!("${{vault.{text}}}") };
    let (provider, name) = text.split_once('/').ok_or_else(invalid)?;
    if provider.is_empty() || name.is_empty() {
        return Err(invalid());
    }
    Ok(VaultReference { provider: provider.to_owned(), name: name.to_owned() })
}

/// The references to a secret of a vault provider in `text`, each once, in the
/// order they come (P15.S05).
///
/// # Errors
///
/// [`DomainError::InvalidVaultReference`] for a reference that is not shaped
/// as `${{vault.provider/name}}`.
pub fn vault_references_in(text: &str) -> Result<Vec<VaultReference>, DomainError> {
    let mut references = Vec::new();
    for cap in VAULT_REFERENCE_RE.captures_iter(text) {
        let reference = parse_vault_reference(cap.get(1).map_or("", |m| m.as_str()))?;
        if !references.contains(&reference) {
            references.push(reference);
        }
    }
    Ok(references)
}

/// `text` with every reference to a secret of a vault provider replaced by its
/// value from `values`, which a caller keeps by [`VaultReference::key`].
///
/// Every other character stays as written: `$VAR`, `${VAR}`, `$$` and
/// `${{scope.NAME}}` are left to what reads the text later. This is for an
/// environment that was resolved before it was recorded, as a rollback
/// snapshot's was, and for the `.env` text of a compose, which Docker reads.
///
/// # Errors
///
/// [`DomainError::InvalidVaultReference`] for a malformed reference, and
/// [`DomainError::VaultSecretUnresolved`] for one that `values` does not have.
pub fn resolve_vault_only<S: std::hash::BuildHasher>(
    text: &str,
    values: &HashMap<String, String, S>,
) -> Result<String, DomainError> {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for cap in VAULT_REFERENCE_RE.captures_iter(text) {
        let Some(whole) = cap.get(0) else { continue };
        out.push_str(&text[at..whole.start()]);
        let reference = parse_vault_reference(cap.get(1).map_or("", |m| m.as_str()))?;
        let value = values
            .get(&reference.key())
            .ok_or_else(|| DomainError::VaultSecretUnresolved { reference: reference.key() })?;
        out.push_str(value);
        at = whole.end();
    }
    out.push_str(&text[at..]);
    Ok(out)
}

// ---------------------------------------------------------------------------
// Instance variables (P15.S06, ENV-011)
// ---------------------------------------------------------------------------

/// A reference to an instance variable: `[[`, a variable name and `]]`.
#[allow(clippy::expect_used)]
static INSTANCE_REFERENCE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[\[([A-Za-z_][A-Za-z0-9_.-]*)\]\]")
        .expect("the instance reference regex is a valid constant")
});

/// The instance variables that `text` refers to as `[[NAME]]`: their names,
/// each once, in the order they come. Brackets around anything else, such as
/// `[[1, 2]]`, are no reference.
#[must_use]
pub fn instance_references_in(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in INSTANCE_REFERENCE_RE.captures_iter(text).map(|cap| cap[1].to_owned()) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// `text` with every `[[NAME]]` replaced by the value of that instance
/// variable, and every other character as it was written (P15.S06).
///
/// A value is put in as it is: nothing in it is read as a reference here.
/// Where what reads the text later would, as [`EnvResolver`] does a `$`, the
/// caller escapes that character in the values it hands on.
///
/// # Errors
///
/// [`DomainError::UnknownInstanceVariable`] for a name that `variables` does
/// not have, and [`DomainError::EmptyInstanceVariable`] for one whose value is
/// empty: a deployment never gets an empty value in place of a reference.
pub fn interpolate_instance<S: std::hash::BuildHasher>(
    text: &str,
    variables: &HashMap<String, String, S>,
) -> Result<String, DomainError> {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for cap in INSTANCE_REFERENCE_RE.captures_iter(text) {
        let Some(whole) = cap.get(0) else { continue };
        let name = cap.get(1).map_or("", |m| m.as_str());
        let value = variables
            .get(name)
            .ok_or_else(|| DomainError::UnknownInstanceVariable { name: name.to_owned() })?;
        if value.is_empty() {
            return Err(DomainError::EmptyInstanceVariable { name: name.to_owned() });
        }
        out.push_str(&text[at..whole.start()]);
        out.push_str(value);
        at = whole.end();
    }
    out.push_str(&text[at..]);
    Ok(out)
}

// ---------------------------------------------------------------------------
// EnvResolver
// ---------------------------------------------------------------------------

/// Compiled regex patterns used by the resolver.
#[derive(Debug)]
struct ResolverPatterns {
    /// Matches `${{scope.VAR}}` or `${{VAR}}`.
    scoped: Regex,
    /// Matches `$VAR` or `${VAR}` (legacy).
    legacy: Regex,
}

/// Apply collected replacements to a string, applying in reverse order
/// to preserve offsets. The `lookup` closure resolves a variable name
/// to its value (or returns an error).
fn apply_replacements(
    input: &str,
    replacements: &[(usize, usize, String, String)],
    mut lookup: impl FnMut(&str) -> Result<String, DomainError>,
) -> Result<String, DomainError> {
    let mut result = input.to_owned();
    // Apply in reverse order so earlier offsets stay valid
    for (start, end, _, name) in replacements.iter().rev() {
        let value = lookup(name)?;
        result.replace_range(*start..*end, &value.replace("$$", "\x00"));
    }
    Ok(result)
}

/// What a replacement asks for, as [`apply_replacements`] hands it on: a
/// reference to a secret starts with this, and the rest is its
/// [`VaultReference::key`].
const VAULT_LOOKUP: &str = "vault:";

/// Resolves environment variable references in strings.
///
/// Supports the following substitution patterns:
///
/// - `${{project.VAR}}` — resolve from project scope
/// - `${{environment.VAR}}` — resolve from environment scope
/// - `${{server.VAR}}` — resolve from the variables of the server
/// - `${{team.VAR}}` — resolve from the variables of the team
/// - `${{VAR}}` — the first of service, environment, project, server and team
///   that has the name
/// - `${{vault.provider/name}}` — a secret of a vault provider, from the `vault`
///   map of the scopes (P15.S05)
/// - `$VAR` / `${VAR}` — legacy pattern, resolved from merged flat scope
/// - `$$` — escaped literal `$` (produces a single `$`)
#[derive(Debug)]
pub struct EnvResolver<'a> {
    vars: std::borrow::Cow<'a, HashMap<String, String>>,
    /// Optional three-level scopes for `${{...}}` resolution.
    scopes: Option<EnvScopes>,
    patterns: ResolverPatterns,
}

impl<'a> EnvResolver<'a> {
    /// Create a new resolver with a flat environment variable map.
    ///
    /// Uses legacy `$VAR` / `${VAR}` syntax only.
    #[must_use]
    #[allow(clippy::expect_used)]
    pub fn new(vars: &'a HashMap<String, String>) -> Self {
        let scoped = Regex::new(
            r"\$\{\{([a-z]+)\.([A-Za-z_][A-Za-z0-9_]*)\}\}|\$\{\{([A-Za-z_][A-Za-z0-9_]*)\}\}",
        )
        .expect("scoped env regex is a valid constant");
        let legacy = Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}|\$([A-Za-z_][A-Za-z0-9_]*)")
            .expect("legacy env regex is a valid constant");

        Self {
            vars: std::borrow::Cow::Borrowed(vars),
            scopes: None,
            patterns: ResolverPatterns { scoped, legacy },
        }
    }

    /// Create a new resolver with every scope.
    ///
    /// Supports `${{project.VAR}}`, `${{environment.VAR}}`, `${{server.VAR}}`,
    /// `${{team.VAR}}`, `${{VAR}}`, plus legacy `$VAR` / `${VAR}` resolved from
    /// the merged scope.
    #[must_use]
    #[allow(clippy::similar_names, clippy::expect_used)]
    pub fn with_scopes(scopes: EnvScopes) -> Self {
        let scoped = Regex::new(
            r"\$\{\{([a-z]+)\.([A-Za-z_][A-Za-z0-9_]*)\}\}|\$\{\{([A-Za-z_][A-Za-z0-9_]*)\}\}",
        )
        .expect("scoped env regex is a valid constant");
        let legacy = Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}|\$([A-Za-z_][A-Za-z0-9_]*)")
            .expect("legacy env regex is a valid constant");

        let vars = scopes.merged();

        Self {
            vars: std::borrow::Cow::Owned(vars),
            scopes: Some(scopes),
            patterns: ResolverPatterns { scoped, legacy },
        }
    }

    /// Resolve all variable references in the input string.
    ///
    /// A reference to a secret of a vault provider takes its value from the
    /// `vault` map of the scopes (P15.S05). Once put in, a secret is data, not
    /// a template: no `$`, `${{…}}` or other reference in it is read.
    ///
    /// # Errors
    ///
    /// - [`DomainError::EnvResolution`] if a referenced variable is not found.
    /// - [`DomainError::CircularEnvReference`] if a cycle is detected.
    /// - [`DomainError::InvalidVaultReference`] for a malformed reference to a
    ///   secret, and [`DomainError::VaultSecretUnresolved`] for one that the
    ///   `vault` map does not have.
    pub fn resolve(&self, input: &str) -> Result<String, DomainError> {
        self.resolve_with(input, &mut |reference: &VaultReference| {
            self.scopes
                .as_ref()
                .and_then(|scopes| scopes.vault.get(&reference.key()))
                .map(|value| value.replace('$', "\x00"))
                .ok_or_else(|| DomainError::VaultSecretUnresolved { reference: reference.key() })
        })
    }

    /// The references to a secret of a vault provider that resolving `input`
    /// reads, each once (P15.S05): also those that come through a chain, as
    /// `A=${{vault.…}}` read through `${{team.A}}`. A deploy asks this first,
    /// then reads the secrets, then resolves.
    ///
    /// # Errors
    ///
    /// What [`Self::resolve`] returns, except for a secret that was not read:
    /// one that is missing here is nothing found.
    pub fn vault_references(&self, input: &str) -> Result<Vec<VaultReference>, DomainError> {
        let mut wanted: Vec<VaultReference> = Vec::new();
        self.resolve_with(input, &mut |reference| {
            if !wanted.contains(reference) {
                wanted.push(reference.clone());
            }
            Ok(String::new())
        })?;
        Ok(wanted)
    }

    /// [`Self::resolve`] with every reference to a secret answered by `vault`.
    fn resolve_with(
        &self,
        input: &str,
        vault: &mut dyn FnMut(&VaultReference) -> Result<String, DomainError>,
    ) -> Result<String, DomainError> {
        let input = input.replace("$$", "\x00");
        let mut result = input;
        let mut max_iterations = 20;
        let mut global_seen: HashSet<String> = HashSet::new();

        loop {
            if max_iterations == 0 {
                break;
            }
            max_iterations -= 1;

            // Collect all scoped replacements: (start, end, replacement, lookup_key)
            let mut replacements: Vec<(usize, usize, String, String)> = Vec::new();

            for cap in VAULT_REFERENCE_RE.captures_iter(&result) {
                let Some(whole) = cap.get(0) else { continue };
                let reference = parse_vault_reference(cap.get(1).map_or("", |m| m.as_str()))?;
                let lookup_key = format!("{VAULT_LOOKUP}{}", reference.key());
                if global_seen.contains(&lookup_key) {
                    return Err(DomainError::CircularEnvReference {
                        name: format!("vault.{}", reference.key()),
                    });
                }
                replacements.push((whole.start(), whole.end(), lookup_key.clone(), lookup_key));
            }

            for cap in self.patterns.scoped.captures_iter(&result) {
                let full = match cap.get(0) {
                    Some(m) => (m.start(), m.end()),
                    None => continue,
                };
                if let (Some(scope), Some(name)) = (cap.get(1), cap.get(2)) {
                    let lookup_key = format!("scoped:{}:{}", scope.as_str(), name.as_str());
                    if global_seen.contains(&lookup_key) {
                        return Err(DomainError::CircularEnvReference {
                            name: format!("{}.{}", scope.as_str(), name.as_str()),
                        });
                    }
                    replacements.push((
                        full.0,
                        full.1,
                        lookup_key,
                        format!("{}.{}", scope.as_str(), name.as_str()),
                    ));
                } else if let Some(name) = cap.get(3) {
                    let var = name.as_str();
                    let lookup_key = format!("fallback:{var}");
                    if global_seen.contains(&lookup_key) {
                        return Err(DomainError::CircularEnvReference { name: var.to_owned() });
                    }
                    replacements.push((full.0, full.1, lookup_key, var.to_owned()));
                }
            }

            if !replacements.is_empty() {
                // Mark all as seen
                for (_, _, key, _) in &replacements {
                    global_seen.insert(key.clone());
                }
                result = apply_replacements(&result, &replacements, |name| {
                    name.strip_prefix(VAULT_LOOKUP).map_or_else(
                        || {
                            self.resolve_name(name)
                                .ok_or_else(|| DomainError::EnvResolution { name: name.to_owned() })
                        },
                        |key| parse_vault_reference(key).and_then(|reference| vault(&reference)),
                    )
                })?;
                continue;
            }

            // Legacy $VAR / ${VAR}
            let mut legacy_replacements: Vec<(usize, usize, String, String)> = Vec::new();

            for cap in self.patterns.legacy.captures_iter(&result) {
                let full = match cap.get(0) {
                    Some(m) => (m.start(), m.end()),
                    None => continue,
                };
                let var_name = cap
                    .get(1)
                    .or_else(|| cap.get(2))
                    .map_or_else(String::new, |m| m.as_str().to_owned());
                let lookup_key = format!("legacy:{var_name}");
                if global_seen.contains(&lookup_key) {
                    return Err(DomainError::CircularEnvReference { name: var_name });
                }
                legacy_replacements.push((full.0, full.1, lookup_key, var_name));
            }

            if legacy_replacements.is_empty() {
                break;
            }

            for (_, _, key, _) in &legacy_replacements {
                global_seen.insert(key.clone());
            }
            result = apply_replacements(&result, &legacy_replacements, |name| {
                self.resolve_name(name)
                    .ok_or_else(|| DomainError::EnvResolution { name: name.to_owned() })
            })?;
        }

        Ok(result.replace('\x00', "$"))
    }

    /// Internal: resolve a name from scopes or flat map.
    fn resolve_name(&self, name: &str) -> Option<String> {
        if let Some(dot_pos) = name.find('.') {
            let scope = &name[..dot_pos];
            let var = &name[dot_pos + 1..];
            self.scopes.as_ref()?.scoped_lookup(scope, var)
        } else if let Some(scopes) = &self.scopes {
            scopes.fallback_lookup(name)
        } else {
            self.vars.get(name).cloned()
        }
    }

    /// Resolve all values in a map, returning a new map with resolved values.
    ///
    /// # Errors
    ///
    /// Returns the first resolution error encountered.
    pub fn resolve_map(
        &self,
        map: &HashMap<String, String>,
    ) -> Result<HashMap<String, String>, DomainError> {
        let mut resolved = HashMap::with_capacity(map.len());
        for (key, value) in map {
            resolved.insert(key.clone(), self.resolve(value)?);
        }
        Ok(resolved)
    }

    /// Parse a key=value string into an environment variable.
    ///
    /// Accepts formats:
    /// - `KEY=value`
    /// - `KEY="quoted value"`
    /// - `KEY='single quoted value'`
    ///
    /// Returns `None` for empty lines, comments, or malformed input.
    #[must_use]
    pub fn parse_env_line(line: &str) -> Option<(String, String)> {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return None;
        }

        let (key, value) = line.split_once('=')?;
        let key = key.trim().to_owned();
        if key.is_empty() {
            return None;
        }

        let value = value.trim();
        let value = if matches!(
            (value.chars().next(), value.chars().next_back()),
            (Some('"'), Some('"')) | (Some('\''), Some('\''))
        ) {
            value[1..value.len() - 1].to_owned()
        } else {
            value.to_owned()
        };

        Some((key, value))
    }
}

/// A value that cannot be stored as environment variables.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct EnvFormatError(pub String);

/// Normalize user input into the one stored format: `KEY=VALUE` lines.
///
/// Accepts an object, a `.env` string, an array of `{name, value}` objects or
/// an array of `KEY=VALUE` strings, or null for "no variables".
///
/// # Errors
///
/// Returns an error for any other shape, a bad name or a multi-line value.
pub fn normalize_env_input(value: &serde_json::Value) -> Result<String, EnvFormatError> {
    use serde_json::Value;
    let lines = match value {
        Value::Null => Vec::new(),
        Value::String(text) => return normalize_env_text(text),
        Value::Object(map) => {
            map.iter().map(|(name, val)| env_line(name, val)).collect::<Result<Vec<_>, _>>()?
        }
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(line) => normalize_env_text(line),
                Value::Object(row) => {
                    match (row.get("name").and_then(Value::as_str), row.get("value")) {
                        (Some(name), Some(val)) => env_line(name, val),
                        _ => Err(EnvFormatError(
                            "each array item needs both `name` and `value`".to_owned(),
                        )),
                    }
                }
                other => Err(EnvFormatError(format!("unsupported array item: {other}"))),
            })
            .collect::<Result<Vec<_>, _>>()?,
        other => {
            return Err(EnvFormatError(format!(
                "expected an object, a .env string or an array, got {other}"
            )));
        }
    };
    Ok(lines.join("\n"))
}

/// Check `.env` text line by line, keeping comments and blank lines.
fn normalize_env_text(text: &str) -> Result<String, EnvFormatError> {
    let mut lines = Vec::new();
    for raw in text.replace("\r\n", "\n").trim_end_matches('\n').lines() {
        let line = raw.trim_end();
        let bare = line.trim_start();
        if bare.is_empty() || bare.starts_with('#') {
            lines.push(line.to_owned());
            continue;
        }
        let bare = bare.strip_prefix("export ").map_or(bare, str::trim_start);
        match bare.split_once('=') {
            Some((name, _)) if is_valid_env_name(name.trim()) => lines.push(bare.to_owned()),
            _ => return Err(EnvFormatError(format!("not a KEY=VALUE line: {line}"))),
        }
    }
    Ok(lines.join("\n"))
}

/// Format one variable, quoting a value the line parser would otherwise change.
fn env_line(name: &str, value: &serde_json::Value) -> Result<String, EnvFormatError> {
    use serde_json::Value;
    if !is_valid_env_name(name) {
        return Err(EnvFormatError(format!("invalid variable name: {name:?}")));
    }
    let text = match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        other => {
            return Err(EnvFormatError(format!("{name} must be a plain value, got {other}")));
        }
    };
    if text.contains('\n') || text.contains('\r') {
        return Err(EnvFormatError(format!("{name}: multi-line values are not supported yet")));
    }
    let edge_quotes = text.len() >= 2
        && ((text.starts_with('"') && text.ends_with('"'))
            || (text.starts_with('\'') && text.ends_with('\'')));
    if text != text.trim() || edge_quotes {
        return Ok(format!("{name}=\"{text}\""));
    }
    Ok(format!("{name}={text}"))
}

/// Whether `name` can be a variable name: a letter or `_`, then letters,
/// digits, `_`, `.` and `-`.
#[must_use]
pub fn is_valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Read a stored env column into pairs, including older JSON-shaped rows.
///
/// A JSON object holds a value with line breaks as it is, which a `KEY=VALUE`
/// line cannot (P15.S02).
#[must_use]
pub fn parse_stored_env(stored: &str) -> Vec<(String, String)> {
    let trimmed = stored.trim();
    if trimmed.starts_with(['{', '[', '"'])
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed)
    {
        return json_pairs(&value);
    }
    // Text that reads as `.env` throughout is read whole, a value with line
    // breaks included. Any other text is read line by line, as it always was.
    if let Ok(vars) = parse_env_text(stored) {
        return vars.into_iter().map(|var| (var.key, var.value)).collect();
    }
    stored.lines().filter_map(EnvResolver::parse_env_line).collect()
}

/// The variables of a JSON-shaped env column: an object, a `.env` string, or an
/// array of `KEY=VALUE` strings or of `{name, value}` objects. A name that is
/// not a variable name, and a value that is not a scalar, are left out.
fn json_pairs(value: &serde_json::Value) -> Vec<(String, String)> {
    use serde_json::Value;
    let scalar = |value: &Value| match value {
        Value::Null => Some(String::new()),
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    };
    match value {
        Value::Object(map) => map
            .iter()
            .filter(|(name, _)| is_valid_env_name(name))
            .filter_map(|(name, value)| scalar(value).map(|value| (name.clone(), value)))
            .collect(),
        Value::String(text) => text.lines().filter_map(EnvResolver::parse_env_line).collect(),
        Value::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(line) => EnvResolver::parse_env_line(line),
                Value::Object(row) => {
                    let name = row.get("name")?.as_str()?;
                    if !is_valid_env_name(name) {
                        return None;
                    }
                    Some((name.to_owned(), scalar(row.get("value")?)?))
                }
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// `.env` text of per-variable records (P15.S02)
// ---------------------------------------------------------------------------

/// One variable of a pasted or exported `.env` text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvTextVar {
    /// Variable name.
    pub key: String,
    /// The value as a container receives it.
    pub value: String,
    /// The text held the value in single quotes, so nothing in it is to be
    /// interpolated.
    pub is_literal: bool,
}

/// Read `.env` text into variables, to store one record per variable.
///
/// Accepts what [`normalize_env_text`] accepts, and also a value in double
/// quotes that runs over several lines (a key or a certificate), and a value in
/// single quotes. Inside double quotes, `\n`, `\r`, `\t`, `\"`, `\\` and
/// `\$` are escapes and anything else stands for itself; inside single quotes
/// every character stands for itself. A quote that never closes, text after a
/// closing quote and a line that is not `KEY=VALUE` are errors.
///
/// # Errors
///
/// Returns an error naming the line for text that does not fit these rules.
pub fn parse_env_text(text: &str) -> Result<Vec<EnvTextVar>, EnvFormatError> {
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let mut vars = Vec::new();
    let mut position = 0;
    while let Some(raw) = lines.get(position) {
        position += 1;
        let Some((var, tail)) = read_variable(raw, &lines, &mut position)? else {
            continue;
        };
        let after = tail.trim_start();
        if !after.is_empty() && !after.starts_with('#') {
            return Err(EnvFormatError(format!(
                "{}: text after the closing quote: {after}",
                var.key
            )));
        }
        vars.push(var);
    }
    Ok(vars)
}

/// The variable the line `raw` starts, with what comes after its value on its
/// last line. A blank line or a comment is `None`. A quoted value may run on
/// over the lines after the first, and `position` then moves past them all.
///
/// # Errors
///
/// Returns an error for a line that is not `KEY=VALUE`, for a name that is not
/// a variable name, and for a quote that never closes.
fn read_variable(
    raw: &str,
    lines: &[&str],
    position: &mut usize,
) -> Result<Option<(EnvTextVar, String)>, EnvFormatError> {
    let bare = raw.trim_start();
    if bare.is_empty() || bare.starts_with('#') {
        return Ok(None);
    }
    let bare = bare.strip_prefix("export ").map_or(bare, str::trim_start);
    let Some((name, rest)) = bare.split_once('=') else {
        return Err(EnvFormatError(format!("not a KEY=VALUE line: {raw}")));
    };
    let name = name.trim();
    if !is_valid_env_name(name) {
        return Err(EnvFormatError(format!("invalid variable name: {name:?}")));
    }
    let rest = rest.trim_start();
    let (value, is_literal, tail) = match rest.chars().next() {
        Some('"') => {
            let (quoted, tail) = take_quoted(lines, position, &rest[1..], '"', true)?;
            (unescape(&quoted), false, tail)
        }
        Some('\'') => {
            let (quoted, tail) = take_quoted(lines, position, &rest[1..], '\'', false)?;
            (quoted, true, tail)
        }
        _ => (rest.trim_end().to_owned(), false, String::new()),
    };
    Ok(Some((EnvTextVar { key: name.to_owned(), value, is_literal }, tail)))
}

/// `text` as `.env` text with the value of every variable replaced by what
/// `value` returns for it (P15.S05).
///
/// A comment, a blank line, a line that holds no variable a [`parse_env_text`]
/// would read, and a variable whose value comes back as it was written stay as
/// they were, byte for byte. A variable whose value changed is written again as
/// [`format_env_text`] writes it.
///
/// # Errors
///
/// Whatever `value` returns.
pub fn map_env_values<E>(
    text: &str,
    mut value: impl FnMut(&EnvTextVar) -> Result<String, E>,
) -> Result<String, E> {
    let normalized = text.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut parts: Vec<String> = Vec::new();
    let mut kept: Vec<&str> = Vec::new();
    let mut changed = false;
    let mut position = 0;
    while let Some(raw) = lines.get(position) {
        let first = position;
        position += 1;
        let (var, tail) = match read_variable(raw, &lines, &mut position) {
            Ok(Some(read)) => read,
            Ok(None) => {
                kept.push(raw);
                continue;
            }
            Err(_) => {
                kept.extend(&lines[first..position]);
                continue;
            }
        };
        let after = tail.trim_start();
        let rewritten = if after.is_empty() || after.starts_with('#') {
            let new = value(&var)?;
            (new != var.value).then(|| format!("{}={}", var.key, encode_env_value(&new, false)))
        } else {
            None
        };
        match rewritten {
            Some(line) => {
                if !kept.is_empty() {
                    parts.push(kept.join("\n"));
                    kept.clear();
                }
                parts.push(line);
                changed = true;
            }
            None => kept.extend(&lines[first..position]),
        }
    }
    if !changed {
        return Ok(text.to_owned());
    }
    if !kept.is_empty() {
        parts.push(kept.join("\n"));
    }
    Ok(parts.join("\n"))
}

/// Read the value of a quoted variable, which starts in `first` and may run on
/// over the lines after it. Returns the value between the quotes and what comes
/// after the closing quote on its line. A backslash escapes the next character
/// only when `honours_backslash` is set.
///
/// # Errors
///
/// Returns an error when the closing quote never comes.
fn take_quoted(
    lines: &[&str],
    position: &mut usize,
    first: &str,
    quote: char,
    honours_backslash: bool,
) -> Result<(String, String), EnvFormatError> {
    let mut buffer = first.to_owned();
    let mut from = 0;
    loop {
        let mut after_backslash = false;
        for (at, ch) in buffer[from..].char_indices() {
            if after_backslash {
                after_backslash = false;
            } else if honours_backslash && ch == '\\' {
                after_backslash = true;
            } else if ch == quote {
                return Ok((buffer[..from + at].to_owned(), buffer[from + at + 1..].to_owned()));
            }
        }
        match lines.get(*position) {
            Some(next) => {
                *position += 1;
                from = buffer.len();
                buffer.push('\n');
                buffer.push_str(next);
            }
            None => return Err(EnvFormatError("a quoted value is never closed".to_owned())),
        }
    }
}

/// The escapes of a double-quoted value.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(escaped @ ('"' | '\\' | '$')) => out.push(escaped),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Write variables as `.env` text that [`parse_env_text`] reads back with the
/// same values. A literal value goes in single quotes; a value with a line
/// break goes in double quotes over several lines.
#[must_use]
pub fn format_env_text(vars: &[EnvTextVar]) -> String {
    vars.iter()
        .map(|var| format_env_line(&var.key, &var.value, var.is_literal))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One line of `.env` text: the name, and the value as [`format_env_text`]
/// writes it.
///
/// A line whose value runs over several lines holds those line breaks inside
/// its quotes.
#[must_use]
pub fn format_env_line(key: &str, value: &str, is_literal: bool) -> String {
    format!("{key}={}", encode_env_value(value, is_literal))
}

/// The value in the sealed text of a line of a stored environment (P15.S08).
///
/// The text is the value itself. A blob written before P15.S08 holds the `.env`
/// text of the value in its place, quotes included, so a text that is a quoted
/// value from end to end is read as one: that is the only form in which the two
/// differ, since a value nothing would read is written as it is.
#[must_use]
pub fn sealed_env_value(sealed: &str) -> String {
    quoted_value(sealed).unwrap_or_else(|| sealed.to_owned())
}

/// The text to seal in a stored environment for `value` (P15.S08).
///
/// It is the value itself, or, for a value that [`sealed_env_value`] would read
/// as a quoted line, the `.env` text of it, which reads back as the value. A
/// reader of the blob cannot tell one from the other, so this is what keeps
/// every value whole.
#[must_use]
pub fn sealable_env_value(value: &str) -> String {
    if quoted_value(value).is_some() { encode_env_value(value, false) } else { value.to_owned() }
}

/// The value of `text` when all of it is one quoted `.env` value, with nothing
/// after the closing quote but a comment.
fn quoted_value(text: &str) -> Option<String> {
    let quote @ ('"' | '\'') = text.chars().next()? else {
        return None;
    };
    let (inner, tail) = take_quoted(&[], &mut 0, &text[1..], quote, quote == '"').ok()?;
    let after = tail.trim_start();
    if !after.is_empty() && !after.starts_with('#') {
        return None;
    }
    Some(if quote == '"' { unescape(&inner) } else { inner })
}

/// One `.env` value: as it is when nothing would read a character of it, else
/// quoted so that nothing is.
fn encode_env_value(value: &str, is_literal: bool) -> String {
    if is_literal && !value.contains('\'') {
        return format!("'{value}'");
    }
    let plain = value.trim() == value
        && !value.starts_with(['\'', '"', '#'])
        && !value.contains(['\'', '"', '\\', '$', '`', '\n', '\r', '\t'])
        && !value.contains(" #");
    if plain {
        return value.to_owned();
    }
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("\\$"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{normalize_env_input, parse_stored_env};
    use serde_json::json;

    fn pairs(stored: &str) -> Vec<(String, String)> {
        parse_stored_env(stored)
    }

    /// Regression (P00.S09): the admin sends an object, and it was stored as
    /// raw JSON that the deploy parser could not read. No env var ever arrived.
    #[test]
    fn normalize_object_round_trips_to_lines() {
        let stored = normalize_env_input(&json!({"FOO": "bar", "N": 42, "ON": true})).unwrap();
        assert_eq!(stored, "FOO=bar\nN=42\nON=true");
        assert_eq!(pairs(&stored)[0], ("FOO".to_owned(), "bar".to_owned()));
    }

    /// Regression (P00.S09): a string body was stored with literal quotes.
    #[test]
    fn normalize_string_stores_env_text_without_quotes() {
        let stored = normalize_env_input(&json!("A=1\r\n# note\n\nB=two words\n")).unwrap();
        assert_eq!(stored, "A=1\n# note\n\nB=two words");
        assert_eq!(pairs(&stored).len(), 2);
    }

    #[test]
    fn normalize_accepts_both_array_shapes() {
        let objects = json!([{"name": "A", "value": "1"}, {"name": "B", "value": "x=y"}]);
        assert_eq!(normalize_env_input(&objects).unwrap(), "A=1\nB=x=y");
        assert_eq!(normalize_env_input(&json!(["A=1", "B=2"])).unwrap(), "A=1\nB=2");
    }

    #[test]
    fn normalize_null_and_empty_mean_no_variables() {
        assert_eq!(normalize_env_input(&json!(null)).unwrap(), "");
        assert_eq!(normalize_env_input(&json!({})).unwrap(), "");
        assert_eq!(normalize_env_input(&json!("")).unwrap(), "");
    }

    /// Values that the line parser would change must survive a round trip.
    #[test]
    fn normalize_preserves_spaces_and_quotes_in_values() {
        let stored =
            normalize_env_input(&json!({"A": " padded ", "B": "\"quoted\"", "C": ""})).unwrap();
        let got = pairs(&stored);
        assert_eq!(got[0].1, " padded ");
        assert_eq!(got[1].1, "\"quoted\"");
        assert_eq!(got[2].1, "");
    }

    #[test]
    fn normalize_rejects_what_it_cannot_store() {
        for bad in [
            json!(5),
            json!(true),
            json!({"A": {"nested": 1}}),
            json!({"BAD NAME": "x"}),
            json!({"": "x"}),
            json!({"A=B": "x"}),
            json!({"A": "two\nlines"}),
            json!("no equals sign here"),
            json!("=novalue"),
            json!([1, 2]),
            json!([{"name": "A"}]),
        ] {
            assert!(normalize_env_input(&bad).is_err(), "should reject {bad}");
        }
    }

    /// Rows saved before this fix must still deploy with the right values.
    #[test]
    fn stored_env_reads_older_json_rows() {
        assert_eq!(
            parse_stored_env(r#"{"FOO":"bar"}"#),
            vec![("FOO".to_owned(), "bar".to_owned())]
        );
        assert_eq!(parse_stored_env(r#""A=1\nB=2""#).len(), 2);
        assert_eq!(
            parse_stored_env(r#"[{"name":"A","value":"1"}]"#),
            vec![("A".to_owned(), "1".to_owned())]
        );
        assert_eq!(parse_stored_env("A=1\nB=2").len(), 2);
        assert_eq!(parse_stored_env(""), [] as [(std::string::String, std::string::String); 0]);
        // A real value that merely starts with `{` is a normal line.
        assert_eq!(parse_stored_env("A={x}"), vec![("A".to_owned(), "{x}".to_owned())]);
    }

    use super::*;

    // -- Legacy $VAR / ${VAR} tests --

    #[test]
    fn test_resolve_simple_var() {
        let mut env = HashMap::new();
        env.insert("FOO".to_owned(), "bar".to_owned());
        let resolver = EnvResolver::new(&env);
        assert_eq!(resolver.resolve("$FOO").unwrap(), "bar");
    }

    #[test]
    fn test_resolve_braced_var() {
        let mut env = HashMap::new();
        env.insert("FOO".to_owned(), "bar".to_owned());
        let resolver = EnvResolver::new(&env);
        assert_eq!(resolver.resolve("${FOO}").unwrap(), "bar");
    }

    #[test]
    fn test_resolve_multiple_vars() {
        let mut env = HashMap::new();
        env.insert("HOST".to_owned(), "localhost".to_owned());
        env.insert("PORT".to_owned(), "5432".to_owned());
        let resolver = EnvResolver::new(&env);
        assert_eq!(resolver.resolve("$HOST:${PORT}").unwrap(), "localhost:5432");
    }

    #[test]
    fn test_resolve_missing_var() {
        let env = HashMap::new();
        let resolver = EnvResolver::new(&env);
        assert!(resolver.resolve("$MISSING").is_err());
    }

    #[test]
    fn test_resolve_escaped_dollar() {
        let mut env = HashMap::new();
        env.insert("FOO".to_owned(), "bar".to_owned());
        let resolver = EnvResolver::new(&env);
        assert_eq!(resolver.resolve("$$FOO").unwrap(), "$FOO");
    }

    // -- Scoped ${{...}} tests --

    #[test]
    fn test_scoped_project_reference() {
        let scopes = EnvScopes::from_maps(
            HashMap::from([("DB_URL".into(), "postgres://proj".into())]),
            HashMap::new(),
            HashMap::new(),
        );
        let resolver = EnvResolver::with_scopes(scopes);
        assert_eq!(resolver.resolve("${{project.DB_URL}}").unwrap(), "postgres://proj");
    }

    #[test]
    fn test_scoped_environment_reference() {
        let scopes = EnvScopes::from_maps(
            HashMap::new(),
            HashMap::from([("REDIS_HOST".into(), "redis://env".into())]),
            HashMap::new(),
        );
        let resolver = EnvResolver::with_scopes(scopes);
        assert_eq!(resolver.resolve("${{environment.REDIS_HOST}}").unwrap(), "redis://env");
    }

    #[test]
    fn test_bare_scope_fallback() {
        let scopes = EnvScopes::from_maps(
            HashMap::from([("SHARED".into(), "from-project".into())]),
            HashMap::from([("SHARED".into(), "from-env".into())]),
            HashMap::new(),
        );
        let resolver = EnvResolver::with_scopes(scopes);
        // Service doesn't have it, environment does → should get env value
        assert_eq!(resolver.resolve("${{SHARED}}").unwrap(), "from-env");
    }

    #[test]
    fn test_bare_scope_service_overrides() {
        let scopes = EnvScopes::from_maps(
            HashMap::from([("PORT".into(), "3000".into())]),
            HashMap::from([("PORT".into(), "4000".into())]),
            HashMap::from([("PORT".into(), "5000".into())]),
        );
        let resolver = EnvResolver::with_scopes(scopes);
        assert_eq!(resolver.resolve("${{PORT}}").unwrap(), "5000");
    }

    #[test]
    fn test_scoped_reference_overrides_fallback() {
        // ${{project.PORT}} should get project value even when service has it
        let scopes = EnvScopes::from_maps(
            HashMap::from([("PORT".into(), "3000".into())]),
            HashMap::new(),
            HashMap::from([("PORT".into(), "5000".into())]),
        );
        let resolver = EnvResolver::with_scopes(scopes);
        assert_eq!(resolver.resolve("${{project.PORT}}").unwrap(), "3000");
    }

    #[test]
    fn test_scoped_missing_var() {
        let scopes = EnvScopes::new();
        let resolver = EnvResolver::with_scopes(scopes);
        assert!(resolver.resolve("${{project.MISSING}}").is_err());
    }

    #[test]
    fn test_bare_scope_missing_var() {
        let scopes = EnvScopes::new();
        let resolver = EnvResolver::with_scopes(scopes);
        assert!(resolver.resolve("${{MISSING}}").is_err());
    }

    #[test]
    fn test_mixed_scoped_and_legacy() {
        let scopes = EnvScopes::from_maps(
            HashMap::from([("DB".into(), "postgres".into())]),
            HashMap::from([("HOST".into(), "db.local".into())]),
            HashMap::from([("PORT".into(), "5432".into())]),
        );
        let resolver = EnvResolver::with_scopes(scopes);
        let result = resolver.resolve("${{project.DB}}://${{environment.HOST}}:${{PORT}}").unwrap();
        assert_eq!(result, "postgres://db.local:5432");
    }

    #[test]
    fn test_chained_resolution() {
        let scopes = EnvScopes::from_maps(
            HashMap::from([
                ("BASE".into(), "hello".into()),
                ("GREETING".into(), "${{BASE}} world".into()),
            ]),
            HashMap::new(),
            HashMap::new(),
        );
        let resolver = EnvResolver::with_scopes(scopes);
        assert_eq!(resolver.resolve("${{GREETING}}").unwrap(), "hello world");
    }

    #[test]
    fn test_cycle_detection() {
        let scopes = EnvScopes::from_maps(
            HashMap::from([("A".into(), "${{B}}".into()), ("B".into(), "${{A}}".into())]),
            HashMap::new(),
            HashMap::new(),
        );
        let resolver = EnvResolver::with_scopes(scopes);
        assert!(matches!(
            resolver.resolve("${{A}}"),
            Err(DomainError::CircularEnvReference { .. })
        ));
    }

    #[test]
    fn test_resolve_map() {
        let mut env = HashMap::new();
        env.insert("HOST".to_owned(), "localhost".to_owned());
        let env_resolver = EnvResolver::new(&env);
        let input =
            HashMap::from([("URL".into(), "$HOST:3000".into()), ("NAME".into(), "static".into())]);
        let resolved = env_resolver.resolve_map(&input).unwrap();
        assert_eq!(resolved.get("URL").unwrap(), "localhost:3000");
        assert_eq!(resolved.get("NAME").unwrap(), "static");
    }

    // -- Utility tests --

    #[test]
    fn test_parse_env_line() {
        assert_eq!(
            EnvResolver::parse_env_line("KEY=value"),
            Some(("KEY".to_owned(), "value".to_owned()))
        );
        assert_eq!(
            EnvResolver::parse_env_line("KEY=\"quoted value\""),
            Some(("KEY".to_owned(), "quoted value".to_owned()))
        );
        assert_eq!(EnvResolver::parse_env_line("# comment"), None);
        assert_eq!(EnvResolver::parse_env_line(""), None);
    }

    #[test]
    fn test_env_value_variants() {
        let plain = EnvValue::plain("hello".to_owned());
        let secret = EnvValue::secret("db_password".to_owned());
        let reference = EnvValue::reference("OTHER_VAR".to_owned());

        assert!(matches!(plain, EnvValue::Plain { .. }));
        assert!(matches!(secret, EnvValue::Secret { .. }));
        assert!(matches!(reference, EnvValue::Reference { .. }));
    }

    #[test]
    fn test_env_pair() {
        let pair = EnvPair { name: "DATABASE_URL".into(), value: "postgres://localhost".into() };
        assert_eq!(pair.name, "DATABASE_URL");
        assert_eq!(pair.value, "postgres://localhost");
    }

    // -- Team and server scopes (P15.S01) --

    #[test]
    fn env_team_and_server_scoped_references() {
        let scopes = EnvScopes::from_maps(
            HashMap::from([("X".into(), "project".into())]),
            HashMap::new(),
            HashMap::new(),
        )
        .with_shared(
            HashMap::from([("X".into(), "server".into()), ("SRV_ONLY".into(), "s".into())]),
            HashMap::from([("X".into(), "team".into()), ("TEAM_ONLY".into(), "t".into())]),
        );
        let resolver = EnvResolver::with_scopes(scopes);
        assert_eq!(resolver.resolve("${{team.X}}").unwrap(), "team");
        assert_eq!(resolver.resolve("${{server.X}}").unwrap(), "server");
        assert_eq!(resolver.resolve("${{project.X}}").unwrap(), "project");
        assert_eq!(resolver.resolve("${{server.SRV_ONLY}}").unwrap(), "s");
        assert_eq!(resolver.resolve("${{team.TEAM_ONLY}}").unwrap(), "t");
        assert!(resolver.resolve("${{team.MISSING}}").is_err());
        assert!(resolver.resolve("${{server.MISSING}}").is_err());
    }

    #[test]
    fn env_bare_name_precedence_service_environment_project_server_team() {
        type Case = (&'static str, fn(&mut EnvScopes));
        // One key in every scope: a bare name takes the first of service,
        // environment, project, server, team (P15.S01).
        let layer = |value: &str| HashMap::from([("KEY".into(), value.to_owned())]);
        let mut scopes =
            EnvScopes::from_maps(layer("project"), layer("environment"), layer("service"))
                .with_shared(layer("server"), layer("team"));
        // Each row: the layer a bare name takes once the layers above it
        // are gone, and the layer to drop next.
        let cases: [Case; 5] = [
            ("service", |s| s.service.clear()),
            ("environment", |s| s.environment.clear()),
            ("project", |s| s.project.clear()),
            ("server", |s| s.server.clear()),
            ("team", |s| s.team.clear()),
        ];
        for (expected, drop_layer) in cases {
            let resolver = EnvResolver::with_scopes(scopes.clone());
            assert_eq!(resolver.resolve("${{KEY}}").unwrap(), expected, "bare KEY");
            drop_layer(&mut scopes);
        }
        scopes.team.clear();
        let resolver = EnvResolver::with_scopes(scopes);
        assert!(resolver.resolve("${{KEY}}").is_err(), "no scope has the key left");
    }

    #[test]
    fn env_cycle_across_team_and_server_scopes() {
        let scopes = EnvScopes::new().with_shared(
            HashMap::from([("B".into(), "${{team.A}}".into())]),
            HashMap::from([("A".into(), "${{server.B}}".into())]),
        );
        let resolver = EnvResolver::with_scopes(scopes);
        assert!(matches!(
            resolver.resolve("${{team.A}}"),
            Err(DomainError::CircularEnvReference { .. })
        ));
    }

    #[test]
    fn env_multiline_and_literal_values_survive_a_round_trip() {
        // P15.S02: a double-quoted value over several lines and a
        // single-quoted literal one, as a pasted .env import carries them.
        let text = "MULTI=\"line one\nline two\"\nLIT='a\\nb'\nPLAIN=x";
        let vars = parse_env_text(text).unwrap();
        assert_eq!(vars.len(), 3, "{vars:?}");
        assert_eq!(
            (vars[0].key.as_str(), vars[0].value.as_str(), vars[0].is_literal),
            ("MULTI", "line one\nline two", false)
        );
        assert_eq!(
            (vars[1].key.as_str(), vars[1].value.as_str(), vars[1].is_literal),
            ("LIT", "a\\nb", true)
        );
        assert_eq!((vars[2].key.as_str(), vars[2].value.as_str()), ("PLAIN", "x"));
        let again = parse_env_text(&format_env_text(&vars)).unwrap();
        let shape = |list: &[EnvTextVar]| {
            list.iter()
                .map(|var| (var.key.clone(), var.value.clone(), var.is_literal))
                .collect::<Vec<_>>()
        };
        assert_eq!(shape(&again), shape(&vars));
    }

    #[test]
    fn test_env_scopes_merged() {
        let scopes = EnvScopes::from_maps(
            HashMap::from([("A".into(), "project".into()), ("B".into(), "project".into())]),
            HashMap::from([("B".into(), "env".into())]),
            HashMap::from([("C".into(), "service".into())]),
        );
        let merged = scopes.merged();
        assert_eq!(merged.get("A").unwrap(), "project");
        assert_eq!(merged.get("B").unwrap(), "env");
        assert_eq!(merged.get("C").unwrap(), "service");
    }
}
