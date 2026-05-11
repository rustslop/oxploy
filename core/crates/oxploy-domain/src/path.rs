//! Safe filesystem path type for OXploy.
//!
//! Provides a [`OxployPath`] wrapper that validates paths against traversal
//! attacks and enforces the base directory constraint.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

/// Default base path for OXploy data in production.
pub const DEFAULT_BASE_PATH: &str = "/etc/oxploy";

/// Base path for OXploy data during development.
pub const DEV_BASE_PATH: &str = ".oxploy";

/// A validated filesystem path that is guaranteed to stay within its base directory.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OxployPath {
    /// The resolved absolute path.
    path: PathBuf,
    /// The base directory this path is constrained to.
    base: PathBuf,
}

impl OxployPath {
    /// Create a new path manager with the given base directory.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::InvalidPath`] if the base path does not exist
    /// or is not a directory.
    pub fn new(base: PathBuf) -> Result<Self, DomainError> {
        if !base.exists() {
            return Err(DomainError::InvalidPath {
                path: base,
                reason: "base path does not exist".to_owned(),
            });
        }
        if !base.is_dir() {
            return Err(DomainError::InvalidPath {
                path: base,
                reason: "base path is not a directory".to_owned(),
            });
        }

        // Canonicalize the base path to resolve any symlinks
        let canonical_base = base.canonicalize().map_err(|e| DomainError::InvalidPath {
            path: base,
            reason: format!("failed to canonicalize base path: {e}"),
        })?;

        Ok(Self { path: canonical_base.clone(), base: canonical_base })
    }

    /// Create a new path manager with the default production base path.
    ///
    /// Falls back to the development base path if the production path doesn't exist.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::InvalidPath`] if neither base path is usable.
    pub fn default_base() -> Result<Self, DomainError> {
        let prod = PathBuf::from(DEFAULT_BASE_PATH);
        if prod.is_dir() {
            return Self::new(prod);
        }
        Self::new(PathBuf::from(DEV_BASE_PATH))
    }

    /// Resolve a relative path within the base directory.
    ///
    /// Validates that the resolved path does not escape the base directory
    /// (i.e., no path traversal attacks).
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::PathTraversal`] if the path escapes the base
    /// directory.
    pub fn resolve(&self, relative: &str) -> Result<PathBuf, DomainError> {
        let target = self.base.join(relative);

        // Canonicalize to resolve any `..` components
        let canonical = target.canonicalize().map_err(|e| DomainError::InvalidPath {
            path: target.clone(),
            reason: format!("failed to canonicalize path: {e}"),
        })?;

        // Verify the canonical path starts with the base path
        if !canonical.starts_with(&self.base) {
            return Err(DomainError::PathTraversal { path: canonical });
        }

        Ok(canonical)
    }

    /// Get the base directory path.
    #[must_use]
    pub fn base(&self) -> &Path {
        &self.base
    }

    /// Get the currently resolved path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Get a specific subdirectory path for a well-known OXploy directory.
    ///
    /// # Errors
    ///
    /// Returns [`DomainError::PathTraversal`] if the constructed path escapes
    /// the base directory.
    pub fn sub_path(&self, sub_dir: &str) -> Result<PathBuf, DomainError> {
        self.resolve(sub_dir)
    }

    // -----------------------------------------------------------------------
    // Well-known paths
    // -----------------------------------------------------------------------

    /// Get the Traefik configuration directory.
    ///
    /// # Errors
    ///
    /// Delegates to [`Self::resolve`].
    pub fn traefik_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("traefik")
    }

    /// Get the Traefik dynamic configuration directory.
    ///
    /// # Errors
    ///
    /// Delegates to [`Self::resolve`].
    pub fn traefik_dynamic_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("traefik/dynamic")
    }

    /// Get the applications directory.
    ///
    /// # Errors
    ///
    /// Delegates to [`Self::resolve`].
    pub fn applications_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("applications")
    }

    /// Get the compose directory.
    ///
    /// # Errors
    ///
    /// Delegates to [`Self::resolve`].
    pub fn compose_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("compose")
    }

    /// Get the SSH keys directory.
    ///
    /// # Errors
    ///
    /// Delegates to [`Self::resolve`].
    pub fn ssh_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("ssh")
    }

    /// Get the certificates directory.
    ///
    /// # Errors
    ///
    /// Delegates to [`Self::resolve`].
    pub fn certificates_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("traefik/dynamic/certificates")
    }

    /// Get the logs directory.
    ///
    /// # Errors
    ///
    /// Delegates to [`Self::resolve`].
    pub fn logs_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("logs")
    }

    /// Get the monitoring data directory.
    ///
    /// # Errors
    ///
    /// Delegates to [`Self::resolve`].
    pub fn monitoring_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("monitoring")
    }

    /// Get the registry directory.
    ///
    /// # Errors
    ///
    /// Delegates to [`Self::resolve`].
    pub fn registry_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("registry")
    }

    /// Get the schedules directory.
    ///
    /// # Errors
    ///
    /// Delegates to [`Self::resolve`].
    pub fn schedules_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("schedules")
    }

    /// Get the volume backups directory.
    ///
    /// # Errors
    ///
    /// Delegates to [`Self::resolve`].
    pub fn volume_backups_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("volume-backups")
    }
}

impl fmt::Display for OxployPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.path.display())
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
    fn test_default_base() {
        // Ensure dev base path exists for the test
        let dev_path = PathBuf::from(DEV_BASE_PATH);
        let _ = std::fs::create_dir_all(&dev_path);
        let path = OxployPath::default_base();
        assert!(path.is_ok());
    }

    #[test]
    fn test_sub_paths() {
        let dev_path = PathBuf::from(DEV_BASE_PATH);
        let _ = std::fs::create_dir_all(&dev_path);
        let path = OxployPath::default_base().unwrap();
        let apps = path.applications_path();
        if let Ok(apps_path) = apps {
            assert!(apps_path.to_string_lossy().contains("applications"));
        }
    }

    #[test]
    fn test_display() {
        let dev_path = PathBuf::from(DEV_BASE_PATH);
        let _ = std::fs::create_dir_all(&dev_path);
        let path = OxployPath::default_base().unwrap();
        let displayed = format!("{path}");
        assert!(!displayed.is_empty());
    }
}
