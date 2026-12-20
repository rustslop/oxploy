//! A build as its own resource (BLD-019, BLD-020, BLD-021, P05.S13).
//!
//! A [`BuildSpec`] says what a run builds and with which builder, and
//! [`TagRules`] says under which tags the result is pushed. Both are plain
//! data: validating them and computing the tags of a version are pure, and
//! nothing here does I/O. The `build` row, the job that runs it and the push
//! are in `oxploy_jobs::build_resource`.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::BuildType;

/// The most platforms one build may name.
pub const MAX_PLATFORMS: usize = 8;

/// The largest a version part may be.
const MAX_VERSION_PART: i64 = 999_999;

/// Where the files a build starts from come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BuildSourceType {
    /// A Dockerfile written on the build, built with no clone.
    Dockerfile,
    /// A Git repository, cloned for each run.
    Git,
}

/// What a run builds and with which builder.
///
/// The builder options are those of an application's build. The Git options
/// are the clone's: a shallow clone is the default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct BuildSpec {
    /// Which builder runs the build.
    pub build_type: BuildType,
    /// Where the files come from.
    pub source_type: BuildSourceType,
    /// The repository of a Git source: an `https://`, `http://` or `git@`
    /// URL.
    pub repository: Option<String>,
    /// The branch of a Git source; the repository's default when unset.
    pub branch: Option<String>,
    /// A directory inside the repository to build from.
    pub build_path: Option<String>,
    /// The SSH key cloned with, for a private repository.
    pub ssh_key_id: Option<String>,
    /// The Dockerfile of a `dockerfile` source, written as it is.
    pub dockerfile_content: Option<String>,
    /// The Dockerfile of a Git source, relative to the build directory.
    pub dockerfile: Option<String>,
    /// The stage a Dockerfile build stops at.
    pub docker_build_stage: Option<String>,
    /// The Docker build context, relative to the repository.
    pub docker_context_path: Option<String>,
    /// Build arguments, as the application's column keeps them: a JSON list
    /// of `[name, value]` pairs.
    pub build_args: Option<String>,
    /// Build secrets, in the same form as the build arguments.
    pub build_secrets: Option<String>,
    /// Environment variables, as the application's `env` column keeps them.
    pub env: Option<String>,
    /// Build with no cache.
    pub clean_cache: bool,
    /// Verbose builder output.
    pub is_debug_enabled: bool,
    /// Write a `.env` file into the build context.
    pub create_env_file: bool,
    /// Pass the commit built as `SOURCE_COMMIT`.
    pub include_source_commit_in_build: bool,
    /// Inject an `ARG` line per build argument after each `FROM`.
    pub inject_build_args_to_dockerfile: bool,
    /// The Railpack frontend version of a Railpack build.
    pub railpack_version: Option<String>,
    /// The Heroku builder version of a Heroku buildpack build.
    pub heroku_version: Option<String>,
    /// The install command override for Nixpacks and Railpack.
    pub install_command: Option<String>,
    /// The build command override for Nixpacks and Railpack.
    pub build_command: Option<String>,
    /// The start command override for Nixpacks and Railpack.
    pub start_command: Option<String>,
    /// The server image of a static build.
    pub static_image: Option<String>,
    /// The nginx configuration of a static build.
    pub custom_nginx_configuration: Option<String>,
    /// The directory a static build serves.
    pub publish_directory: Option<String>,
    /// Whether a static build is a single-page application.
    pub is_static_spa: bool,
    /// Clone only the newest commit.
    pub shallow_clone: bool,
    /// Replace Git LFS pointers with their files.
    pub lfs: bool,
    /// Clone with submodules.
    pub submodules: bool,
}

impl Default for BuildSpec {
    fn default() -> Self {
        Self {
            build_type: BuildType::Dockerfile,
            source_type: BuildSourceType::Git,
            repository: None,
            branch: None,
            build_path: None,
            ssh_key_id: None,
            dockerfile_content: None,
            dockerfile: None,
            docker_build_stage: None,
            docker_context_path: None,
            build_args: None,
            build_secrets: None,
            env: None,
            clean_cache: false,
            is_debug_enabled: false,
            create_env_file: false,
            include_source_commit_in_build: false,
            inject_build_args_to_dockerfile: true,
            railpack_version: None,
            heroku_version: None,
            install_command: None,
            build_command: None,
            start_command: None,
            static_image: None,
            custom_nginx_configuration: None,
            publish_directory: None,
            is_static_spa: false,
            shallow_clone: true,
            lfs: false,
            submodules: false,
        }
    }
}

/// How the image of a version is tagged (BLD-020).
///
/// Every version has its full tag, `1.2.3`: it is what a deployment that
/// follows the build deploys. The switches say which rolling tags are pushed
/// next to it, and `image_tag` is a postfix added to each of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
pub struct TagRules {
    /// The major version.
    pub version_major: i64,
    /// The minor version.
    pub version_minor: i64,
    /// The patch version.
    pub version_patch: i64,
    /// Add one to the patch version at the start of each run.
    pub auto_increment: bool,
    /// Also push the `1.2` and `1` tags of the version.
    pub include_version_tags: bool,
    /// Also push `latest`.
    pub include_latest_tag: bool,
    /// Also push the short hash of the commit built.
    pub include_commit_tag: bool,
    /// A postfix added to every tag, as `aarch64` gives `1.2.3-aarch64`.
    pub image_tag: Option<String>,
}

impl Default for TagRules {
    fn default() -> Self {
        Self {
            version_major: 0,
            version_minor: 0,
            version_patch: 0,
            auto_increment: true,
            include_version_tags: true,
            include_latest_tag: true,
            include_commit_tag: true,
            image_tag: None,
        }
    }
}

impl TagRules {
    /// The tag postfix, when one is set.
    #[must_use]
    pub fn postfix(&self) -> Option<&str> {
        self.image_tag.as_deref().map(str::trim).filter(|t| !t.is_empty())
    }
}

/// A version of a build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Version {
    /// The major version.
    pub major: i64,
    /// The minor version.
    pub minor: i64,
    /// The patch version.
    pub patch: i64,
}

impl Version {
    /// `major.minor.patch`.
    #[must_use]
    pub fn as_str(&self) -> String {
        format!("{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// Why a build was refused. The message is what the API answers with.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct BuildError(pub String);

/// A whole build as it is written: what it builds, how it is tagged, for
/// which platforms, and whether a registry is set to push to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildDefinition<'a> {
    /// The build's name. It is its image name when none is set, and it names
    /// the directory its runs log to.
    pub name: &'a str,
    /// What a run builds.
    pub spec: &'a BuildSpec,
    /// How the result is tagged.
    pub rules: &'a TagRules,
    /// The platforms of a multi-platform build; one or none for a build that
    /// runs where the daemon runs.
    pub platforms: &'a [String],
    /// The image name, when the build's name is not used.
    pub image_name: Option<&'a str>,
    /// Whether a registry is set.
    pub has_registry: bool,
}

/// The builders that run `docker build` themselves and so can build for
/// several platforms through Buildx.
fn builds_with_buildx(build_type: BuildType) -> bool {
    matches!(build_type, BuildType::Dockerfile | BuildType::Static | BuildType::Railpack)
}

impl BuildSpec {
    /// The name of the builder, as the API spells it.
    #[must_use]
    pub fn build_type_name(&self) -> String {
        match self.build_type {
            BuildType::Dockerfile => "dockerfile".to_owned(),
            BuildType::Nixpacks => "nixpacks".to_owned(),
            BuildType::Static => "static".to_owned(),
            BuildType::Railpack => "railpack".to_owned(),
            BuildType::HerokuBuildpacks => "heroku_buildpacks".to_owned(),
            BuildType::PaketoBuildpacks => "paketo_buildpacks".to_owned(),
        }
    }
}

/// Refuse a build that cannot run: a builder that cannot do what is asked of
/// it, a source with a part missing, a name or a version that is not one.
pub fn validate_build(build: &BuildDefinition<'_>) -> Result<(), BuildError> {
    let BuildDefinition { name, spec, rules, platforms, image_name, has_registry } = *build;
    let supported = matches!(
        spec.build_type,
        BuildType::Dockerfile
            | BuildType::Nixpacks
            | BuildType::Static
            | BuildType::Railpack
            | BuildType::HerokuBuildpacks
            | BuildType::PaketoBuildpacks
    );
    if !supported {
        return Err(BuildError(format!(
            "build_type: {} has no builder here",
            spec.build_type_name()
        )));
    }
    if let Err(reason) = valid_image_name(name.trim()) {
        return Err(BuildError(format!("name {reason}")));
    }
    if let Some(image_name) = image_name.map(str::trim).filter(|n| !n.is_empty())
        && let Err(reason) = valid_image_name(image_name)
    {
        return Err(BuildError(format!("image_name {reason}")));
    }
    for (what, part) in [
        ("version_major", rules.version_major),
        ("version_minor", rules.version_minor),
        ("version_patch", rules.version_patch),
    ] {
        if !(0..=MAX_VERSION_PART).contains(&part) {
            return Err(BuildError(format!("{what} must be between 0 and {MAX_VERSION_PART}")));
        }
    }
    if let Some(postfix) = rules.postfix()
        && let Err(reason) = valid_tag(postfix)
    {
        return Err(BuildError(format!("image_tag {reason}")));
    }
    match spec.source_type {
        BuildSourceType::Dockerfile => {
            if spec.dockerfile_content.as_deref().map_or_default(str::trim).is_empty() {
                return Err(BuildError(
                    "dockerfile_content: a dockerfile source needs the Dockerfile".to_owned(),
                ));
            }
            if spec.build_type == BuildType::Static {
                return Err(BuildError(
                    "source_type: a static build serves files, so it needs a git source".to_owned(),
                ));
            }
        }
        BuildSourceType::Git => {
            let repository = spec.repository.as_deref().map_or_default(str::trim);
            if !["https://", "http://", "git@"].iter().any(|s| repository.starts_with(s)) {
                return Err(BuildError(
                    "repository: a git source needs an https://, http:// or git@ URL".to_owned(),
                ));
            }
        }
    }
    if platforms.len() > 1 {
        if !builds_with_buildx(spec.build_type) {
            return Err(BuildError(format!(
                "platforms: the {} builder cannot build for several platforms; the dockerfile, \
                 static and railpack builders can",
                spec.build_type_name()
            )));
        }
        if !has_registry {
            return Err(BuildError(
                "platforms: an image for several platforms is pushed as it builds, so it needs \
                 a registry"
                    .to_owned(),
            ));
        }
    }
    Ok(())
}

/// A tag as Docker accepts one: letters, digits, `_`, `.` and `-`, starting
/// with a letter or a digit, at most 127 characters.
fn valid_tag(tag: &str) -> Result<(), &'static str> {
    const REASON: &str = "must be a Docker tag: letters, digits, '_', '.' and '-', starting with \
                          a letter or a digit, at most 127 characters";
    let valid = (1..=127).contains(&tag.len())
        && tag.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-');
    if valid { Ok(()) } else { Err(REASON) }
}

/// An image repository name: `my-app`, `team/my-app` or
/// `registry.host:5000/team/my-app`, and so a build's name too. Empty is not
/// one.
fn valid_image_name(name: &str) -> Result<(), &'static str> {
    const REASON: &str = "must be an image name such as my-app or team/my-app: lowercase letters \
                          and digits, with '.', '_' or '-' between them";
    let part = |part: &str| {
        !part.is_empty()
            && !part.starts_with(['.', '-', '_'])
            && !part.ends_with(['.', '-', '_'])
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
    };
    // The first part may be a registry host, with a port.
    let host = |host: &str| match host.split_once(':') {
        None => part(host),
        Some((host, port_text)) => {
            part(host) && !port_text.is_empty() && port_text.chars().all(|c| c.is_ascii_digit())
        }
    };
    let mut parts = name.split('/');
    let first = parts.next().unwrap_or_default();
    let first_ok = if parts.clone().next().is_some() { host(first) } else { part(first) };
    if first_ok && parts.all(part) { Ok(()) } else { Err(REASON) }
}

/// The platforms of a build, as `linux/amd64` and `linux/arm64/v8` are
/// written: `os/arch`, with an optional variant. Order is kept, a platform
/// named twice is named once, and case does not matter.
pub fn parse_platforms(raw: &[String]) -> Result<Vec<String>, BuildError> {
    let mut platforms = Vec::with_capacity(raw.len());
    for platform in raw {
        let platform = platform.trim().to_ascii_lowercase();
        let part = |part: &str| {
            !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        };
        let parts: Vec<&str> = platform.split('/').collect();
        let well_formed = match parts.as_slice() {
            [os, arch] => part(os) && part(arch),
            [os, arch, variant] => part(os) && part(arch) && part(variant),
            _ => false,
        };
        if !well_formed {
            return Err(BuildError(format!(
                "platforms: {platform:?} is not written as os/arch, as linux/amd64 is"
            )));
        }
        if !platforms.contains(&platform) {
            platforms.push(platform);
        }
    }
    if platforms.len() > MAX_PLATFORMS {
        return Err(BuildError(format!("platforms: a build names at most {MAX_PLATFORMS}")));
    }
    Ok(platforms)
}

/// The tags of `version`, its full tag first.
///
/// With the postfix `aarch64`, the version `1.2.3` and the commit `a6b8c9d`:
/// `1.2.3-aarch64`, then as the switches say `1.2-aarch64`, `1-aarch64`,
/// `a6b8c9d-aarch64`, `latest-aarch64`, and the postfix on its own,
/// `aarch64`. A commit tag is made only when a commit is known, so a build
/// of a Dockerfile source has none.
#[must_use]
pub fn image_tags(rules: &TagRules, version: Version, commit: Option<&str>) -> Vec<String> {
    let postfix = rules.postfix();
    let mut tags = vec![with_postfix(&version.as_str(), postfix)];
    if rules.include_version_tags {
        tags.push(with_postfix(&format!("{}.{}", version.major, version.minor), postfix));
        tags.push(with_postfix(&version.major.to_string(), postfix));
    }
    if rules.include_commit_tag
        && let Some(commit) = commit.map(str::trim).filter(|c| !c.is_empty())
    {
        tags.push(with_postfix(&commit.chars().take(7).collect::<String>(), postfix));
    }
    if rules.include_latest_tag {
        tags.push(with_postfix("latest", postfix));
    }
    if let Some(postfix) = postfix {
        tags.push(postfix.to_owned());
    }
    tags
}

fn with_postfix(tag: &str, postfix: Option<&str>) -> String {
    postfix.map_or_else(|| tag.to_owned(), |postfix| format!("{tag}-{postfix}"))
}
