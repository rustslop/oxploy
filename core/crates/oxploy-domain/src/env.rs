//! Environment variable types and three-level scoped resolver.
//!
//! Provides types for representing environment variable values (plain, secret,
//! reference) and a resolver that substitutes variable references in strings.
//!
//! ## Three-level resolution hierarchy
//!
//! Variables are resolved from three scopes:
//!
//! 1. **Project** scope — broadest, shared across all environments
//! 2. **Environment** scope — per-environment overrides
//! 3. **Service** scope — per-application overrides (highest priority)
//!
//! ## Reference syntax
//!
//! - `${{project.VAR}}` — resolve from project-level variables
//! - `${{environment.VAR}}` — resolve from environment-level variables
//! - `${{VAR}}` — resolve from service scope, falling back to environment,
//!   then project
//!
//! Legacy `$VAR` and `${VAR}` patterns are also supported (resolved from the
//! merged flat scope).

use std::collections::{HashMap, HashSet};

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

/// Three-level variable scopes for environment resolution.
///
/// Variables at lower priority scopes are overridden by higher priority scopes
/// when performing bare `${{VAR}}` lookups.
#[derive(Debug, Clone, Default)]
pub struct EnvScopes {
    /// Project-level variables (lowest priority).
    pub project: HashMap<String, String>,
    /// Environment-level variables (medium priority).
    pub environment: HashMap<String, String>,
    /// Service-level variables (highest priority).
    pub service: HashMap<String, String>,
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
        Self { project, environment, service }
    }

    /// Build a flat merged map (project → environment → service override).
    #[must_use]
    pub fn merged(&self) -> HashMap<String, String> {
        let mut out = self.project.clone();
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
            _ => None,
        }
    }

    /// Look up a variable with fallback: service → environment → project.
    fn fallback_lookup(&self, name: &str) -> Option<String> {
        if let Some(v) = self.service.get(name) {
            return Some(v.clone());
        }
        if let Some(v) = self.environment.get(name) {
            return Some(v.clone());
        }
        self.project.get(name).cloned()
    }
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
/// to its value (or returns `None`).
fn apply_replacements(
    input: &str,
    replacements: &[(usize, usize, String, String)],
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<String, DomainError> {
    let mut result = input.to_owned();
    // Apply in reverse order so earlier offsets stay valid
    for (start, end, _, name) in replacements.iter().rev() {
        let value =
            lookup(name).ok_or_else(|| DomainError::EnvResolution { name: name.clone() })?;
        result.replace_range(*start..*end, &value.replace("$$", "\x00"));
    }
    Ok(result)
}

/// Resolves environment variable references in strings.
///
/// Supports the following substitution patterns:
///
/// - `${{project.VAR}}` — resolve from project scope
/// - `${{environment.VAR}}` — resolve from environment scope
/// - `${{VAR}}` — resolve from service scope with fallback to environment/project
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

    /// Create a new resolver with three-level scopes.
    ///
    /// Supports `${{project.VAR}}`, `${{environment.VAR}}`, `${{VAR}}`,
    /// plus legacy `$VAR` / `${VAR}` resolved from the merged scope.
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
    /// # Errors
    ///
    /// - [`DomainError::EnvResolution`] if a referenced variable is not found.
    /// - [`DomainError::CircularEnvReference`] if a cycle is detected.
    pub fn resolve(&self, input: &str) -> Result<String, DomainError> {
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
                result =
                    apply_replacements(&result, &replacements, |name| self.resolve_name(name))?;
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
                    .map(|m| m.as_str())
                    .unwrap_or_default()
                    .to_owned();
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
            result =
                apply_replacements(&result, &legacy_replacements, |name| self.resolve_name(name))?;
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

// ---------------------------------------------------------------------------
// Dotenv parser (mirrors dotenv parse behaviour)
// ---------------------------------------------------------------------------

/// Parse a dotenv-formatted string into a `HashMap<String, String>`.
///
/// Handles:
/// - `KEY=value` pairs
/// - `KEY="double quoted"` and `KEY='single quoted'` values (quotes stripped)
/// - Comments (lines starting with `#`) and blank lines (skipped)
/// - Multi-line values in double quotes (lines joined with `\n`)
/// - Escaped quotes `\"` inside double-quoted values (unescaped to `"`)
///
/// Maps to: the `parse()` call from `dotenv` used in Dokploy's
/// `prepareEnvironmentVariables`.
pub fn parse_env_string(input: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut in_double_quote = false;
    let mut current_key: Option<String> = None;
    let mut current_value = String::new();

    for raw_line in input.lines() {
        if in_double_quote {
            // Continuation of a multi-line double-quoted value.
            if let Some(rest) = raw_line.strip_suffix('"') {
                current_value.push('\n');
                current_value.push_str(rest);
                if let Some(key) = current_key.take() {
                    map.insert(key, unescape_double_quotes(&current_value));
                }
                current_value.clear();
                in_double_quote = false;
            } else {
                current_value.push('\n');
                current_value.push_str(raw_line);
            }
            continue;
        }

        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim().to_owned();
        if key.is_empty() {
            continue;
        }
        let value = value.trim();

        let (resolved, is_open_double) = strip_env_quotes(value);
        if is_open_double {
            current_key = Some(key);
            current_value = resolved;
            in_double_quote = true;
        } else {
            map.insert(key, resolved);
        }
    }

    map
}

/// Parse a dotenv-formatted string preserving insertion order.
///
/// Returns a `Vec<(String, String)>` in the order variables appear in the input.
/// If a key is duplicated, the last occurrence wins (same as `parse_env_string`).
pub fn parse_env_string_ordered(input: &str) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    let mut seen_keys = HashSet::new();

    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim().to_owned();
        if key.is_empty() {
            continue;
        }
        let value = value.trim();
        let (resolved, _is_open) = strip_env_quotes(value);
        if seen_keys.insert(key.clone()) {
            entries.push((key, resolved));
        } else if let Some(entry) = entries.iter_mut().find(|(k, _)| k == &key) {
            entry.1 = resolved;
        }
    }

    entries
}

/// Strip surrounding quotes from a dotenv value.
///
/// Returns `(stripped_value, is_open_double_quote)`.
/// When `is_open_double_quote` is `true` the opening `"` was found but the
/// closing `"` has not appeared yet (multi-line value).
///
/// Inside double-quoted values, `\"` is unescaped to `"` (matching dotenv
/// `parse()` behavior). Single-quoted values are treated as literals.
fn strip_env_quotes(value: &str) -> (String, bool) {
    if let Some(rest) = value.strip_prefix('"') {
        if let Some(inner) = rest.strip_suffix('"') {
            // Complete double-quoted value — unescape \" to "
            (unescape_double_quotes(inner), false)
        } else {
            // Opening quote but no closing quote on this line — multi-line.
            (rest.to_owned(), true)
        }
    } else if let Some(rest) = value.strip_prefix('\'') {
        if let Some(inner) = rest.strip_suffix('\'') {
            (inner.to_owned(), false)
        } else {
            // Single-quoted, no multi-line — take as-is without outer quote.
            (rest.to_owned(), false)
        }
    } else {
        (value.to_owned(), false)
    }
}

/// Unescape `\"` to `"` inside a double-quoted dotenv value.
fn unescape_double_quotes(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'"') {
            result.push('"');
            chars.next();
        } else {
            result.push(ch);
        }
    }
    result
}

// ---------------------------------------------------------------------------
// Prepare environment variables (mirrors Dokploy's prepareEnvironmentVariables)
// ---------------------------------------------------------------------------

/// Resolve all variable references in a service env string against project and
/// environment scopes, returning a `Vec` of `"KEY=resolved_value"` pairs.
///
/// This is the primary entry-point used during deploys. It mirrors Dokploy's
/// `prepareEnvironmentVariables(serviceEnv, projectEnv, environmentEnv)`.
///
/// ## Resolution order
///
/// For each service variable value:
///
/// 1. `${{project.VAR}}` references are replaced from the project scope.
/// 2. `${{environment.VAR}}` references are replaced from the environment scope.
/// 3. `${{VAR}}` references are replaced from the service scope (self-reference).
///
/// If any reference cannot be resolved an error is returned.
///
/// # Errors
///
/// - [`DomainError::EnvResolution`] when a referenced variable is not found.
/// - [`DomainError::CircularEnvReference`] when a cycle is detected.
pub fn prepare_environment_variables(
    service_env: &str,
    project_env: &str,
    environment_env: &str,
) -> Result<Vec<String>, DomainError> {
    let project_vars = parse_env_string(project_env);
    let environment_vars = parse_env_string(environment_env);

    // Parse service env preserving order (line-by-line).
    let service_entries = parse_env_string_ordered(service_env);
    let service_vars: HashMap<String, String> =
        service_entries.iter().cloned().collect();

    let mut resolved = Vec::with_capacity(service_entries.len());

    for (key, value) in &service_entries {
        let resolved_value =
            resolve_service_value(value, &project_vars, &environment_vars, &service_vars)?;
        resolved.push(format!("{key}={resolved_value}"));
    }

    Ok(resolved)
}

/// Same as [`prepare_environment_variables`] but returns a `HashMap` instead of
/// `Vec<String>`.
///
/// Mirrors Dokploy's `getEnvironmentVariablesObject`.
///
/// # Errors
///
/// Same error conditions as [`prepare_environment_variables`].
pub fn prepare_environment_variables_as_map(
    service_env: &str,
    project_env: &str,
    environment_env: &str,
) -> Result<HashMap<String, String>, DomainError> {
    let pairs = prepare_environment_variables(service_env, project_env, environment_env)?;
    let mut map = HashMap::with_capacity(pairs.len());
    for pair in pairs {
        let Some((key, value)) = pair.split_once('=') else {
            return Err(DomainError::EnvResolution { name: pair });
        };
        map.insert(key.to_owned(), value.to_owned());
    }
    Ok(map)
}

/// Resolve a single service variable value, handling all three reference types.
///
/// Resolution order matches Dokploy exactly:
/// 1. Replace `${{project.XXX}}` from project vars
/// 2. Replace `${{environment.XXX}}` from environment vars
/// 3. Replace `${{XXX}}` from service vars (self-reference)
///
/// Cycle detection is per-value: if the same variable appears in the resolution
/// chain for a single value across multiple passes, it is a cycle.
fn resolve_service_value(
    value: &str,
    project_vars: &HashMap<String, String>,
    environment_vars: &HashMap<String, String>,
    service_vars: &HashMap<String, String>,
) -> Result<String, DomainError> {
    let re = Regex::new(r"\$\{\{(.*?)\}\}").expect("env resolver regex is valid");
    let mut result = value.to_owned();

    // Track which references have been resolved across passes within this value.
    let mut resolved_refs: HashSet<String> = HashSet::new();

    for _ in 0..20 {
        let matches: Vec<_> = re.captures_iter(&result).collect();
        if matches.is_empty() {
            break;
        }

        let mut replacements = Vec::new();

        for cap in &matches {
            let full = cap.get(0).expect("capture group 0 always exists");
            let inner = cap.get(1).expect("capture group 1 always exists").as_str();

            let resolved = if let Some(var_name) = inner.strip_prefix("project.") {
                if var_name.is_empty() {
                    return Err(DomainError::EnvResolution {
                        name: "project.".to_owned(),
                    });
                }
                project_vars.get(var_name).cloned().ok_or_else(|| DomainError::EnvResolution {
                    name: format!("project.{var_name}"),
                })?
            } else if let Some(var_name) = inner.strip_prefix("environment.") {
                if var_name.is_empty() {
                    return Err(DomainError::EnvResolution {
                        name: "environment.".to_owned(),
                    });
                }
                environment_vars.get(var_name).cloned().ok_or_else(|| DomainError::EnvResolution {
                    name: format!("environment.{var_name}"),
                })?
            } else {
                // Bare reference — self-reference from service scope.
                if inner.is_empty() {
                    return Err(DomainError::EnvResolution { name: String::new() });
                }
                service_vars.get(inner).cloned().ok_or_else(|| DomainError::EnvResolution {
                    name: inner.to_owned(),
                })?
            };

            replacements.push((full.start(), full.end(), resolved, inner.to_owned()));
        }

        // Apply replacements in reverse order to preserve offsets.
        let mut newly_resolved = HashSet::new();
        for (start, end, new_val, ref_name) in replacements.into_iter().rev() {
            if resolved_refs.contains(&ref_name) {
                return Err(DomainError::CircularEnvReference { name: ref_name });
            }
            newly_resolved.insert(ref_name.clone());
            result.replace_range(start..end, &new_val);
        }
        resolved_refs.extend(newly_resolved);
    }

    Ok(result)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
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

    // -- selectAccessibleEnvironment tests (mirrors dokploy env/environment-access-fallback) --

    /// Lightweight environment entry for the selection function.
    /// Mirrors the TS type: `{ environmentId, name, isDefault }`.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct SelectableEnv {
        id: String,
        name: String,
        is_default: bool,
    }

    /// Lightweight project view for the selection function.
    /// Mirrors the TS type: `{ projectId, name, environments[] }`.
    #[derive(Debug, Clone)]
    struct SelectableProject {
        environments: Vec<SelectableEnv>,
    }

    /// Select the appropriate environment from a project's accessible environments.
    ///
    /// Prefers the default environment; falls back to the first accessible one.
    /// Returns `None` when the project is `None` or environments list is empty.
    ///
    /// Maps to: dokploy/apps/dokploy/__test__/env/environment-access-fallback.test.ts
    fn select_accessible_environment(project: Option<&SelectableProject>) -> Option<&SelectableEnv> {
        let project = project?;
        if project.environments.is_empty() {
            return None;
        }

        // Find default environment, or fall back to first accessible
        project
            .environments
            .iter()
            .find(|e| e.is_default)
            .or_else(|| project.environments.first())
    }

    #[test]
    fn select_accessible_environment_returns_default() {
        let project = SelectableProject {
            environments: vec![
                SelectableEnv { id: "env-dev".into(), name: "development".into(), is_default: false },
                SelectableEnv { id: "env-prod".into(), name: "production".into(), is_default: true },
            ],
        };
        let result = select_accessible_environment(Some(&project));
        assert!(result.is_some());
        let env = result.unwrap();
        assert_eq!(env.id, "env-prod");
        assert!(env.is_default);
    }

    #[test]
    fn select_accessible_environment_falls_back_to_first() {
        let project = SelectableProject {
            environments: vec![
                SelectableEnv { id: "env-dev".into(), name: "development".into(), is_default: false },
                SelectableEnv { id: "env-staging".into(), name: "staging".into(), is_default: false },
            ],
        };
        let result = select_accessible_environment(Some(&project));
        assert!(result.is_some());
        let env = result.unwrap();
        assert_eq!(env.id, "env-dev");
        assert_eq!(env.name, "development");
    }

    #[test]
    fn select_accessible_environment_handles_empty_list() {
        let project = SelectableProject { environments: vec![] };
        let result = select_accessible_environment(Some(&project));
        assert!(result.is_none());
    }

    #[test]
    fn select_accessible_environment_returns_none_for_no_project() {
        let result = select_accessible_environment(None);
        assert!(result.is_none());
    }

    #[test]
    fn select_accessible_environment_prioritizes_default_not_first() {
        let project = SelectableProject {
            environments: vec![
                SelectableEnv { id: "env-dev".into(), name: "development".into(), is_default: false },
                SelectableEnv { id: "env-staging".into(), name: "staging".into(), is_default: false },
                SelectableEnv { id: "env-prod".into(), name: "production".into(), is_default: true },
            ],
        };
        let result = select_accessible_environment(Some(&project)).unwrap();
        assert_eq!(result.id, "env-prod");
        assert!(result.is_default);
    }

    #[test]
    fn select_accessible_environment_multiple_defaults_returns_first() {
        let project = SelectableProject {
            environments: vec![
                SelectableEnv { id: "env-prod-1".into(), name: "production-1".into(), is_default: true },
                SelectableEnv { id: "env-prod-2".into(), name: "production-2".into(), is_default: true },
            ],
        };
        let result = select_accessible_environment(Some(&project)).unwrap();
        assert_eq!(result.id, "env-prod-1");
        assert!(result.is_default);
    }

    #[test]
    fn select_accessible_environment_single_env_no_default() {
        let project = SelectableProject {
            environments: vec![
                SelectableEnv { id: "env-dev".into(), name: "development".into(), is_default: false },
            ],
        };
        let result = select_accessible_environment(Some(&project)).unwrap();
        assert_eq!(result.id, "env-dev");
    }

    #[test]
    fn select_accessible_environment_real_world_user_only_dev_access() {
        let project = SelectableProject {
            environments: vec![
                SelectableEnv { id: "env-dev-123".into(), name: "development".into(), is_default: false },
            ],
        };
        let result = select_accessible_environment(Some(&project)).unwrap();
        assert_eq!(result.id, "env-dev-123");
        assert_eq!(result.name, "development");
        assert!(!result.is_default);
    }

    #[test]
    fn select_accessible_environment_with_multiple_including_default() {
        let project = SelectableProject {
            environments: vec![
                SelectableEnv { id: "env-prod".into(), name: "production".into(), is_default: true },
                SelectableEnv { id: "env-dev".into(), name: "development".into(), is_default: false },
                SelectableEnv { id: "env-staging".into(), name: "staging".into(), is_default: false },
            ],
        };
        let result = select_accessible_environment(Some(&project)).unwrap();
        assert_eq!(result.id, "env-prod");
        assert!(result.is_default);
    }

    // =========================================================================
    // parse_env_string / parse_env_string_ordered tests
    // =========================================================================

    #[test]
    fn test_parse_env_string_basic() {
        let input = "KEY=value\nANOTHER=test\n";
        let map = parse_env_string(input);
        assert_eq!(map.get("KEY").unwrap(), "value");
        assert_eq!(map.get("ANOTHER").unwrap(), "test");
    }

    #[test]
    fn test_parse_env_string_double_quoted() {
        let input = "KEY=\"quoted value\"";
        let map = parse_env_string(input);
        assert_eq!(map.get("KEY").unwrap(), "quoted value");
    }

    #[test]
    fn test_parse_env_string_single_quoted() {
        let input = "KEY='single quoted value'";
        let map = parse_env_string(input);
        assert_eq!(map.get("KEY").unwrap(), "single quoted value");
    }

    #[test]
    fn test_parse_env_string_skips_comments_and_blanks() {
        let input = "# comment\n\nKEY=val\n  # indented comment\n";
        let map = parse_env_string(input);
        assert_eq!(map.len(), 1);
        assert_eq!(map.get("KEY").unwrap(), "val");
    }

    #[test]
    fn test_parse_env_string_empty_input() {
        let map = parse_env_string("");
        assert!(map.is_empty());
    }

    #[test]
    fn test_parse_env_string_special_chars_in_quotes() {
        let input = "SPECIAL_URL=https://special.com\nCOMPLEX_KEY=\"key-with-@#$%^&*()\"";
        let map = parse_env_string(input);
        assert_eq!(map.get("SPECIAL_URL").unwrap(), "https://special.com");
        assert_eq!(map.get("COMPLEX_KEY").unwrap(), "key-with-@#$%^&*()");
    }

    #[test]
    fn test_parse_env_string_equals_in_value() {
        let input = "EQUATION=a=b+c";
        let map = parse_env_string(input);
        assert_eq!(map.get("EQUATION").unwrap(), "a=b+c");
    }

    #[test]
    fn test_parse_env_string_multiline_double_quoted() {
        let input = "MULTILINE=\"line1\nline2\nline3\"";
        let map = parse_env_string(input);
        assert_eq!(map.get("MULTILINE").unwrap(), "line1\nline2\nline3");
    }

    #[test]
    fn test_parse_env_string_empty_value() {
        let input = "EMPTY=\nEMPTY_QUOTED=\"\"";
        let map = parse_env_string(input);
        assert_eq!(map.get("EMPTY").unwrap(), "");
        assert_eq!(map.get("EMPTY_QUOTED").unwrap(), "");
    }

    #[test]
    fn test_parse_env_string_single_quotes_with_embedded_quotes() {
        let input = "ENV_VARIABLE='ENVITONME'NT'";
        let map = parse_env_string(input);
        assert_eq!(map.get("ENV_VARIABLE").unwrap(), "ENVITONME'NT");
    }

    #[test]
    fn test_parse_env_string_unescape_double_quotes() {
        let input = "MIXED=\"\\\"quoted\\\"\"";
        let map = parse_env_string(input);
        assert_eq!(map.get("MIXED").unwrap(), "\"quoted\"");
    }

    #[test]
    fn test_parse_env_string_ordered_preserves_order() {
        let input = "FIRST=1\nSECOND=2\nTHIRD=3";
        let entries = parse_env_string_ordered(input);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0], ("FIRST".into(), "1".into()));
        assert_eq!(entries[1], ("SECOND".into(), "2".into()));
        assert_eq!(entries[2], ("THIRD".into(), "3".into()));
    }

    #[test]
    fn test_parse_env_string_ordered_last_duplicate_wins() {
        let input = "KEY=first\nKEY=second";
        let entries = parse_env_string_ordered(input);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0], ("KEY".into(), "second".into()));
    }

    // =========================================================================
    // prepare_environment_variables tests
    // Mirrors: dokploy/apps/dokploy/__test__/env/environment.test.ts
    //          dokploy/apps/dokploy/__test__/env/shared.test.ts
    //          dokploy/apps/dokploy/__test__/env/stack-environment.test.ts
    // =========================================================================

    const PROJECT_ENV: &str = "\
ENVIRONMENT=staging
DATABASE_URL=postgres://postgres:postgres@localhost:5432/project_db
PORT=3000";

    const ENVIRONMENT_ENV: &str = "\
NODE_ENV=development
API_URL=https://api.dev.example.com
REDIS_URL=redis://localhost:6379
DATABASE_NAME=dev_database
SECRET_KEY=env-secret-123";

    // -- Project references (mirrors shared.test.ts) --

    #[test]
    fn test_prepare_resolves_project_variables() {
        let service_env = "\
ENVIRONMENT=${{project.ENVIRONMENT}}
DATABASE_URL=${{project.DATABASE_URL}}
SERVICE_PORT=4000";

        let resolved = prepare_environment_variables(service_env, PROJECT_ENV, "").unwrap();
        assert_eq!(resolved, vec![
            "ENVIRONMENT=staging",
            "DATABASE_URL=postgres://postgres:postgres@localhost:5432/project_db",
            "SERVICE_PORT=4000",
        ]);
    }

    #[test]
    fn test_prepare_throws_on_undefined_project_var() {
        let incomplete_project = "NODE_ENV=production";
        let service_env = "UNDEFINED_VAR=${{project.UNDEFINED_VAR}}";

        let err = prepare_environment_variables(service_env, incomplete_project, "").unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("project.UNDEFINED_VAR"), "actual: {msg}");
    }

    #[test]
    fn test_prepare_service_overrides_project() {
        let service_env = "\
ENVIRONMENT=production
DATABASE_URL=${{project.DATABASE_URL}}";

        let resolved = prepare_environment_variables(service_env, PROJECT_ENV, "").unwrap();
        assert_eq!(resolved, vec![
            "ENVIRONMENT=production",
            "DATABASE_URL=postgres://postgres:postgres@localhost:5432/project_db",
        ]);
    }

    #[test]
    fn test_prepare_complex_project_references() {
        let project_env = "\
BASE_URL=https://api.example.com
API_VERSION=v1
PORT=8000";
        let service_env = "\
API_ENDPOINT=${{project.BASE_URL}}/${{project.API_VERSION}}/endpoint
SERVICE_PORT=9000";
        let resolved = prepare_environment_variables(service_env, project_env, "").unwrap();
        assert_eq!(resolved, vec![
            "API_ENDPOINT=https://api.example.com/v1/endpoint",
            "SERVICE_PORT=9000",
        ]);
    }

    // -- Environment references (mirrors environment.test.ts) --

    #[test]
    fn test_prepare_resolves_environment_variables() {
        let service_env = "\
NODE_ENV=${{environment.NODE_ENV}}
API_URL=${{environment.API_URL}}
SERVICE_PORT=4000";

        let resolved = prepare_environment_variables(service_env, "", ENVIRONMENT_ENV).unwrap();
        assert_eq!(resolved, vec![
            "NODE_ENV=development",
            "API_URL=https://api.dev.example.com",
            "SERVICE_PORT=4000",
        ]);
    }

    #[test]
    fn test_prepare_resolves_both_project_and_environment() {
        let service_env = "\
ENVIRONMENT=${{project.ENVIRONMENT}}
NODE_ENV=${{environment.NODE_ENV}}
API_URL=${{environment.API_URL}}
DATABASE_URL=${{project.DATABASE_URL}}
SERVICE_PORT=4000";

        let resolved =
            prepare_environment_variables(service_env, PROJECT_ENV, ENVIRONMENT_ENV).unwrap();
        assert_eq!(resolved, vec![
            "ENVIRONMENT=staging",
            "NODE_ENV=development",
            "API_URL=https://api.dev.example.com",
            "DATABASE_URL=postgres://postgres:postgres@localhost:5432/project_db",
            "SERVICE_PORT=4000",
        ]);
    }

    #[test]
    fn test_prepare_throws_on_undefined_environment_var() {
        let service_env = "UNDEFINED_VAR=${{environment.UNDEFINED_VAR}}";
        let err = prepare_environment_variables(service_env, "", ENVIRONMENT_ENV).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("environment.UNDEFINED_VAR"), "actual: {msg}");
    }

    #[test]
    fn test_prepare_complex_mixed_references() {
        let service_env = "\
FULL_DATABASE_URL=${{project.DATABASE_URL}}/${{environment.DATABASE_NAME}}
API_ENDPOINT=${{environment.API_URL}}/${{project.ENVIRONMENT}}/api
SERVICE_NAME=my-service
COMPLEX_VAR=${{SERVICE_NAME}}-${{environment.NODE_ENV}}-${{project.ENVIRONMENT}}";

        let resolved =
            prepare_environment_variables(service_env, PROJECT_ENV, ENVIRONMENT_ENV).unwrap();
        assert_eq!(resolved, vec![
            "FULL_DATABASE_URL=postgres://postgres:postgres@localhost:5432/project_db/dev_database",
            "API_ENDPOINT=https://api.dev.example.com/staging/api",
            "SERVICE_NAME=my-service",
            "COMPLEX_VAR=my-service-development-staging",
        ]);
    }

    #[test]
    fn test_prepare_special_characters_in_values() {
        let env_vars = "\
SPECIAL_URL=https://special.com
COMPLEX_KEY=\"key-with-@#$%^&*()\"
JWT_SECRET=\"secret-with-spaces and symbols!@#\"";

        let service_env = "\
FULL_URL=${{environment.SPECIAL_URL}}/path?key=${{environment.COMPLEX_KEY}}
AUTH_SECRET=${{environment.JWT_SECRET}}";

        let resolved = prepare_environment_variables(service_env, "", env_vars).unwrap();
        assert_eq!(resolved, vec![
            "FULL_URL=https://special.com/path?key=key-with-@#$%^&*()",
            "AUTH_SECRET=secret-with-spaces and symbols!@#",
        ]);
    }

    #[test]
    fn test_prepare_multiple_refs_in_single_value() {
        let env_vars = "\
HOST=localhost
PORT=5432
USERNAME=postgres
PASSWORD=secret123";

        let service_env = "\
DATABASE_URL=postgresql://${{environment.USERNAME}}:${{environment.PASSWORD}}@${{environment.HOST}}:${{environment.PORT}}/mydb
CONNECTION_STRING=${{environment.HOST}}:${{environment.PORT}}";

        let resolved = prepare_environment_variables(service_env, "", env_vars).unwrap();
        assert_eq!(resolved, vec![
            "DATABASE_URL=postgresql://postgres:secret123@localhost:5432/mydb",
            "CONNECTION_STRING=localhost:5432",
        ]);
    }

    #[test]
    fn test_prepare_nested_project_and_environment_refs() {
        let project_env = "\
BASE_DOMAIN=example.com
PROTOCOL=https";

        let environment_env = "\
SUBDOMAIN=api.dev
PATH_PREFIX=/v1";

        let service_env = "\
FULL_URL=${{project.PROTOCOL}}://${{environment.SUBDOMAIN}}.${{project.BASE_DOMAIN}}${{environment.PATH_PREFIX}}/endpoint
API_BASE=${{project.PROTOCOL}}://${{environment.SUBDOMAIN}}.${{project.BASE_DOMAIN}}";

        let resolved =
            prepare_environment_variables(service_env, project_env, environment_env).unwrap();
        assert_eq!(resolved, vec![
            "FULL_URL=https://api.dev.example.com/v1/endpoint",
            "API_BASE=https://api.dev.example.com",
        ]);
    }

    #[test]
    fn test_prepare_malformed_empty_scope_ref() {
        let service_env = "MALFORMED1=${{environment.}}";
        let err = prepare_environment_variables(service_env, "", ENVIRONMENT_ENV).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("environment."), "actual: {msg}");
    }

    #[test]
    fn test_prepare_numeric_values() {
        let env_vars = "\
PORT=8080
TIMEOUT=30
RETRY_COUNT=3
PERCENTAGE=99.5";

        let service_env = "\
SERVER_PORT=${{environment.PORT}}
REQUEST_TIMEOUT=${{environment.TIMEOUT}}
MAX_RETRIES=${{environment.RETRY_COUNT}}
SUCCESS_RATE=${{environment.PERCENTAGE}}";

        let resolved = prepare_environment_variables(service_env, "", env_vars).unwrap();
        assert_eq!(resolved, vec![
            "SERVER_PORT=8080",
            "REQUEST_TIMEOUT=30",
            "MAX_RETRIES=3",
            "SUCCESS_RATE=99.5",
        ]);
    }

    #[test]
    fn test_prepare_boolean_values() {
        let env_vars = "\
DEBUG=true
ENABLED=false
PRODUCTION=1
DEVELOPMENT=0";

        let service_env = "\
DEBUG_MODE=${{environment.DEBUG}}
FEATURE_ENABLED=${{environment.ENABLED}}
IS_PROD=${{environment.PRODUCTION}}
IS_DEV=${{environment.DEVELOPMENT}}";

        let resolved = prepare_environment_variables(service_env, "", env_vars).unwrap();
        assert_eq!(resolved, vec![
            "DEBUG_MODE=true",
            "FEATURE_ENABLED=false",
            "IS_PROD=1",
            "IS_DEV=0",
        ]);
    }

    #[test]
    fn test_prepare_quotes_with_refs() {
        let env_with_quotes = "\
QUOTED_VAR=\"development\"
SINGLE_QUOTED='https://api.dev.example.com'
MIXED_VAR=\"value with 'single' quotes\"";

        let service_env = "\
NODE_ENV=${{environment.QUOTED_VAR}}
API_URL=${{environment.SINGLE_QUOTED}}
COMPLEX=\"Prefix-${{environment.MIXED_VAR}}-Suffix\"";

        let resolved = prepare_environment_variables(service_env, "", env_with_quotes).unwrap();
        assert_eq!(resolved, vec![
            "NODE_ENV=development",
            "API_URL=https://api.dev.example.com",
            "COMPLEX=Prefix-value with 'single' quotes-Suffix",
        ]);
    }

    #[test]
    fn test_prepare_precedence_service_overrides() {
        let project_env = "\
NODE_ENV=production-project
API_URL=https://project.api.com
DATABASE_NAME=project_db";

        let environment_env = "\
NODE_ENV=development-environment
API_URL=https://environment.api.com
DATABASE_NAME=env_db";

        let service_env = "\
NODE_ENV=service-override
PROJECT_ENV=${{project.NODE_ENV}}
ENV_VAR=${{environment.API_URL}}
DB_NAME=${{environment.DATABASE_NAME}}";

        let resolved =
            prepare_environment_variables(service_env, project_env, environment_env).unwrap();
        assert_eq!(resolved, vec![
            "NODE_ENV=service-override",
            "PROJECT_ENV=production-project",
            "ENV_VAR=https://environment.api.com",
            "DB_NAME=env_db",
        ]);
    }

    #[test]
    fn test_prepare_empty_environment_env() {
        let service_env = "\
SERVICE_VAR=test
PROJECT_VAR=${{project.ENVIRONMENT}}";

        let resolved = prepare_environment_variables(service_env, PROJECT_ENV, "").unwrap();
        assert_eq!(resolved, vec!["SERVICE_VAR=test", "PROJECT_VAR=staging"]);
    }

    // -- Self-reference tests (mirrors shared.test.ts "self references") --

    #[test]
    fn test_prepare_self_reference() {
        let service_env = "\
ENVIRONMENT=staging
DATABASE_URL=postgres://postgres:postgres@localhost:5432/project_db
SELF_REF=${{ENVIRONMENT}}";

        let resolved = prepare_environment_variables(service_env, "", "").unwrap();
        assert_eq!(resolved, vec![
            "ENVIRONMENT=staging",
            "DATABASE_URL=postgres://postgres:postgres@localhost:5432/project_db",
            "SELF_REF=staging",
        ]);
    }

    #[test]
    fn test_prepare_self_reference_undefined_throws() {
        let service_env = "MISSING_VAR=${{UNDEFINED_VAR}}";
        let err = prepare_environment_variables(service_env, "", "").unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("UNDEFINED_VAR"), "actual: {msg}");
    }

    #[test]
    fn test_prepare_self_reference_override_and_resolve() {
        let service_env = "\
ENVIRONMENT=production
OVERRIDE_ENV=${{ENVIRONMENT}}";

        let resolved = prepare_environment_variables(service_env, "", "").unwrap();
        assert_eq!(resolved, vec![
            "ENVIRONMENT=production",
            "OVERRIDE_ENV=production",
        ]);
    }

    #[test]
    fn test_prepare_multiple_self_references_in_value() {
        let service_env = "\
ENVIRONMENT=staging
APP_NAME=MyApp
COMPLEX=${{APP_NAME}}-${{ENVIRONMENT}}-${{APP_NAME}}";

        let resolved = prepare_environment_variables(service_env, "", "").unwrap();
        assert_eq!(resolved, vec![
            "ENVIRONMENT=staging",
            "APP_NAME=MyApp",
            "COMPLEX=MyApp-staging-MyApp",
        ]);
    }

    #[test]
    fn test_prepare_quotes_with_self_references() {
        let service_env = "\
ENVIRONMENT=production
QUOTED=\"'${{ENVIRONMENT}}'\"
MIXED=\"\\\"Double ${{ENVIRONMENT}}\\\"\"";

        let resolved = prepare_environment_variables(service_env, "", "").unwrap();
        // dotenv strips outer double quotes and unescapes \" to " inside double-quoted values.
        assert_eq!(resolved, vec![
            "ENVIRONMENT=production",
            "QUOTED='production'",
            "MIXED=\"Double production\"",
        ]);
    }

    // -- Special characters in quoted values --

    #[test]
    fn test_prepare_special_chars_with_quotes() {
        let project_env = "ENVIRONMENT=PRODUCTION";

        let service_env = "\
NODE_ENV=${{project.ENVIRONMENT}}
SPECIAL_VAR=\"$^@$^@#$^@!#$@#$-${{project.ENVIRONMENT}}\"";

        let resolved = prepare_environment_variables(service_env, project_env, "").unwrap();
        assert_eq!(resolved, vec![
            "NODE_ENV=PRODUCTION",
            "SPECIAL_VAR=$^@$^@#$^@!#$@#$-PRODUCTION",
        ]);
    }

    #[test]
    fn test_prepare_double_and_single_quotes_combined() {
        let project_env = "\
ENVIRONMENT=PRODUCTION
APP_NAME=MyApp";

        // NODE_ENV: outer double-quotes stripped, inner single-quotes preserved.
        // COMPLEX_VAR: outer single-quotes stripped, inner "DoubleQuoted" preserved.
        let service_env = "\
NODE_ENV=\"'${{project.ENVIRONMENT}}'\"
COMPLEX_VAR='Prefix \"DoubleQuoted\" and ${{project.APP_NAME}}'";

        let resolved = prepare_environment_variables(service_env, project_env, "").unwrap();
        assert_eq!(resolved, vec![
            "NODE_ENV='PRODUCTION'",
            "COMPLEX_VAR=Prefix \"DoubleQuoted\" and MyApp",
        ]);
    }

    // =========================================================================
    // prepare_environment_variables_as_map tests
    // Mirrors: dokploy/apps/dokploy/__test__/env/stack-environment.test.ts
    // =========================================================================

    #[test]
    fn test_prepare_as_map_basic() {
        let service_env = "\
FOO=${{environment.NODE_ENV}}
BAR=${{environment.API_URL}}
BAZ=test";

        let result =
            prepare_environment_variables_as_map(service_env, PROJECT_ENV, ENVIRONMENT_ENV).unwrap();
        assert_eq!(result, HashMap::from([
            ("FOO".into(), "development".into()),
            ("BAR".into(), "https://api.dev.example.com".into()),
            ("BAZ".into(), "test".into()),
        ]));
    }

    #[test]
    fn test_prepare_as_map_all_scopes() {
        let service_env = "\
ENVIRONMENT=${{project.ENVIRONMENT}}
NODE_ENV=${{environment.NODE_ENV}}
API_URL=${{environment.API_URL}}
DATABASE_URL=${{project.DATABASE_URL}}
SERVICE_PORT=4000";

        let result =
            prepare_environment_variables_as_map(service_env, PROJECT_ENV, ENVIRONMENT_ENV).unwrap();
        assert_eq!(result, HashMap::from([
            ("ENVIRONMENT".into(), "staging".into()),
            ("NODE_ENV".into(), "development".into()),
            ("API_URL".into(), "https://api.dev.example.com".into()),
            ("DATABASE_URL".into(), "postgres://postgres:postgres@localhost:5432/project_db".into()),
            ("SERVICE_PORT".into(), "4000".into()),
        ]));
    }

    #[test]
    fn test_prepare_as_map_complex_references() {
        let service_env = "\
FULL_DATABASE_URL=${{project.DATABASE_URL}}/${{environment.DATABASE_NAME}}
API_ENDPOINT=${{environment.API_URL}}/${{project.ENVIRONMENT}}/api
SERVICE_NAME=my-service
COMPLEX_VAR=${{SERVICE_NAME}}-${{environment.NODE_ENV}}-${{project.ENVIRONMENT}}";

        let result =
            prepare_environment_variables_as_map(service_env, PROJECT_ENV, ENVIRONMENT_ENV).unwrap();
        assert_eq!(result, HashMap::from([
            ("FULL_DATABASE_URL".into(), "postgres://postgres:postgres@localhost:5432/project_db/dev_database".into()),
            ("API_ENDPOINT".into(), "https://api.dev.example.com/staging/api".into()),
            ("SERVICE_NAME".into(), "my-service".into()),
            ("COMPLEX_VAR".into(), "my-service-development-staging".into()),
        ]));
    }

    #[test]
    fn test_prepare_as_map_throws_on_missing() {
        let service_env = "UNDEFINED_VAR=${{environment.UNDEFINED_VAR}}";
        let err =
            prepare_environment_variables_as_map(service_env, "", ENVIRONMENT_ENV).unwrap_err();
        assert!(err.to_string().contains("environment.UNDEFINED_VAR"));
    }

    // =========================================================================
    // Cycle detection in prepare_environment_variables
    // =========================================================================

    #[test]
    fn test_prepare_cycle_detection_bare_refs() {
        let service_env = "\
A=${{B}}
B=${{A}}";
        let err = prepare_environment_variables(service_env, "", "").unwrap_err();
        assert!(matches!(err, DomainError::CircularEnvReference { .. }));
    }

    #[test]
    fn test_prepare_cycle_detection_cross_scope() {
        // Cross-scope values are NOT recursively resolved — project/env values
        // are static maps. No cycle possible across scopes.
        let project_env = "X=literal-project-value";
        let environment_env = "Y=literal-env-value";
        let service_env = "VAL=${{project.X}}";
        let result = prepare_environment_variables(service_env, project_env, environment_env);
        assert!(result.is_ok());
        assert_eq!(result.unwrap()[0], "VAL=literal-project-value");
    }
}
