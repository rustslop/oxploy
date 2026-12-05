//! Emergency export (BAK-024): a password-protected zip, written as a stream.
//!
//! The archive holds the environment variables and the database dumps of a
//! scope, and a `manifest.json` that says of everything the export set out to
//! put in whether it is in the archive and, when it is not, why.
//!
//! Every entry is encrypted with the WinZip AES extension, AE-2 with AES-256:
//! 7-Zip, WinZip, `bsdtar` and the archive tools of current desktops open it
//! with the password. The zip is written through any [`std::io::Write`]
//! without seeking, so its bytes can go from memory into an HTTP response
//! body and no file is ever made.
//!
//! A stream cannot be rewritten, so the manifest is the last entry of the
//! archive, and a dump that fails halfway stays in it as the bytes that were
//! written before the failure, marked `failed` in the manifest.

#![allow(missing_docs)]

use std::io::Write;

use serde::Serialize;
use thiserror::Error;
use zip::write::{SimpleFileOptions, StreamWriter};
use zip::{AesMode, CompressionMethod, ZipWriter};

/// The name of the manifest in the archive.
pub const MANIFEST_NAME: &str = "manifest.json";

/// What the `format` field of the manifest says.
pub const MANIFEST_FORMAT: &str = "oxploy-export-v1";

/// Errors of an export archive.
#[derive(Debug, Error)]
pub enum ExportError {
    /// The archive could not be written to where it goes.
    #[error("the export archive could not be written: {0}")]
    Write(#[from] std::io::Error),

    /// The zip could not be built.
    #[error("the export archive could not be built: {0}")]
    Zip(#[from] zip::result::ZipError),

    /// Bytes of a dump were handed over with no dump open.
    #[error("no dump is open in the export archive")]
    NoOpenDump,
}

/// What an entry of the archive holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// The environment variables of a resource.
    Env,
    /// The dump of a database.
    DatabaseDump,
}

/// How one thing the export set out to put in the archive ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryStatus {
    /// It is in the archive.
    Included,
    /// It was not tried, by a rule the manifest gives.
    Skipped,
    /// It was tried and did not end well.
    Failed,
}

/// One line of the manifest.
#[derive(Debug, Clone, Serialize)]
pub struct ManifestEntry {
    /// Where the thing is in the archive, or would have been.
    pub path: String,
    /// What it is.
    pub kind: EntryKind,
    /// What it belongs to, as `postgres 'payments' (database 'orders')`.
    pub resource: String,
    /// How it ended.
    pub status: EntryStatus,
    /// How many bytes it holds, when it is in the archive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// Why it is not in the archive, when it is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What was exported.
#[derive(Debug, Clone, Serialize)]
pub struct ManifestScope {
    /// `application`, `compose`, `project` or `server`.
    pub kind: String,
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
}

/// The manifest of an export, the last entry of the archive.
#[derive(Debug, Clone, Serialize)]
pub struct ExportManifest {
    /// [`MANIFEST_FORMAT`].
    pub format: &'static str,
    /// When the archive was started, as RFC 3339.
    pub created_at: String,
    /// What was exported.
    pub scope: ManifestScope,
    /// One line for everything the export set out to put in, in the order of the archive.
    pub entries: Vec<ManifestEntry>,
}

/// The password-protected archive of an export, written as a stream to `W`.
pub struct ExportZip<W: Write> {
    zip: ZipWriter<StreamWriter<W>>,
    password: String,
    manifest: ExportManifest,
    open: Option<String>,
}

impl<W: Write> std::fmt::Debug for ExportZip<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportZip")
            .field("scope", &self.manifest.scope)
            .field("entries", &self.manifest.entries.len())
            .finish_non_exhaustive()
    }
}

impl<W: Write> ExportZip<W> {
    /// Start an archive of `scope`, encrypted with `password`.
    #[must_use]
    pub fn new(writer: W, password: String, scope: ManifestScope) -> Self {
        let manifest = ExportManifest {
            format: MANIFEST_FORMAT,
            created_at: chrono::Utc::now().to_rfc3339(),
            scope,
            entries: Vec::new(),
        };
        Self {
            // A dump's size is not known before it ends, and one can pass 4 GiB.
            zip: ZipWriter::new_stream(writer).set_auto_large_file(),
            password,
            manifest,
            open: None,
        }
    }

    /// The manifest as it stands.
    #[must_use]
    pub fn manifest(&self) -> &ExportManifest {
        &self.manifest
    }

    /// Start an entry encrypted with the password.
    fn start(&mut self, path: &str) -> Result<(), ExportError> {
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .with_aes_encryption(AesMode::Aes256, &self.password);
        self.zip.start_file(path, options)?;
        self.open = Some(path.to_owned());
        Ok(())
    }

    /// Close the open entry and write its line in the manifest.
    fn close(
        &mut self,
        kind: EntryKind,
        path: &str,
        resource: &str,
        status: EntryStatus,
        bytes: Option<u64>,
        reason: Option<String>,
    ) {
        self.open = None;
        self.manifest.entries.push(ManifestEntry {
            path: path.to_owned(),
            kind,
            resource: resource.to_owned(),
            status,
            bytes,
            reason,
        });
    }

    /// Put the environment `env` of `resource` at `path`. With no environment
    /// set, the manifest says that instead and the archive gets no entry.
    pub fn add_env(
        &mut self,
        path: &str,
        resource: &str,
        env: Option<&str>,
    ) -> Result<(), ExportError> {
        let Some(env) = env.filter(|env| !env.trim().is_empty()) else {
            self.skipped(EntryKind::Env, path, resource, "no environment variables are set");
            return Ok(());
        };
        self.start(path)?;
        self.zip.write_all(env.as_bytes())?;
        let bytes = u64::try_from(env.len()).unwrap_or(u64::MAX);
        self.close(EntryKind::Env, path, resource, EntryStatus::Included, Some(bytes), None);
        Ok(())
    }

    /// Start the entry of a dump at `path`: what is handed to [`Self::write_dump`] goes into it
    /// until [`Self::dump_done`] or [`Self::dump_failed`].
    pub fn begin_dump(&mut self, path: &str) -> Result<(), ExportError> {
        self.start(path)
    }

    /// Put the next bytes of the open dump into the archive.
    pub fn write_dump(&mut self, bytes: &[u8]) -> Result<(), ExportError> {
        if self.open.is_none() {
            return Err(ExportError::NoOpenDump);
        }
        self.zip.write_all(bytes)?;
        Ok(())
    }

    /// The open dump ended well and holds `bytes` bytes.
    pub fn dump_done(&mut self, path: &str, resource: &str, bytes: u64) -> Result<(), ExportError> {
        self.close(
            EntryKind::DatabaseDump,
            path,
            resource,
            EntryStatus::Included,
            Some(bytes),
            None,
        );
        Ok(())
    }

    /// The open dump went wrong: what was written of it stays in the archive, and the manifest
    /// says why.
    pub fn dump_failed(
        &mut self,
        path: &str,
        resource: &str,
        reason: String,
    ) -> Result<(), ExportError> {
        self.close(
            EntryKind::DatabaseDump,
            path,
            resource,
            EntryStatus::Failed,
            None,
            Some(reason),
        );
        Ok(())
    }

    /// Say in the manifest that the thing at `path` was not put in the archive, and why.
    pub fn skipped(
        &mut self,
        kind: EntryKind,
        path: &str,
        resource: &str,
        reason: impl Into<String>,
    ) {
        self.close(kind, path, resource, EntryStatus::Skipped, None, Some(reason.into()));
    }

    /// Finish the archive: the manifest goes in last, encrypted as every other entry, and the
    /// writer is given back.
    pub fn finish(mut self) -> Result<W, ExportError> {
        let manifest = serde_json::to_string_pretty(&self.manifest).map_err(|e| {
            std::io::Error::other(format!("the manifest could not be written: {e}"))
        })?;
        self.start(MANIFEST_NAME)?;
        self.zip.write_all(manifest.as_bytes())?;
        self.open = None;
        Ok(self.zip.finish()?.into_inner())
    }
}
