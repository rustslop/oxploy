mod apply;
mod database;
mod restore;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use apply::{Applied, apply_files};
pub use database::{PanelDatabase, set_panel_database_url};
pub use restore::{RestoreOptions, RestoreReport, restore_instance};

use crate::private_fs;

/// The `format` of a manifest.
pub const FORMAT: &str = "oxploy-instance-backup";

/// The version of the archive layout.
pub const VERSION: u32 = 1;

/// The file in the data directory that holds the data key.
pub const DATA_KEY_FILE: &str = "OXPLOY_DATA_KEY";

/// The directory of the data directory that backups are built in.
pub const WORK_DIR: &str = ".instance-backup";

const MANIFEST: &str = "manifest.json";
const DUMP: &str = "database.dump";
const DATA: &str = "data";
const KEY_ENTRY: &str = "data-key";
const KEY_SCAN_LIMIT: u64 = 1024 * 1024;

/// Why a backup or a restore did not happen.
#[derive(Debug, thiserror::Error)]
pub enum InstanceBackupError {
    /// The archive or the request is not acceptable.
    #[error("{0}")]
    Refused(String),
    /// A file operation failed.
    #[error("{0}")]
    Io(#[from] io::Error),
    /// A database operation failed.
    #[error("{0}")]
    Database(String),
    /// No `pg_dump` on this host can dump the database server.
    #[error("{0}")]
    NoDumpTool(String),
}

fn refused(reason: impl Into<String>) -> InstanceBackupError {
    InstanceBackupError::Refused(reason.into())
}

/// One file of an archive.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileEntry {
    /// The path under the data directory.
    pub path: String,
    /// The size in bytes.
    #[serde(default)]
    pub size: u64,
    /// The SHA-256 of the content.
    #[serde(default)]
    pub sha256: String,
    /// The target, for a link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The bytes of a path that is not UTF-8, in hex; `path` is then only for reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
}

impl FileEntry {
    fn new(path: &Path, size: u64, sha256: String, link: Option<String>) -> Self {
        let raw = path.to_str().is_none().then(|| hex::encode(path.as_os_str().as_encoded_bytes()));
        Self { path: path.to_string_lossy().into_owned(), size, sha256, link, raw }
    }

    fn relative(&self) -> Result<PathBuf, InstanceBackupError> {
        #[cfg(unix)]
        if let Some(raw) = &self.raw {
            use std::os::unix::ffi::OsStringExt as _;
            let bytes = hex::decode(raw)
                .map_err(|_| refused(format!("the manifest misnames {}", self.path)))?;
            return safe_path(Path::new(&std::ffi::OsString::from_vec(bytes)));
        }
        safe_path(Path::new(&self.path))
    }
}

/// What an archive holds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    /// Always [`FORMAT`].
    pub format: String,
    /// The layout version.
    pub version: u32,
    /// The version of the panel that wrote it.
    pub panel_version: String,
    /// When it was written.
    pub created_at: String,
    /// The database dump, unless the database could not be dumped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<FileEntry>,
    /// The files of the data directory.
    pub files: Vec<FileEntry>,
    /// Identifies the data key without revealing it.
    pub data_key_fingerprint: Option<String>,
    /// Whether the archive holds the data key.
    pub includes_data_key: bool,
    /// What is missing from the archive.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// What to write into an archive.
#[derive(Debug, Clone, Default)]
pub struct ArchiveOptions {
    /// The version of the running panel.
    pub panel_version: String,
    /// The data key of the panel.
    pub data_key: Option<String>,
    /// Whether the key goes into the archive.
    pub include_data_key: bool,
    /// Why there is no database dump, when there is none.
    pub missing_database: Option<String>,
}

/// Identifies a data key without revealing it.
#[must_use]
pub fn key_fingerprint(key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"oxploy-data-key:");
    hasher.update(key.trim().to_ascii_lowercase().as_bytes());
    hex::encode(&hasher.finalize()[..8])
}

struct Hashing<R> {
    inner: R,
    hasher: Sha256,
    left: u64,
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let room = usize::try_from(self.left).unwrap_or(usize::MAX).min(buffer.len());
        if room == 0 {
            return Ok(0);
        }
        let mut read = self.inner.read(&mut buffer[..room])?;
        if read == 0 {
            buffer[..room].fill(0);
            read = room;
        }
        self.hasher.update(&buffer[..read]);
        self.left -= read as u64;
        Ok(read)
    }
}

fn hash_file(path: &Path) -> io::Result<(u64, String)> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 65_536];
    let mut size = 0;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok((size, hex::encode(hasher.finalize())));
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
}

fn append_file<W: Write>(
    tar: &mut tar::Builder<W>,
    name: &Path,
    source: File,
    meta: &std::fs::Metadata,
) -> io::Result<(u64, String)> {
    let mut header = tar::Header::new_gnu();
    header.set_metadata(meta);
    header.set_size(meta.len());
    let mut reader = Hashing { inner: source, hasher: Sha256::new(), left: meta.len() };
    tar.append_data(&mut header, name, &mut reader)?;
    Ok((meta.len(), hex::encode(reader.hasher.finalize())))
}

fn append_bytes<W: Write>(tar: &mut tar::Builder<W>, name: &str, bytes: &[u8]) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_size(bytes.len() as u64);
    header.set_mode(0o600);
    header.set_entry_type(tar::EntryType::Regular);
    tar.append_data(&mut header, name, bytes)
}

fn left_out(relative: &Path, include_key: bool) -> bool {
    let Some(name) = relative.file_name() else { return false };
    let mut parts = relative.components();
    let first = parts.next();
    let top = parts.next().is_none();
    let bytes = name.as_encoded_bytes();
    let transient = top
        && (name == "monitoring"
            || name == WORK_DIR
            || bytes.starts_with(b".restore-staging")
            || bytes.starts_with(b"restore-backup-"));
    let own_archives =
        name == "web-server" && first.is_some_and(|d| d.as_os_str() == "local-backups");
    let key = !include_key && (name == DATA_KEY_FILE || name == ".env.oxploy");
    transient || own_archives || key
}

fn holds_key(path: &Path, size: u64, key: Option<&str>) -> io::Result<bool> {
    let Some(key) = key.map(str::trim).filter(|key| key.len() >= 32) else { return Ok(false) };
    if size > KEY_SCAN_LIMIT {
        return Ok(false);
    }
    let bytes = std::fs::read(path)?;
    Ok(bytes.windows(key.len()).any(|window| window.eq_ignore_ascii_case(key.as_bytes())))
}

struct Walk<'a> {
    options: &'a ArchiveOptions,
    files: Vec<FileEntry>,
    warnings: Vec<String>,
}

fn unless_gone<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

impl Walk<'_> {
    fn dir<W: Write>(
        &mut self,
        tar: &mut tar::Builder<W>,
        dir: &Path,
        relative: &Path,
    ) -> Result<(), InstanceBackupError> {
        let Some(entries) = unless_gone(std::fs::read_dir(dir))? else { return Ok(()) };
        let mut entries = entries.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let relative = relative.join(entry.file_name());
            if left_out(&relative, self.options.include_data_key) {
                continue;
            }
            let source = entry.path();
            let Some(meta) = unless_gone(std::fs::symlink_metadata(&source))? else { continue };
            let in_tar = Path::new(DATA).join(&relative);
            if meta.is_dir() {
                let mut header = tar::Header::new_gnu();
                header.set_metadata(&meta);
                header.set_size(0);
                let mut name = in_tar.into_os_string();
                name.push("/");
                tar.append_data(&mut header, PathBuf::from(name), io::empty())?;
                self.dir(tar, &source, &relative)?;
            } else if meta.is_symlink() {
                let Some(target) = unless_gone(std::fs::read_link(&source))? else { continue };
                let mut header = tar::Header::new_gnu();
                header.set_metadata(&meta);
                header.set_size(0);
                tar.append_link(&mut header, &in_tar, &target)?;
                let link = target.to_string_lossy().into_owned();
                self.files.push(FileEntry::new(&relative, 0, String::new(), Some(link)));
            } else if meta.is_file() {
                let key = self.options.data_key.as_deref();
                let holds = !self.options.include_data_key
                    && unless_gone(holds_key(&source, meta.len(), key))?.unwrap_or(false);
                let Some(file) = unless_gone(File::open(&source))? else { continue };
                if !holds {
                    let (size, sha256) = append_file(tar, &in_tar, file, &meta)?;
                    self.files.push(FileEntry::new(&relative, size, sha256, None));
                }
            } else {
                self.warnings.push(format!(
                    "{} is a socket or another special file and is not in the backup",
                    relative.display()
                ));
            }
        }
        Ok(())
    }
}

/// Write the data directory, and the database dump when there is one, as one archive.
pub fn write_archive<W: Write>(
    data_dir: &Path,
    dump: Option<&Path>,
    out: W,
    options: &ArchiveOptions,
) -> Result<Manifest, InstanceBackupError> {
    let mut tar = tar::Builder::new(io::BufWriter::with_capacity(65_536, out));
    let mut walk = Walk { options, files: Vec::new(), warnings: Vec::new() };
    walk.dir(&mut tar, data_dir, Path::new(""))?;
    let database = match dump {
        Some(dump) => {
            let file = File::open(dump)?;
            let meta = file.metadata()?;
            let (size, sha256) = append_file(&mut tar, Path::new(DUMP), file, &meta)?;
            Some(FileEntry::new(Path::new(DUMP), size, sha256, None))
        }
        None => None,
    };
    let key = options.data_key.as_deref().map(str::trim).filter(|key| !key.is_empty());
    let exported = key.filter(|_| options.include_data_key);
    if let Some(key) = exported {
        append_bytes(&mut tar, KEY_ENTRY, key.as_bytes())?;
    }
    let mut warnings = walk.warnings;
    if let Some(reason) = &options.missing_database {
        warnings.push(format!("the database is not in this backup: {reason}"));
    }
    let manifest = Manifest {
        format: FORMAT.to_owned(),
        version: VERSION,
        panel_version: options.panel_version.clone(),
        created_at: chrono::Utc::now().to_rfc3339(),
        database,
        files: walk.files,
        data_key_fingerprint: key.map(key_fingerprint),
        includes_data_key: exported.is_some(),
        warnings,
    };
    let text = serde_json::to_vec_pretty(&manifest).map_err(io::Error::other)?;
    append_bytes(&mut tar, MANIFEST, &text)?;
    tar.into_inner()?.flush()?;
    Ok(manifest)
}

/// An archive that was checked and unpacked.
#[derive(Debug)]
pub struct Unpacked {
    /// The manifest; an archive of an earlier release has none.
    pub manifest: Option<Manifest>,
    /// The files of the data directory.
    pub files: PathBuf,
    /// The database dump.
    pub dump: Option<PathBuf>,
    /// The data key, when the archive holds it.
    pub data_key: Option<String>,
}

fn has_end_marker(archive: &Path) -> io::Result<bool> {
    let mut file = File::open(archive)?;
    let length = file.metadata()?.len();
    if length < 1024 || length % 512 != 0 {
        return Ok(false);
    }
    file.seek(SeekFrom::End(-1024))?;
    let mut end = [0u8; 1024];
    file.read_exact(&mut end)?;
    Ok(end.iter().all(|byte| *byte == 0))
}

fn safe_path(path: &Path) -> Result<PathBuf, InstanceBackupError> {
    let mut safe = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(part) => safe.push(part),
            Component::CurDir => {}
            _ => {
                return Err(refused(format!(
                    "the archive names {} outside of its own tree",
                    path.display()
                )));
            }
        }
    }
    Ok(safe)
}

fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o7777))?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct Owned {
    uid: Option<u32>,
    gid: Option<u32>,
    mode: u32,
}

impl Owned {
    #[cfg(unix)]
    fn of(meta: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt as _;
        Self { uid: Some(meta.uid()), gid: Some(meta.gid()), mode: meta.mode() & 0o7777 }
    }

    fn in_header(header: &tar::Header) -> io::Result<Self> {
        let id = |id: io::Result<u64>| id.ok().and_then(|id| u32::try_from(id).ok());
        Ok(Self { uid: id(header.uid()), gid: id(header.gid()), mode: header.mode()? & 0o7777 })
    }
}

/// Give `path` itself to its owner; `false` when this process may not.
fn set_owner(path: &Path, owner: Owned) -> io::Result<bool> {
    #[cfg(unix)]
    match std::os::unix::fs::lchown(path, owner.uid, owner.gid) {
        Ok(()) => {}
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::InvalidInput
            ) =>
        {
            return Ok(false);
        }
        Err(e) => return Err(e),
    }
    Ok(true)
}

fn set_owner_and_mode(path: &Path, owned: Owned) -> io::Result<()> {
    let given = set_owner(path, owned)?;
    set_mode(path, if given { owned.mode } else { owned.mode & !0o6000 })
}

enum Link {
    Symbolic(PathBuf),
    Hard(PathBuf),
}

fn extract(archive: &Path, into: &Path) -> Result<(), InstanceBackupError> {
    let damaged = |e: io::Error| refused(format!("the archive is damaged: {e}"));
    let mut tar = tar::Archive::new(io::BufReader::new(File::open(archive)?));
    let mut links = Vec::new();
    let mut directories = BTreeMap::new();
    for entry in tar.entries().map_err(damaged)? {
        let mut entry = entry.map_err(damaged)?;
        let path = safe_path(&entry.path().map_err(damaged)?)?;
        if path.as_os_str().is_empty() {
            continue;
        }
        let target = into.join(&path);
        let kind = entry.header().entry_type();
        let owned = Owned::in_header(entry.header()).map_err(damaged)?;
        if kind.is_dir() {
            private_fs::create_dir_all(&target)?;
            directories.insert(target, owned);
            continue;
        }
        if let Some(parent) = target.parent() {
            private_fs::create_dir_all(parent)?;
        }
        if kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse() {
            let size = entry.size();
            let mut file = private_fs::create_file(&target)?;
            let written = io::copy(&mut entry, &mut file).map_err(damaged)?;
            if !kind.is_gnu_sparse() && written != size {
                return Err(refused(format!("the archive ends inside {}", path.display())));
            }
            drop(file);
            set_owner_and_mode(&target, owned)?;
        } else if kind.is_symlink() || kind.is_hard_link() {
            let name = entry
                .link_name()
                .map_err(damaged)?
                .ok_or_else(|| refused(format!("the link {} names nothing", path.display())))?
                .into_owned();
            let link = if kind.is_symlink() {
                Link::Symbolic(name)
            } else {
                Link::Hard(into.join(safe_path(&name)?))
            };
            links.push((target, link, owned));
        } else {
            tracing::warn!(path = %path.display(), "a special file of the archive was skipped");
        }
    }
    for (target, link, owned) in &links {
        if let Link::Hard(source) = link {
            if !std::fs::symlink_metadata(source).is_ok_and(|meta| meta.is_file()) {
                return Err(refused(format!(
                    "the hard link {} names no file of the archive",
                    target.display()
                )));
            }
            std::fs::copy(source, target)?;
            set_owner_and_mode(target, *owned)?;
        }
    }
    for (target, link, owned) in &links {
        if let Link::Symbolic(name) = link {
            #[cfg(unix)]
            std::os::unix::fs::symlink(name, target)?;
            set_owner(target, *owned)?;
        }
    }
    for (directory, owned) in directories.iter().rev() {
        set_owner_and_mode(directory, *owned)?;
    }
    Ok(())
}

fn listed_under(
    root: &Path,
    dir: &Path,
    found: &mut BTreeSet<PathBuf>,
) -> Result<(), InstanceBackupError> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if std::fs::symlink_metadata(&path)?.is_dir() {
            listed_under(root, &path, found)?;
        } else if let Ok(relative) = path.strip_prefix(root) {
            found.insert(relative.to_path_buf());
        }
    }
    Ok(())
}

fn matches_entry(path: &Path, entry: &FileEntry) -> Result<bool, InstanceBackupError> {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return Ok(false) };
    if let Some(link) = &entry.link {
        return Ok(meta.is_symlink() && std::fs::read_link(path)?.to_string_lossy() == *link);
    }
    if !meta.is_file() {
        return Ok(false);
    }
    let (size, sha256) = hash_file(path)?;
    Ok(size == entry.size && sha256 == entry.sha256)
}

fn verify(root: &Path, manifest: &Manifest) -> Result<(), InstanceBackupError> {
    let data = root.join(DATA);
    let mut expected = BTreeSet::new();
    for entry in &manifest.files {
        let relative = entry.relative()?;
        if !matches_entry(&data.join(&relative), entry)? {
            return Err(refused(format!(
                "{} is missing from the archive or differs from its checksum",
                entry.path
            )));
        }
        expected.insert(relative);
    }
    let mut found = BTreeSet::new();
    if data.is_dir() {
        listed_under(&data, &data, &mut found)?;
    }
    if let Some(extra) = found.difference(&expected).next() {
        return Err(refused(format!(
            "the archive holds {}, which its manifest does not list",
            extra.display()
        )));
    }
    let mut known = vec![DATA, MANIFEST, KEY_ENTRY];
    if let Some(database) = &manifest.database {
        let dump = root.join(DUMP);
        if !matches_entry(&dump, database)? {
            return Err(refused("the database dump is missing or differs from its checksum"));
        }
        if !starts_like_a_dump(&dump)? {
            return Err(refused("the database dump is not a pg_dump custom format archive"));
        }
        known.push(DUMP);
    }
    for entry in std::fs::read_dir(root)? {
        let name = entry?.file_name();
        if !known.iter().any(|known| name == *known) {
            return Err(refused(format!("the archive holds the unknown entry {}", name.display())));
        }
    }
    Ok(())
}

fn starts_like_a_dump(path: &Path) -> io::Result<bool> {
    let mut head = Vec::new();
    File::open(path)?.take(5).read_to_end(&mut head)?;
    Ok(head == b"PGDMP")
}

/// Unpack `archive` into `staging` and check all of it.
pub fn unpack(archive: &Path, staging: &Path) -> Result<Unpacked, InstanceBackupError> {
    if !has_end_marker(archive)? {
        return Err(refused("the archive is cut short: it does not end as a tar file does"));
    }
    private_fs::create_dir_all(staging)?;
    extract(archive, staging)?;
    let manifest: Option<serde_json::Value> = std::fs::read(staging.join(MANIFEST))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let ours = manifest.as_ref().is_some_and(|value| value["format"] == FORMAT);
    if !ours {
        if staging.join(DUMP).is_file() && staging.join(DATA).is_dir() {
            return Err(refused("the manifest of the archive is missing or unreadable"));
        }
        return Ok(Unpacked {
            manifest: None,
            files: staging.to_path_buf(),
            dump: None,
            data_key: None,
        });
    }
    let version = manifest.as_ref().and_then(|value| value["version"].as_u64()).unwrap_or(0);
    if version != u64::from(VERSION) {
        return Err(refused(format!(
            "the archive has manifest version {version}, and this build reads version {VERSION}"
        )));
    }
    let manifest: Manifest = serde_json::from_value(manifest.unwrap_or_default())
        .map_err(|e| refused(format!("the manifest cannot be read: {e}")))?;
    verify(staging, &manifest)?;
    let data_key = std::fs::read_to_string(staging.join(KEY_ENTRY)).ok();
    if let Some(key) = &data_key
        && manifest.data_key_fingerprint.as_deref() != Some(key_fingerprint(key).as_str())
    {
        return Err(refused("the data key in the archive does not match its manifest"));
    }
    let files = staging.join(DATA);
    private_fs::create_dir_all(&files)?;
    let dump = manifest.database.is_some().then(|| staging.join(DUMP));
    Ok(Unpacked { manifest: Some(manifest), files, dump, data_key })
}

#[cfg(test)]
mod tests;
