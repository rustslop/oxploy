//! Environment variable types and resolver.
//!
//! Provides types for representing environment variable values (plain, secret,
//! reference) and a resolver that substitutes `$VARIABLE` references in strings.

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
// EnvResolver
// ---------------------------------------------------------------------------

/// Resolves environment variable references in strings.
///
/// Supports the following substitution patterns:
///
/// - `$VAR` - substituted from the provided environment map
/// - `${VAR}` - same as above, but unambiguous in strings like `$VAR_FOO`
/// - `$$` - escaped literal `$` (produces a single `$`)
///
/// # Examples
///
/// ```
/// use oxploy_domain::env::EnvResolver;
/// use std::collections::HashMap;
///
/// let mut env = HashMap::new();
/// env.insert("DATABASE_URL".to_owned(), "postgres://localhost/db".to_owned());
/// env.insert("PORT".to_owned(), "5432".to_owned());
///
/// let resolver = EnvResolver::new(&env);
/// let result = resolver.resolve("Database: $DATABASE_URL, Port: ${PORT}").unwrap();
/// assert_eq!(result, "Database: postgres://localhost/db, Port: 5432");
/// ```
#[derive(Debug, Clone)]
pub struct EnvResolver<'a> {
    vars: &'a HashMap<String, String>,
    /// Compiled regex matching `$VAR` or `${VAR}` patterns.
    pattern: Regex,
}

impl<'a> EnvResolver<'a> {
    /// Create a new resolver with the given environment variable map.
    ///
    /// # Panics
    ///
    /// Panics if the internal regex fails to compile (should never happen).
    #[must_use]
    pub fn new(vars: &'a HashMap<String, String>) -> Self {
        // Match $VAR or ${VAR} patterns, but not $$
        // SAFETY: This regex is a compile-time constant and will always compile.
        // If it somehow fails, the program cannot function, so we use unwrap.
        #[allow(clippy::expect_used)]
        let pattern = Regex::new(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}|\$([A-Za-z_][A-Za-z0-9_]*)")
            .expect("env variable regex is a valid constant");
        Self { vars, pattern }
    }

    /// Resolve all `$VAR` / `${VAR}` references in the input string.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::EnvResolution`] if a referenced variable is not
    /// found in the environment map.
    pub fn resolve(&self, input: &str) -> Result<String, DomainError> {
        // Handle escaped $$ first
        let input = input.replace("$$", "\x00");

        let mut result: String = input;
        let mut max_iterations = 20;

        loop {
            let mut changed = false;
            let mut seen = HashSet::new();

            let captures: Vec<_> = self.pattern.find_iter(&result).collect();
            if captures.is_empty() || max_iterations == 0 {
                break;
            }
            max_iterations -= 1;

            let mut current = result.clone();

            for mat in captures {
                let matched = mat.as_str();
                let var_name = self
                    .pattern
                    .captures(matched)
                    .and_then(|c| c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().to_owned()))
                    .unwrap_or_default();

                if seen.contains(&var_name) {
                    return Err(DomainError::CircularEnvReference { name: var_name });
                }
                seen.insert(var_name.clone());

                if let Some(value) = self.vars.get(&var_name) {
                    let resolved = value.replace("$$", "\x00");
                    current = current.replacen(matched, &resolved, 1);
                    changed = true;
                } else {
                    return Err(DomainError::EnvResolution { name: var_name });
                }
            }

            result = current;
            if !changed {
                break;
            }
        }

        // Restore escaped dollars
        let result = result.replace('\x00', "$");

        Ok(result)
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

    #[test]
    fn test_resolve_simple_var() {
        let mut env = HashMap::new();
        env.insert("FOO".to_owned(), "bar".to_owned());
        let resolver = EnvResolver::new(&env);
        let result = resolver.resolve("$FOO").unwrap();
        assert_eq!(result, "bar");
    }

    #[test]
    fn test_resolve_braced_var() {
        let mut env = HashMap::new();
        env.insert("FOO".to_owned(), "bar".to_owned());
        let resolver = EnvResolver::new(&env);
        let result = resolver.resolve("${FOO}").unwrap();
        assert_eq!(result, "bar");
    }

    #[test]
    fn test_resolve_multiple_vars() {
        let mut env = HashMap::new();
        env.insert("HOST".to_owned(), "localhost".to_owned());
        env.insert("PORT".to_owned(), "5432".to_owned());
        let resolver = EnvResolver::new(&env);
        let result = resolver.resolve("$HOST:${PORT}").unwrap();
        assert_eq!(result, "localhost:5432");
    }

    #[test]
    fn test_resolve_missing_var() {
        let env = HashMap::new();
        let resolver = EnvResolver::new(&env);
        let result = resolver.resolve("$MISSING");
        assert!(result.is_err());
    }

    #[test]
    fn test_resolve_escaped_dollar() {
        let mut env = HashMap::new();
        env.insert("FOO".to_owned(), "bar".to_owned());
        let resolver = EnvResolver::new(&env);
        let result = resolver.resolve("$$FOO").unwrap();
        assert_eq!(result, "$FOO");
    }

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
}
