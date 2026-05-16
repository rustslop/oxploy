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
}
