//! Versions of the proxy: the tag of the image its container runs and the
//! version Traefik reports for itself (PRX-011).

use std::path::Path;

use serde::{Deserialize, Serialize};
use utoipa::{PartialSchema, ToSchema};

/// The repositories Docker Hub serves the official Traefik image under.
pub const OFFICIAL_REPOSITORIES: [&str; 4] =
    ["traefik", "library/traefik", "docker.io/traefik", "docker.io/library/traefik"];

/// One `major.minor.patch` version. A tag that does not name all three, such
/// as `v3` or `latest`, has no version: it moves with every release.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProxyVersion {
    /// The major number.
    pub major: u64,
    /// The minor number.
    pub minor: u64,
    /// The patch number.
    pub patch: u64,
}

impl ProxyVersion {
    /// `3.7.16` or `v3.7.16`, and nothing else.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        let mut parts = text.split('.');
        let major = parts.next()?;
        let minor = parts.next()?;
        let patch = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        let number = |part: &str| {
            (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                .then(|| part.parse().ok())?
        };
        Some(Self { major: number(major)?, minor: number(minor)?, patch: number(patch)? })
    }

    /// The tag of the official image that runs this version.
    #[must_use]
    pub fn image(&self) -> String {
        format!("traefik:v{self}")
    }
}

impl std::fmt::Display for ProxyVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl std::str::FromStr for ProxyVersion {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
            .ok_or_else(|| format!("'{text}' is not a version such as 3.7.16 or v3.7.16"))
    }
}

impl From<ProxyVersion> for String {
    fn from(version: ProxyVersion) -> Self {
        version.to_string()
    }
}

impl TryFrom<String> for ProxyVersion {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl Serialize for ProxyVersion {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for ProxyVersion {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?.parse().map_err(serde::de::Error::custom)
    }
}

impl PartialSchema for ProxyVersion {
    fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
        utoipa::openapi::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::Type::String)
            .into()
    }
}

impl ToSchema for ProxyVersion {}

/// The file, under the Traefik config dir of a server, that records the
/// image an upgrade installed there (PRX-011).
pub const IMAGE_FILE: &str = "image.env";

/// The key [`IMAGE_FILE`] holds the image under.
pub const IMAGE_KEY: &str = "OXPLOY_TRAEFIK_IMAGE";

/// The image an upgrade recorded under the Traefik config dir `traefik_dir`.
#[must_use]
pub fn recorded_image(traefik_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(traefik_dir.join(IMAGE_FILE)).ok()?;
    recorded_image_in(&raw)
}

/// The image an upgrade recorded, as the lines of [`IMAGE_FILE`] hold it: for
/// a caller that read the file on a server it is not on (PRX-025).
#[must_use]
pub fn recorded_image_in(raw: &str) -> Option<String> {
    raw.lines()
        .filter_map(|line| line.split_once('='))
        .find(|(key, _)| key.trim() == IMAGE_KEY)
        .map(|(_, value)| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

/// The image the proxy is made from when no upgrade recorded one:
/// `v{TRAEFIK_VERSION}` when that variable pins a version, else the floating
/// `v3` tag.
#[must_use]
pub fn default_image() -> String {
    std::env::var("TRAEFIK_VERSION")
        .ok()
        .map_or_else(|| "traefik:v3".to_owned(), |version| format!("traefik:v{}", version.trim()))
}

/// The image the proxy container of a host is made from again: what an
/// upgrade recorded under `traefik_dir`, else [`default_image`].
#[must_use]
pub fn proxy_image(traefik_dir: &Path) -> String {
    recorded_image(traefik_dir).unwrap_or_else(default_image)
}

/// An image reference split into its repository and its tag. A Swarm service
/// names its image with a digest, which goes with the tag part.
#[must_use]
pub fn split_image(image: &str) -> (String, Option<String>) {
    let reference = image.split('@').next().unwrap_or_default();
    match reference.rfind(':') {
        // A colon followed by a slash is a registry port, not a tag.
        Some(colon) if !reference[colon..].contains('/') => {
            (reference[..colon].to_owned(), Some(reference[colon + 1..].to_owned()))
        }
        _ => (reference.to_owned(), None),
    }
}

/// Whether the image comes from the official Traefik repositories.
#[must_use]
pub fn is_official_image(image: &str) -> bool {
    OFFICIAL_REPOSITORIES.contains(&split_image(image).0.as_str())
}

/// The version an image reference names, when its tag names one.
#[must_use]
pub fn image_version(image: &str) -> Option<ProxyVersion> {
    ProxyVersion::parse(&split_image(image).1?)
}

/// The version in what `traefik version` prints.
#[must_use]
pub fn version_from_cli_output(output: &str) -> Option<ProxyVersion> {
    output
        .lines()
        .find_map(|line| line.trim().strip_prefix("Version:").and_then(ProxyVersion::parse))
}

/// Where the running version stands against the recommended one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum VersionStatus {
    /// No proxy container of ours runs on the server.
    NotFound,
    /// The container runs an image that is not the official one.
    Custom,
    /// A version could not be read, so the two cannot be compared.
    Unknown,
    /// The running version is older than the recommended one.
    Outdated,
    /// The running version is the recommended one.
    UpToDate,
    /// The running version is newer than the recommended one.
    Newer,
}

impl VersionStatus {
    /// Classify `current` against `recommended`. `official` says whether the
    /// image comes from the official repositories; without a container there
    /// is nothing to classify.
    #[must_use]
    pub fn classify(
        current: Option<ProxyVersion>,
        recommended: Option<ProxyVersion>,
        official: bool,
    ) -> Self {
        if !official {
            return Self::Custom;
        }
        match (current, recommended) {
            (Some(current), Some(recommended)) if current < recommended => Self::Outdated,
            (Some(current), Some(recommended)) if current > recommended => Self::Newer,
            (Some(_), Some(_)) => Self::UpToDate,
            _ => Self::Unknown,
        }
    }
}
