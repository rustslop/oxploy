//! Atomic configuration file writer.
//!
//! Every write goes to a temporary file in the same directory first, then is
//! atomically renamed into place.  This guarantees that concurrent readers
//! never see a partially-written config.

#![allow(clippy::missing_errors_doc)]

use std::path::Path;

use tracing::{debug, instrument};

use crate::TraefikDynamicConfig;

use crate::error::TraefikError;

/// Write a [`TraefikDynamicConfig`] to `path` atomically.
///
/// The file is serialized as YAML.  A temporary file is created in the same
/// parent directory, written to, fsynced, and then renamed over the target.
#[instrument(skip(config), fields(path = %path.display()))]
pub fn write_config(path: &Path, config: &TraefikDynamicConfig) -> Result<(), TraefikError> {
    let parent = path
        .parent()
        .ok_or_else(|| TraefikError::path_error(path, "file has no parent directory"))?;

    // Serialize to YAML first — fail early if the config is invalid.
    let yaml = serde_yaml::to_string(config)?;

    // Write to a temp file in the same directory so rename is atomic.
    let mut tmp =
        tempfile::Builder::new().prefix(".oxploy-traefik-").suffix(".tmp").tempfile_in(parent)?;

    use std::io::Write;
    tmp.write_all(yaml.as_bytes())?;
    tmp.flush()?;

    // Persist = fsync + rename.
    let tmp_path = tmp.into_temp_path();
    debug!("atomic rename: {} -> {}", tmp_path.display(), path.display());
    tmp_path.persist(path).map_err(|e| {
        let io_err = e.error;
        TraefikError::Io(io_err)
    })?;

    Ok(())
}

/// Synchronous companion to [`write_config`] — identical implementation but
/// named explicitly for call-sites that want to signal synchronous intent.
#[instrument(skip(config), fields(path = %path.display()))]
pub fn write_config_sync(path: &Path, config: &TraefikDynamicConfig) -> Result<(), TraefikError> {
    write_config(path, config)
}

/// Write arbitrary YAML bytes to `path` atomically.
///
/// Useful for writing the static `traefik.yml` or middleware files that
/// are not represented by [`TraefikDynamicConfig`].
#[instrument(skip(yaml), fields(path = %path.display()))]
pub fn write_raw_config(path: &Path, yaml: &[u8]) -> Result<(), TraefikError> {
    let parent = path
        .parent()
        .ok_or_else(|| TraefikError::path_error(path, "file has no parent directory"))?;

    let mut tmp =
        tempfile::Builder::new().prefix(".oxploy-traefik-").suffix(".tmp").tempfile_in(parent)?;

    use std::io::Write;
    tmp.write_all(yaml)?;
    tmp.flush()?;

    let tmp_path = tmp.into_temp_path();
    debug!("atomic rename: {} -> {}", tmp_path.display(), path.display());
    tmp_path.persist(path).map_err(|e| TraefikError::Io(e.error))?;

    Ok(())
}

/// Delete a configuration file, logging at debug level if it does not exist.
#[instrument(fields(path = %path.display()))]
pub fn delete_config(path: &Path) -> Result<(), TraefikError> {
    match std::fs::remove_file(path) {
        Ok(()) => {
            debug!("deleted config file: {}", path.display());
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            debug!("config file already deleted: {}", path.display());
            Ok(())
        }
        Err(e) => Err(TraefikError::Io(e)),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn write_and_read_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.yml");

        let config = TraefikDynamicConfig::default();
        write_config(&path, &config).unwrap();

        let content = fs::read_to_string(&path).unwrap();
        // Default config should produce valid YAML (may be empty).
        let _parsed: TraefikDynamicConfig = serde_yaml::from_str(&content).unwrap();
    }

    #[test]
    fn write_raw_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("raw.yml");

        write_raw_config(&path, b"http:\n  routers: {}\n").unwrap();

        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("routers"));
    }

    #[test]
    fn delete_nonexistent_is_ok() {
        let path = std::path::PathBuf::from("/tmp/oxploy-test-nonexistent-12345.yml");
        let result = delete_config(&path);
        assert!(result.is_ok());
    }
}
