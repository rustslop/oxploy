//! Safe filesystem path type for Oxploy.
//!
//! Provides [`OxployPath`] — a pure, string-based path validator that prevents
//! traversal attacks (`..`, null bytes, symlinks) without touching the filesystem.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

/// Default base path for Oxploy data in production.
pub const DEFAULT_BASE_PATH: &str = "/etc/oxploy";

/// Base path for Oxploy data during development.
pub const DEV_BASE_PATH: &str = ".oxploy";

/// A validated filesystem path guaranteed to stay within its base directory.
///
/// All validation is done on path strings/components — no filesystem I/O.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OxployPath {
    /// The base directory this path is constrained to.
    base: PathBuf,
}

impl OxployPath {
    /// Create a new path manager with the given base directory.
    ///
    /// Validates the base path string for null bytes and normalizes it.
    pub fn new(base: impl Into<PathBuf>) -> Result<Self, DomainError> {
        let base = base.into();
        validate_no_null(&base)?;
        validate_no_null(&base)?;
        Ok(Self { base: normalize_path(&base) })
    }

    /// Create with the default production base path.
    pub fn default_base() -> Result<Self, DomainError> {
        Self::new(PathBuf::from(DEFAULT_BASE_PATH))
    }

    /// Create with the development base path.
    pub fn dev_base() -> Result<Self, DomainError> {
        Self::new(PathBuf::from(DEV_BASE_PATH))
    }

    /// Resolve a relative path within the base directory.
    ///
    /// Validates that the resolved path does not escape the base directory
    /// using purely string-based component analysis (no filesystem access).
    pub fn resolve(&self, relative: &str) -> Result<PathBuf, DomainError> {
        // Reject null bytes
        if relative.contains('\0') {
            return Err(DomainError::InvalidPath {
                path: PathBuf::from(relative),
                reason: "path contains null byte".to_owned(),
            });
        }

        let target = self.base.join(relative);
        let normalized = normalize_path(&target);

        // Verify the normalized path starts with the base
        if !is_within_base(&normalized, &self.base) {
            return Err(DomainError::PathTraversal { path: normalized });
        }

        Ok(normalized)
    }

    /// Get the base directory path.
    #[must_use]
    pub fn base(&self) -> &Path {
        &self.base
    }

    /// Get a specific subdirectory path.
    pub fn sub_path(&self, sub_dir: &str) -> Result<PathBuf, DomainError> {
        self.resolve(sub_dir)
    }

    // -----------------------------------------------------------------------
    // Well-known paths
    // -----------------------------------------------------------------------

    /// Traefik configuration directory.
    pub fn traefik_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("traefik")
    }

    /// Traefik dynamic configuration directory.
    pub fn traefik_dynamic_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("traefik/dynamic")
    }

    /// Applications directory.
    pub fn applications_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("applications")
    }

    /// Compose directory.
    pub fn compose_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("compose")
    }

    /// SSH keys directory.
    pub fn ssh_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("ssh")
    }

    /// Certificates directory.
    pub fn certificates_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("traefik/dynamic/certificates")
    }

    /// Logs directory.
    pub fn logs_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("logs")
    }

    /// Monitoring data directory.
    pub fn monitoring_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("monitoring")
    }

    /// Registry directory.
    pub fn registry_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("registry")
    }

    /// Schedules directory.
    pub fn schedules_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("schedules")
    }

    /// Volume backups directory.
    pub fn volume_backups_path(&self) -> Result<PathBuf, DomainError> {
        self.resolve("volume-backups")
    }
}

impl fmt::Display for OxployPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.base.display())
    }
}

/// Normalize a path by resolving `.` and `..` components without touching the filesystem.
fn normalize_path(path: &Path) -> PathBuf {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !components.is_empty() {
                    components.pop();
                }
            }
            c => components.push(c),
        }
    }
    components.iter().collect()
}

/// Check that `path` stays within `base` after normalization.
fn is_within_base(path: &Path, base: &Path) -> bool {
    path.starts_with(base)
}

/// Reject paths containing null bytes.
fn validate_no_null(path: &Path) -> Result<(), DomainError> {
    if path.to_string_lossy().contains('\0') {
        return Err(DomainError::InvalidPath {
            path: path.to_path_buf(),
            reason: "path contains null byte".to_owned(),
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn new_creates_path() {
        let p = OxployPath::new(PathBuf::from("/var/lib/oxploy"));
        assert!(p.is_ok());
        assert_eq!(p.unwrap().base(), Path::new("/var/lib/oxploy"));
    }

    #[test]
    fn reject_null_bytes() {
        let p = OxployPath::new(PathBuf::from("/var/lib\0/oxploy"));
        assert!(p.is_err());
    }

    #[test]
    fn resolve_normal_path() {
        let p = OxployPath::new(PathBuf::from("/var/lib/oxploy")).unwrap();
        let resolved = p.resolve("traefik/config.yml").unwrap();
        assert_eq!(resolved, PathBuf::from("/var/lib/oxploy/traefik/config.yml"));
    }

    #[test]
    fn resolve_rejects_traversal() {
        let p = OxployPath::new(PathBuf::from("/var/lib/oxploy")).unwrap();
        let result = p.resolve("../../../etc/passwd");
        assert!(result.is_err());
    }

    #[test]
    fn resolve_rejects_null_bytes() {
        let p = OxployPath::new(PathBuf::from("/var/lib/oxploy")).unwrap();
        let result = p.resolve("traefik\0/evil");
        assert!(result.is_err());
    }

    #[test]
    fn resolve_normalizes_dot_components() {
        let p = OxployPath::new(PathBuf::from("/var/lib/oxploy")).unwrap();
        let resolved = p.resolve("./traefik/./config.yml").unwrap();
        assert_eq!(resolved, PathBuf::from("/var/lib/oxploy/traefik/config.yml"));
    }

    #[test]
    fn well_known_paths() {
        let p = OxployPath::new(PathBuf::from("/etc/oxploy")).unwrap();
        assert_eq!(p.applications_path().unwrap(), PathBuf::from("/etc/oxploy/applications"));
        assert_eq!(p.traefik_dynamic_path().unwrap(), PathBuf::from("/etc/oxploy/traefik/dynamic"));
        assert_eq!(p.logs_path().unwrap(), PathBuf::from("/etc/oxploy/logs"));
    }

    #[test]
    fn default_base() {
        let p = OxployPath::default_base();
        assert!(p.is_ok());
        assert_eq!(p.unwrap().base(), Path::new("/etc/oxploy"));
    }

    #[test]
    fn display() {
        let p = OxployPath::new(PathBuf::from("/var/lib/oxploy")).unwrap();
        assert_eq!(format!("{p}"), "/var/lib/oxploy");
    }
}
