//! Reading one file of a repository through a host's API (GIT-020).
//!
//! A form that sets a deployment up from a repository asks for a file of it
//! to find out what the repository holds: a compose file, an `.env.example`
//! or a Dockerfile. Only a text file no larger than [`MAX_FILE_BYTES`] is
//! read back.

use base64::Engine as _;

use crate::error::ProviderError;
use crate::token_refresh::percent_encode;

/// The most a file may hold to be read back. A larger one is no file a form
/// looks at.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;

/// A file of a repository, as its host's API answered it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryFile {
    /// The path that was asked for.
    pub path: String,
    /// The content of the file.
    pub content: String,
}

/// A path as it goes into the path of a request: each segment encoded on its
/// own, so that the slashes stay separators.
pub(crate) fn path_of(path: &str) -> String {
    path.split('/').map(percent_encode).collect::<Vec<_>>().join("/")
}

/// Read the file out of a host's answer where the host encodes the content
/// in base64, as GitHub, GitLab and Gitea do.
///
/// `path` is the path that was asked for. A path that is a directory, or
/// anything else than a file, is [`ProviderError::NotFound`], and so is an
/// answer that is not one object, which is how GitHub answers a directory.
/// A file the host gives no content of is [`ProviderError::TooLarge`]: that
/// is what each of the three answers for a file past the size it carries.
pub(crate) fn from_base64(
    provider: &str,
    path: &str,
    answer: &serde_json::Value,
) -> Result<RepositoryFile, ProviderError> {
    let missing =
        |what: String| ProviderError::NotFound { provider: provider.to_owned(), resource: what };
    let Some(object) = answer.as_object() else {
        return Err(missing(format!("{path} (a directory)")));
    };
    if let Some(kind) = object.get("type").and_then(|kind| kind.as_str())
        && kind != "file"
    {
        return Err(missing(format!("{path} (a {kind}, not a file)")));
    }
    let content = object.get("content").and_then(|content| content.as_str());
    let encoded = object.get("encoding").and_then(|encoding| encoding.as_str()) == Some("base64");
    let bytes = match (content, encoded) {
        (Some(content), true) => base64::engine::general_purpose::STANDARD
            .decode(content.bytes().filter(|byte| !byte.is_ascii_whitespace()).collect::<Vec<u8>>())
            .map_err(|error| ProviderError::Parse {
                provider: provider.to_owned(),
                reason: format!("the content of {path} is not valid base64: {error}"),
            })?,
        (Some(content), false) => content.bytes().collect(),
        (None, _) => {
            return Err(ProviderError::TooLarge {
                provider: provider.to_owned(),
                resource: format!(
                    "{path}: {provider} gives no content of a file past the size it carries"
                ),
            });
        }
    };
    as_text(provider, path, bytes)
}

/// Read the file out of a host's answer where the host answers the content
/// as it is, as Bitbucket does.
pub(crate) fn from_text(
    provider: &str,
    path: &str,
    bytes: Vec<u8>,
) -> Result<RepositoryFile, ProviderError> {
    as_text(provider, path, bytes)
}

/// A file read back as text, within [`MAX_FILE_BYTES`].
fn as_text(provider: &str, path: &str, bytes: Vec<u8>) -> Result<RepositoryFile, ProviderError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(ProviderError::TooLarge {
            provider: provider.to_owned(),
            resource: path.to_owned(),
        });
    }
    let content = String::from_utf8(bytes).map_err(|_| ProviderError::NotText {
        provider: provider.to_owned(),
        resource: path.to_owned(),
    })?;
    Ok(RepositoryFile { path: path.to_owned(), content })
}
