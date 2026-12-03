//! Image update checks for image-based applications (APP-020, P05.S11).
//!
//! What an application's update mode can be, and how its image reference
//! splits into the registry, the repository and the tag a check asks about.
//! Pure logic with no I/O.

use std::fmt;

/// The registry Docker Hub serves the v2 API on, for an image with no host.
pub const DOCKER_HUB_REGISTRY_URL: &str = "https://registry-1.docker.io";

/// The repository namespace Docker Hub gives an image with no namespace.
const DOCKER_HUB_DEFAULT_NAMESPACE: &str = "library";

/// The tag an image reference without one means.
pub const DEFAULT_IMAGE_TAG: &str = "latest";

/// What Oxploy does when the tag of an application's image points at a new
/// digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageUpdateMode {
    /// Never check the registry.
    Off,
    /// Tell the channels subscribed to the image-update event, and deploy
    /// nothing.
    Notify,
    /// Tell the channels and put a deploy of the application on the queue.
    Redeploy,
}

impl ImageUpdateMode {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Notify => "notify",
            Self::Redeploy => "redeploy",
        }
    }

    /// Whether a check of this application is wanted at all.
    #[must_use]
    pub const fn checks(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Whether a new digest puts a deploy on the queue.
    #[must_use]
    pub const fn redeploys(self) -> bool {
        matches!(self, Self::Redeploy)
    }
}

impl fmt::Display for ImageUpdateMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The mode a stored value or a request names, or `None` for a blank value.
///
/// # Errors
///
/// The value is not `off`, `notify` or `redeploy`.
pub fn parse_image_update_mode(raw: &str) -> Result<Option<ImageUpdateMode>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed {
        "off" => Ok(Some(ImageUpdateMode::Off)),
        "notify" => Ok(Some(ImageUpdateMode::Notify)),
        "redeploy" => Ok(Some(ImageUpdateMode::Redeploy)),
        other => Err(format!("image_update_mode must be off, notify or redeploy, not '{other}'")),
    }
}

/// An image reference split the way a registry check needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageReference {
    /// The repository path as the registry names it: `library/nginx` or
    /// `user/app` on Docker Hub, `app` on `localhost:5000/app`.
    pub repository: String,
    /// The tag, `latest` when the reference has none.
    pub tag: String,
    /// The name the daemon holds the image under, without the tag: what
    /// `inspect_image` and the image's `RepoDigests` are keyed by.
    pub local_name: String,
    /// The registry host, `None` for Docker Hub.
    pub host: Option<String>,
}

impl ImageReference {
    /// The base URL of the registry's v2 API: Docker Hub's for an image with
    /// no host, `http://` for a loopback host and `https://` for the rest.
    #[must_use]
    pub fn registry_url(&self) -> String {
        match &self.host {
            None => DOCKER_HUB_REGISTRY_URL.to_owned(),
            Some(host) if is_loopback_host(host) => format!("http://{host}"),
            Some(host) => format!("https://{host}"),
        }
    }

    /// The name the daemon holds the image under, with its tag.
    #[must_use]
    pub fn local_name_with_tag(&self) -> String {
        format!("{}:{}", self.local_name, self.tag)
    }
}

/// Whether a registry host is on this machine, where registries run without
/// TLS: `localhost`, a loopback address, each with a port.
#[must_use]
pub fn is_loopback_host(host: &str) -> bool {
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    name == "localhost" || name == "127.0.0.1" || name == "::1" || name == "[::1]"
}

/// The outcome of splitting an image reference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageReferenceParse {
    /// A tag that a registry can be asked about.
    Tagged(ImageReference),
    /// A digest: `repo@sha256:...` names one image for good, so there is
    /// nothing newer to find.
    Pinned,
}

/// Split an image reference into what a registry check asks about.
///
/// # Errors
///
/// The reference is blank.
pub fn split_image_reference(image: &str) -> Result<ImageReferenceParse, ImageReferenceError> {
    let image = image.trim();
    if image.is_empty() {
        return Err(ImageReferenceError::Blank);
    }
    if image.contains('@') {
        return Ok(ImageReferenceParse::Pinned);
    }
    let (without_tag, tag) = match image.rfind(':') {
        Some(colon) if !image[colon..].contains('/') => {
            (&image[..colon], image[colon + 1..].to_owned())
        }
        _ => (image, DEFAULT_IMAGE_TAG.to_owned()),
    };
    let (host, path) = match without_tag.split_once('/') {
        Some((first, rest))
            if first.contains('.') || first.contains(':') || first == "localhost" =>
        {
            (Some(first.to_owned()), rest)
        }
        _ => (None, without_tag),
    };
    let repository = match host {
        Some(_) => path.to_owned(),
        None if path.contains('/') => path.to_owned(),
        None => format!("{DOCKER_HUB_DEFAULT_NAMESPACE}/{path}"),
    };
    Ok(ImageReferenceParse::Tagged(ImageReference {
        repository,
        tag,
        local_name: without_tag.to_owned(),
        host,
    }))
}

/// Why an image reference cannot be checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageReferenceError {
    /// The reference is blank.
    Blank,
}

impl fmt::Display for ImageReferenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Blank => write!(f, "the image is not set"),
        }
    }
}

impl std::error::Error for ImageReferenceError {}

/// Whether a check found a newer image, given what the registry has now and
/// what the application last knew.
///
/// A stored digest is the word of record: it is what the last check saw,
/// whatever became of the deploy it started. Without one, the image on the
/// application's server is the baseline, and an application whose server
/// holds no such image has nothing running to update.
#[must_use]
pub fn update_found(registry_digest: &str, stored: Option<&str>, local: Option<&str>) -> bool {
    match (stored, local) {
        (Some(stored), _) => registry_digest != stored,
        (None, Some(local)) => registry_digest != local,
        (None, None) => false,
    }
}

/// The digest the daemon records for an image, out of its `RepoDigests`
/// entries (`repo@sha256:...`): the one under `local_name`, or the first.
#[must_use]
pub fn local_image_digest<'a>(repo_digests: &'a [String], local_name: &str) -> Option<&'a str> {
    let mut entries = repo_digests.iter().map(String::as_str);
    let prefix = format!("{local_name}@");
    let under_name = entries.clone().find(|entry| entry.starts_with(&prefix));
    under_name
        .or_else(|| entries.next())
        .and_then(|entry| entry.split_once('@'))
        .map(|(_, digest)| digest)
        .filter(|digest| digest.contains(':'))
}
