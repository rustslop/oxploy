//! Maps to: dokploy/packages/server/src/utils/docker/types.ts (BuildType)
//!          + dokploy build dispatch logic
//!
//! Build type enum with zero-cost dispatch. Each variant maps to a specific
//! build strategy. Per CLAUDE.md §Architecture: `BuildType` is the closed set;
//! the matched enum dispatches statically (no `Box<dyn>`).

use serde::{Deserialize, Serialize};

/// How an application should be built from source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BuildType {
    /// Build using a Dockerfile found in the repository.
    Dockerfile,
    /// Build using Heroku buildpacks.
    HerokuBuildpacks,
    /// Build using Paketo buildpacks.
    PaketoBuildpacks,
    /// Build using Nixpacks.
    Nixpacks,
    /// Serve a static directory (no build step).
    Static,
    /// Build using Railpack.
    Railpack,
}

impl BuildType {
    /// Returns the Dockerfile-like build command prefix for this build type.
    ///
    /// Used to construct the build command in deployment pipelines.
    pub fn build_command_prefix(self) -> &'static str {
        match self {
            Self::Dockerfile => "docker build",
            Self::Nixpacks => "nixpacks build",
            Self::Railpack => "railpack build",
            Self::HerokuBuildpacks => "pack build",
            Self::PaketoBuildpacks => "pack build",
            Self::Static => "",
        }
    }

    /// Whether this build type requires a Dockerfile.
    pub fn requires_dockerfile(self) -> bool {
        matches!(self, Self::Dockerfile)
    }

    /// Whether this build type uses buildpacks (Heroku or Paketo).
    pub fn is_buildpack(self) -> bool {
        matches!(self, Self::HerokuBuildpacks | Self::PaketoBuildpacks)
    }

    /// Whether this build type is a static site (no build step needed).
    pub fn is_static(self) -> bool {
        matches!(self, Self::Static)
    }

    /// Whether this build type needs a `build_path` context directory.
    pub fn needs_build_path(self) -> bool {
        !matches!(self, Self::Static)
    }

    /// Default build type for new applications.
    pub fn default_for_new() -> Self {
        Self::Nixpacks
    }

    /// All build type variants for iteration.
    pub const fn all() -> &'static [BuildType] {
        &[
            Self::Dockerfile,
            Self::HerokuBuildpacks,
            Self::PaketoBuildpacks,
            Self::Nixpacks,
            Self::Static,
            Self::Railpack,
        ]
    }
}

impl std::fmt::Display for BuildType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            Self::Dockerfile => "dockerfile",
            Self::HerokuBuildpacks => "heroku_buildpacks",
            Self::PaketoBuildpacks => "paketo_buildpacks",
            Self::Nixpacks => "nixpacks",
            Self::Static => "static",
            Self::Railpack => "railpack",
        };
        write!(f, "{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_type_dispatch() {
        assert!(BuildType::Dockerfile.requires_dockerfile());
        assert!(!BuildType::Nixpacks.requires_dockerfile());
        assert!(BuildType::HerokuBuildpacks.is_buildpack());
        assert!(BuildType::PaketoBuildpacks.is_buildpack());
        assert!(!BuildType::Dockerfile.is_buildpack());
        assert!(BuildType::Static.is_static());
        assert!(!BuildType::Nixpacks.is_static());
    }

    #[test]
    fn test_build_command_prefix() {
        assert_eq!(BuildType::Dockerfile.build_command_prefix(), "docker build");
        assert_eq!(BuildType::Nixpacks.build_command_prefix(), "nixpacks build");
        assert_eq!(BuildType::Static.build_command_prefix(), "");
    }

    #[test]
    fn test_needs_build_path() {
        assert!(BuildType::Dockerfile.needs_build_path());
        assert!(BuildType::Nixpacks.needs_build_path());
        assert!(!BuildType::Static.needs_build_path());
    }

    #[test]
    fn test_default_for_new() {
        assert_eq!(BuildType::default_for_new(), BuildType::Nixpacks);
    }

    #[test]
    fn test_all_variants() {
        assert_eq!(BuildType::all().len(), 6);
    }

    #[test]
    fn test_display() {
        assert_eq!(BuildType::Dockerfile.to_string(), "dockerfile");
        assert_eq!(BuildType::HerokuBuildpacks.to_string(), "heroku_buildpacks");
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn test_serde_roundtrip() {
        for bt in BuildType::all() {
            let json = serde_json::to_string(bt).unwrap();
            let parsed: BuildType = serde_json::from_str(&json).unwrap();
            assert_eq!(*bt, parsed);
        }
    }
}
