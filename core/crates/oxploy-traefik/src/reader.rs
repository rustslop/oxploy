//! Configuration file reader and directory listing.
//!
//! Provides functions to read a single dynamic config YAML file and to list
//! all config files within a directory.

#![allow(clippy::missing_errors_doc, clippy::unnested_or_patterns)]

use std::path::Path;

use tracing::{debug, instrument};

use crate::TraefikDynamicConfig;

use crate::error::TraefikError;

/// Read and deserialize a [`TraefikDynamicConfig`] from a YAML file.
///
/// Returns an error if the file does not exist, cannot be read, or contains
/// invalid YAML.
#[instrument(fields(path = %path.display()))]
pub fn read_config(path: &Path) -> Result<TraefikDynamicConfig, TraefikError> {
    let contents = std::fs::read_to_string(path)?;
    debug!("read {} bytes from {}", contents.len(), path.display());
    let config: TraefikDynamicConfig = serde_yaml::from_str(&contents)?;
    Ok(config)
}

/// Read a raw YAML file as a string without deserializing.
///
/// Useful for opaque config files (e.g., the static `traefik.yml`) that are
/// not represented by [`TraefikDynamicConfig`].
#[instrument(fields(path = %path.display()))]
pub fn read_raw_config(path: &Path) -> Result<String, TraefikError> {
    let contents = std::fs::read_to_string(path)?;
    debug!("read {} bytes from {}", contents.len(), path.display());
    Ok(contents)
}

/// List all `.yml` / `.yaml` config files in `dir`.
///
/// Returns file paths sorted lexicographically.  Does not recurse into
/// subdirectories.
#[instrument(fields(dir = %dir.display()))]
pub fn list_configs(dir: &Path) -> Result<Vec<std::path::PathBuf>, TraefikError> {
    if !dir.is_dir() {
        return Err(TraefikError::path_error(dir, "not a directory"));
    }

    let mut entries: Vec<std::path::PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if path.is_file() {
                match path.extension().and_then(|ext| ext.to_str()) {
                    Some("yml") | Some("yaml") => Some(path),
                    _ => None,
                }
            } else {
                None
            }
        })
        .collect();

    entries.sort();
    debug!("found {} config files in {}", entries.len(), dir.display());
    Ok(entries)
}

/// Check whether a configuration file exists at the given path.
#[must_use]
pub fn config_exists(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::writer::write_raw_config;

    #[test]
    fn read_valid_config() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("valid.yml");

        let config = TraefikDynamicConfig::default();
        let yaml = serde_yaml::to_string(&config).unwrap();
        std::fs::write(&path, &yaml).unwrap();

        let read_back = read_config(&path).unwrap();
        assert_eq!(
            serde_yaml::to_string(&read_back).unwrap(),
            serde_yaml::to_string(&config).unwrap()
        );
    }

    #[test]
    fn read_missing_file_errors() {
        let result = read_config(Path::new("/tmp/oxploy-missing-12345.yml"));
        assert!(result.is_err());
    }

    #[test]
    fn list_configs_finds_yml_files() {
        let dir = tempfile::tempdir().unwrap();

        write_raw_config(&dir.path().join("a.yml"), b"").unwrap();
        write_raw_config(&dir.path().join("b.yaml"), b"").unwrap();
        std::fs::write(dir.path().join("c.txt"), "").unwrap();
        std::fs::create_dir(dir.path().join("subdir")).unwrap();

        let files = list_configs(dir.path()).unwrap();
        assert_eq!(files.len(), 2);
        assert!(files[0].ends_with("a.yml"));
        assert!(files[1].ends_with("b.yaml"));
    }

    #[test]
    fn list_configs_nonexistent_dir_errors() {
        let result = list_configs(Path::new("/tmp/oxploy-no-such-dir-12345"));
        assert!(result.is_err());
    }

    #[test]
    fn config_exists_check() {
        let dir = tempfile::tempdir().unwrap();
        let exists_path = dir.path().join("yes.yml");
        let missing_path = dir.path().join("no.yml");

        std::fs::write(&exists_path, "").unwrap();

        assert!(config_exists(&exists_path));
        assert!(!config_exists(&missing_path));
    }
}
