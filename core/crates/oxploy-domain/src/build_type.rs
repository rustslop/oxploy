//! Maps to: dokploy/packages/server/src/utils/docker/types.ts (BuildType)
//!          + dokploy build dispatch logic
//!
//! Build type enum with zero-cost dispatch. Each variant maps to a specific
//! build strategy. Per CLAUDE.md §Architecture: `BuildType` is the closed set;
//! the matched enum dispatches statically (no `Box<dyn>`).

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// How an application should be built from source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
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
    #[must_use]
    pub fn build_command_prefix(self) -> &'static str {
        match self {
            Self::Dockerfile => "docker build",
            Self::Nixpacks => "nixpacks build",
            Self::Railpack => "railpack build",
            Self::HerokuBuildpacks | Self::PaketoBuildpacks => "pack build",
            Self::Static => "",
        }
    }

    /// Whether this build type requires a Dockerfile.
    #[must_use]
    pub fn requires_dockerfile(self) -> bool {
        matches!(self, Self::Dockerfile)
    }

    /// Whether this build type uses buildpacks (Heroku or Paketo).
    #[must_use]
    pub fn is_buildpack(self) -> bool {
        matches!(self, Self::HerokuBuildpacks | Self::PaketoBuildpacks)
    }

    /// Whether this build type is a static site (no build step needed).
    #[must_use]
    pub fn is_static(self) -> bool {
        matches!(self, Self::Static)
    }

    /// Whether this build type needs a `build_path` context directory.
    #[must_use]
    pub fn needs_build_path(self) -> bool {
        !matches!(self, Self::Static)
    }

    /// The RAM the host that runs this builder needs, as its authors
    /// document it. Railpack's floor is the 4 GB Pier documents. No floor is
    /// documented for the other builders, so they have none: nothing is
    /// claimed of them, and no host is called too small for them.
    #[must_use]
    pub const fn min_host_memory_bytes(self) -> Option<u64> {
        const GIB: u64 = 1024 * 1024 * 1024;
        match self {
            Self::Railpack => Some(4 * GIB),
            _ => None,
        }
    }

    /// The builder's name as a build log writes it.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Dockerfile => "Dockerfile",
            Self::Nixpacks => "Nixpacks",
            Self::Railpack => "Railpack",
            Self::HerokuBuildpacks => "Heroku buildpack",
            Self::PaketoBuildpacks => "Paketo buildpack",
            Self::Static => "static",
        }
    }

    /// Default build type for new applications.
    #[must_use]
    pub fn default_for_new() -> Self {
        Self::Nixpacks
    }

    /// All build type variants for iteration.
    pub const fn all() -> &'static [Self] {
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
#[allow(clippy::unwrap_used, clippy::clone_on_copy)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // Dispatch predicates
    // -----------------------------------------------------------------------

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
    fn test_requires_dockerfile_exhaustive() {
        for bt in BuildType::all() {
            assert_eq!(
                bt.requires_dockerfile(),
                *bt == BuildType::Dockerfile,
                "{bt:?} should match Dockerfile-only rule"
            );
        }
    }

    #[test]
    fn test_is_buildpack_exhaustive() {
        for bt in BuildType::all() {
            assert_eq!(
                bt.is_buildpack(),
                matches!(bt, BuildType::HerokuBuildpacks | BuildType::PaketoBuildpacks),
                "{bt:?} buildpack predicate mismatch"
            );
        }
    }

    #[test]
    fn test_is_static_exhaustive() {
        for bt in BuildType::all() {
            assert_eq!(
                bt.is_static(),
                *bt == BuildType::Static,
                "{bt:?} static predicate mismatch"
            );
        }
    }

    #[test]
    fn test_needs_build_path_exhaustive() {
        for bt in BuildType::all() {
            assert_eq!(
                bt.needs_build_path(),
                !bt.is_static(),
                "{bt:?} needs_build_path should be the inverse of is_static"
            );
        }
    }

    // -----------------------------------------------------------------------
    // build_command_prefix
    // -----------------------------------------------------------------------

    #[test]
    fn test_build_command_prefix() {
        assert_eq!(BuildType::Dockerfile.build_command_prefix(), "docker build");
        assert_eq!(BuildType::Nixpacks.build_command_prefix(), "nixpacks build");
        assert_eq!(BuildType::Static.build_command_prefix(), "");
    }

    #[test]
    fn test_build_command_prefix_exhaustive() {
        let expected = [
            (BuildType::Dockerfile, "docker build"),
            (BuildType::HerokuBuildpacks, "pack build"),
            (BuildType::PaketoBuildpacks, "pack build"),
            (BuildType::Nixpacks, "nixpacks build"),
            (BuildType::Static, ""),
            (BuildType::Railpack, "railpack build"),
        ];
        for (bt, prefix) in &expected {
            assert_eq!(
                bt.build_command_prefix(),
                *prefix,
                "build_command_prefix mismatch for {bt:?}"
            );
        }
    }

    #[test]
    fn test_build_command_prefix_is_static_str() {
        // Static should return empty string, all others should be non-empty
        for bt in BuildType::all() {
            if bt.is_static() {
                assert!(bt.build_command_prefix().is_empty(), "{bt:?} should have empty prefix");
            } else {
                assert!(
                    !bt.build_command_prefix().is_empty(),
                    "{bt:?} should have non-empty prefix"
                );
            }
        }
    }

    // -----------------------------------------------------------------------
    // needs_build_path
    // -----------------------------------------------------------------------

    #[test]
    fn test_needs_build_path() {
        assert!(BuildType::Dockerfile.needs_build_path());
        assert!(BuildType::Nixpacks.needs_build_path());
        assert!(!BuildType::Static.needs_build_path());
    }

    // -----------------------------------------------------------------------
    // default_for_new
    // -----------------------------------------------------------------------

    #[test]
    fn test_default_for_new() {
        assert_eq!(BuildType::default_for_new(), BuildType::Nixpacks);
    }

    // -----------------------------------------------------------------------
    // all()
    // -----------------------------------------------------------------------

    #[test]
    fn test_all_variants() {
        assert_eq!(BuildType::all().len(), 6);
    }

    #[test]
    fn test_all_contains_no_duplicates() {
        let mut seen = std::collections::HashSet::new();
        for bt in BuildType::all() {
            assert!(seen.insert(*bt), "duplicate variant in all(): {bt:?}");
        }
    }

    #[test]
    fn test_all_contains_default_for_new() {
        assert!(
            BuildType::all().contains(&BuildType::default_for_new()),
            "all() should contain the default variant"
        );
    }

    // -----------------------------------------------------------------------
    // Display
    // -----------------------------------------------------------------------

    #[test]
    fn test_display() {
        assert_eq!(BuildType::Dockerfile.to_string(), "dockerfile");
        assert_eq!(BuildType::HerokuBuildpacks.to_string(), "heroku_buildpacks");
    }

    #[test]
    fn test_display_exhaustive() {
        let expected = [
            (BuildType::Dockerfile, "dockerfile"),
            (BuildType::HerokuBuildpacks, "heroku_buildpacks"),
            (BuildType::PaketoBuildpacks, "paketo_buildpacks"),
            (BuildType::Nixpacks, "nixpacks"),
            (BuildType::Static, "static"),
            (BuildType::Railpack, "railpack"),
        ];
        for (bt, name) in &expected {
            assert_eq!(bt.to_string(), *name, "Display mismatch for {bt:?}");
        }
    }

    // -----------------------------------------------------------------------
    // Serde roundtrip
    // -----------------------------------------------------------------------

    #[allow(clippy::unwrap_used)]
    #[test]
    fn test_serde_roundtrip() {
        for bt in BuildType::all() {
            let json = serde_json::to_string(bt).unwrap();
            let parsed: BuildType = serde_json::from_str(&json).unwrap();
            assert_eq!(*bt, parsed, "serde roundtrip failed for {bt:?}");
        }
    }

    #[allow(clippy::unwrap_used)]
    #[test]
    fn test_serde_snake_case() {
        // serde(rename_all = "snake_case") should produce snake_case JSON keys
        let json = serde_json::to_string(&BuildType::HerokuBuildpacks).unwrap();
        assert_eq!(json, "\"heroku_buildpacks\"");

        let json = serde_json::to_string(&BuildType::Dockerfile).unwrap();
        assert_eq!(json, "\"dockerfile\"");
    }

    #[test]
    fn test_serde_rejects_unknown_variant() {
        let result = serde_json::from_str::<BuildType>("\"unknown_build_type\"");
        assert!(result.is_err(), "should reject unknown build type variant");
    }

    // -----------------------------------------------------------------------
    // Traits: Copy, Clone, Eq, Hash
    // -----------------------------------------------------------------------

    #[test]
    fn test_copy_clone() {
        let a = BuildType::Nixpacks;
        let b = a; // Copy
        let c = a.clone();
        assert_eq!(a, b);
        assert_eq!(a, c);
    }

    #[test]
    fn test_hash_consistency() {
        use std::collections::HashMap;
        let mut map = HashMap::new();
        for bt in BuildType::all() {
            map.insert(*bt, bt.to_string());
        }
        // All six variants should be stored
        assert_eq!(map.len(), 6);
        assert_eq!(map.get(&BuildType::Static).unwrap(), "static");
    }

    #[test]
    fn test_partial_eq_reflexive() {
        for bt in BuildType::all() {
            assert_eq!(*bt, *bt);
        }
    }

    #[test]
    fn test_partial_eq_symmetric_and_transitive() {
        let a = BuildType::Dockerfile;
        let b = BuildType::Dockerfile;
        let c = BuildType::Nixpacks;
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(b, c);
    }

    // -----------------------------------------------------------------------
    // Debug
    // -----------------------------------------------------------------------

    #[test]
    fn test_debug_format() {
        let debug = format!("{:?}", BuildType::Dockerfile);
        assert!(debug.contains("Dockerfile"), "Debug output should contain variant name: {debug}");
    }

    // -----------------------------------------------------------------------
    // proptest: serde roundtrip for arbitrary JSON-serializable inputs
    // -----------------------------------------------------------------------

    #[test]
    fn test_proptest_serde_roundtrip_all_variants() {
        // Manually exercise the roundtrip for each variant to prove the
        // serde boundary works for every discriminant. In a real proptest
        // integration you would use `proptest::proptest!` to fuzz the
        // JSON deserialization, but since BuildType is a closed enum we
        // only need to verify each known variant.
        for bt in BuildType::all() {
            let json = serde_json::to_string(bt).unwrap();
            let back: BuildType = serde_json::from_str(&json).unwrap();
            assert_eq!(*bt, back);
        }
    }
}
