//! Traefik `acme.json` parsing, certificate deletion, snapshots, and X.509
//! expiry inspection (P09.S07: DOM-010, DOM-011, DOM-012).
//!
//! All functions in this module keep private key material (`Account.PrivateKey`
//! and per-certificate `key` fields) out of return values, error messages, and
//! logs. Local file writes create temporary files with mode `0600` before
//! atomically renaming them into place.

use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;
use oxploy_domain::OxployPath;
use ring::rand::SecureRandom as _;
use serde::Serialize;
use serde_json::Value;
use thiserror::Error;
use time::format_description::well_known::Rfc3339;
use time::{Date, Duration, Month, OffsetDateTime, Time, UtcOffset};
use utoipa::ToSchema;
use x509_parser::extensions::GeneralName;
use x509_parser::pem::parse_x509_pem;

/// Maximum `acme.json` size accepted for parsing or snapshotting (10 MiB).
pub const MAX_ACME_FILE_SIZE: usize = 10 * 1024 * 1024;

/// Number of `acme.json` snapshots retained per server after pruning.
pub const DEFAULT_SNAPSHOT_RETENTION: usize = 10;

/// Days before certificate expiry at which alerts trigger (DOM-012).
pub const EXPIRY_ALERT_DAYS: i64 = 14;

/// Default path of `acme.json` relative to the Traefik directory (`{data_dir}/traefik`).
pub const ACME_FILE_REL_PATH: &str = "dynamic/acme.json";

/// Directory under `{data_dir}/traefik` holding `acme.json` backup snapshots.
pub const SNAPSHOTS_DIR_REL_PATH: &str = "acme/backups";

/// Filename prefix for `acme.json` snapshots.
pub const SNAPSHOT_PREFIX: &str = "acme.json.backup-";

/// Seconds in one day, used for expiry countdown calculations.
const SECONDS_PER_DAY: i64 = 86_400;

/// Monotonic counter for local atomic temporary filenames.
static LOCAL_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Errors returned while reading, validating, updating, or restoring `acme.json`.
///
/// Error messages never include raw file contents, JSON excerpts, PEM blocks,
/// or private key material.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum AcmeError {
    /// The file exceeds [`MAX_ACME_FILE_SIZE`].
    #[error("acme.json exceeds the {max_bytes}-byte size limit")]
    TooLarge {
        /// Configured byte cap.
        max_bytes: usize,
    },

    /// The file is not valid UTF-8.
    #[error("acme.json is not valid UTF-8")]
    InvalidUtf8,

    /// The file is not valid JSON.
    #[error("acme.json contains invalid JSON at line {line}, column {column}")]
    InvalidJson {
        /// 1-based line number reported by the parser.
        line: usize,
        /// 1-based column number reported by the parser.
        column: usize,
    },

    /// Top-level JSON value is not an object keyed by certificate resolver.
    #[error("acme.json must be a JSON object keyed by certificate resolver")]
    NotAnObject,

    /// No `acme.json` file exists yet.
    #[error("acme.json does not exist")]
    FileNotFound,

    /// Requested certificate ID was not found in `acme.json`.
    #[error("ACME certificate '{id}' was not found")]
    CertificateNotFound {
        /// The missing certificate ID.
        id: String,
    },

    /// Caller asked to delete an empty list of certificates.
    #[error("at least one certificate id must be provided")]
    EmptyDeleteList,

    /// Snapshot filename failed strict format validation.
    #[error("'{name}' is not a valid acme.json snapshot name")]
    InvalidSnapshotName {
        /// The rejected snapshot filename.
        name: String,
    },

    /// Named snapshot does not exist in the snapshots directory.
    #[error("acme.json snapshot '{name}' was not found")]
    SnapshotNotFound {
        /// The missing snapshot filename.
        name: String,
    },

    /// Path failed safe-path validation.
    #[error("invalid ACME path: {0}")]
    InvalidPath(String),

    /// Filesystem I/O failure.
    #[error("acme.json I/O error: {0}")]
    Io(#[from] std::io::Error),
}

/// Public metadata extracted from the leaf X.509 certificate of a PEM chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct X509Metadata {
    /// Start of the certificate validity window (UTC).
    pub not_before: OffsetDateTime,
    /// End of the certificate validity window (UTC).
    pub not_after: OffsetDateTime,
    /// Issuer Common Name when present, otherwise the formatted issuer DN.
    pub issuer: String,
    /// Colon-separated hex serial number.
    pub serial_number: String,
    /// Subject Common Name when present.
    pub subject_cn: Option<String>,
    /// DNS Subject Alternative Names listed on the certificate.
    pub dns_sans: Vec<String>,
}

/// Public metadata for one issued ACME certificate stored in Traefik's `acme.json`.
///
/// Private key material and raw PEM blocks are intentionally excluded so this
/// type is always safe to serialize and log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct AcmeCertificate {
    /// Deterministic SHA-256 hex identifier of this entry (computed from public
    /// fields only, never from the private key).
    pub id: String,
    /// Name of the Traefik certificate resolver (for example `letsencrypt`).
    pub resolver: String,
    /// Primary domain (`domain.main`).
    pub main_domain: String,
    /// Subject Alternative Names (`domain.sans`).
    pub sans: Vec<String>,
    /// Traefik TLS store name (`Store`), if present.
    pub store: Option<String>,
    /// Certificate validity start timestamp in RFC 3339 UTC format.
    pub not_before: Option<String>,
    /// Certificate expiry timestamp in RFC 3339 UTC format.
    pub expires_at: Option<String>,
    /// Whole days remaining until expiry (negative when already expired).
    pub expires_in_days: Option<i64>,
    /// True when the certificate is past its `not_after` timestamp.
    pub expired: bool,
    /// True when the certificate expires within [`EXPIRY_ALERT_DAYS`] days
    /// (including already expired certificates).
    pub expiring_soon: bool,
    /// Certificate issuer Common Name or Distinguished Name.
    pub issuer: Option<String>,
    /// Certificate serial number in hex format.
    pub serial_number: Option<String>,
    /// Whether any configured domain on the server matches this certificate,
    /// or `None` when active hostnames were not checked.
    pub in_use: Option<bool>,
}

/// Metadata for one `acme.json` backup snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct AcmeSnapshot {
    /// Snapshot filename (`acme.json.backup-YYYYMMDDTHHMMSSZ-<8hex>`).
    pub name: String,
    /// Snapshot creation timestamp in RFC 3339 UTC format (parsed from `name`).
    pub created_at: String,
    /// File size in bytes.
    pub size_bytes: u64,
}

/// Parse public X.509 metadata from the first `CERTIFICATE` PEM block in `pem`.
///
/// Non-certificate PEM blocks (such as private keys) are ignored and return `None`.
#[must_use]
pub fn parse_pem_x509_metadata(pem: &[u8]) -> Option<X509Metadata> {
    let (_, block) = parse_x509_pem(pem).ok()?;
    if block.label != "CERTIFICATE" {
        return None;
    }
    let cert = block.parse_x509().ok()?;
    let validity = cert.validity();
    let not_before = validity.not_before.to_datetime().to_offset(UtcOffset::UTC);
    let not_after = validity.not_after.to_datetime().to_offset(UtcOffset::UTC);

    let issuer = cert
        .issuer()
        .iter_common_name()
        .next()
        .and_then(|attr| attr.as_str().ok())
        .map_or_else(|| cert.issuer().to_string(), str::to_owned);

    let subject_cn = cert
        .subject()
        .iter_common_name()
        .next()
        .and_then(|attr| attr.as_str().ok())
        .map(str::to_owned);

    let mut dns_sans = Vec::new();
    if let Ok(Some(ext)) = cert.subject_alternative_name() {
        for name in &ext.value.general_names {
            if let GeneralName::DNSName(dns) = name
                && !dns.is_empty()
            {
                dns_sans.push((*dns).to_owned());
            }
        }
    }

    Some(X509Metadata {
        not_before,
        not_after,
        issuer,
        serial_number: cert.raw_serial_as_string(),
        subject_cn,
        dns_sans,
    })
}

/// Decode a base64-encoded PEM certificate chain (as Traefik stores it in
/// `acme.json`) and extract public leaf X.509 metadata.
#[must_use]
pub fn parse_base64_x509_metadata(encoded: &str) -> Option<X509Metadata> {
    let trimmed = encoded.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cleaned: String = if trimmed.bytes().any(|b| b.is_ascii_whitespace()) {
        trimmed.chars().filter(|c| !c.is_ascii_whitespace()).collect()
    } else {
        trimmed.to_owned()
    };
    let pem_bytes = base64::engine::general_purpose::STANDARD.decode(cleaned).ok()?;
    parse_pem_x509_metadata(&pem_bytes)
}

/// Format an [`OffsetDateTime`] as an RFC 3339 UTC timestamp string.
#[must_use]
pub fn format_utc_rfc3339(dt: OffsetDateTime) -> String {
    let utc = dt.to_offset(UtcOffset::UTC);
    utc.format(&Rfc3339).unwrap_or_else(|_| {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
            utc.year(),
            u8::from(utc.month()),
            utc.day(),
            utc.hour(),
            utc.minute(),
            utc.second(),
        )
    })
}

/// Whole days between `now` and `not_after` (negative if already expired).
#[must_use]
pub fn days_until_expiry(not_after: OffsetDateTime, now: OffsetDateTime) -> i64 {
    let remaining_secs = not_after.unix_timestamp().saturating_sub(now.unix_timestamp());
    remaining_secs / SECONDS_PER_DAY
}

/// Return `true` when `not_after` falls at or within `days` days from `now`.
#[must_use]
pub fn is_expiring_within(not_after: OffsetDateTime, now: OffsetDateTime, days: i64) -> bool {
    not_after <= now + Duration::days(days)
}

/// Parse all certificates from `acme.json` text relative to the current UTC time.
pub fn parse_certificates(contents: &str) -> Result<Vec<AcmeCertificate>, AcmeError> {
    parse_certificates_at(contents, OffsetDateTime::now_utc())
}

/// Parse all certificates from `acme.json` text relative to `now`.
///
/// An empty or whitespace-only file is treated as containing zero certificates.
/// Non-empty invalid JSON returns [`AcmeError::InvalidJson`] so callers can
/// detect corruption and restore from a snapshot.
pub fn parse_certificates_at(
    contents: &str,
    now: OffsetDateTime,
) -> Result<Vec<AcmeCertificate>, AcmeError> {
    if contents.len() > MAX_ACME_FILE_SIZE {
        return Err(AcmeError::TooLarge { max_bytes: MAX_ACME_FILE_SIZE });
    }
    if contents.trim().is_empty() {
        return Ok(Vec::new());
    }

    let root = decode_acme_object(contents)?;
    let mut certificates = Vec::new();

    for (resolver, resolver_val) in &root {
        let Some(entries) = resolver_val.get("Certificates").and_then(Value::as_array) else {
            continue;
        };
        for entry in entries {
            if let Some(cert) = parse_certificate_entry(resolver, entry, now) {
                certificates.push(cert);
            }
        }
    }

    Ok(certificates)
}

/// Remove one certificate by `id` from `acme.json`, returning the updated
/// pretty-printed JSON and the removed certificate's metadata.
///
/// All other resolvers, `Account` blocks, and sibling certificates (including
/// their private keys) are preserved untouched.
pub fn delete_certificate(
    contents: &str,
    id: &str,
) -> Result<(String, AcmeCertificate), AcmeError> {
    let (updated, mut removed) = delete_certificates(contents, &[id])?;
    let Some(cert) = removed.pop() else {
        return Err(AcmeError::CertificateNotFound { id: id.to_owned() });
    };
    Ok((updated, cert))
}

/// Remove one or more certificates by `ids` from `acme.json` in a single pass.
///
/// Fails with [`AcmeError::CertificateNotFound`] if any requested ID is not
/// present, without producing a partial update.
pub fn delete_certificates(
    contents: &str,
    ids: &[&str],
) -> Result<(String, Vec<AcmeCertificate>), AcmeError> {
    if contents.len() > MAX_ACME_FILE_SIZE {
        return Err(AcmeError::TooLarge { max_bytes: MAX_ACME_FILE_SIZE });
    }
    if ids.is_empty() {
        return Err(AcmeError::EmptyDeleteList);
    }

    let mut root = decode_acme_object(contents)?;
    let now = OffsetDateTime::now_utc();
    let mut pending: HashSet<&str> = ids.iter().copied().collect();
    let mut removed = Vec::new();

    for (resolver, resolver_val) in &mut root {
        let Some(resolver_obj) = resolver_val.as_object_mut() else {
            continue;
        };
        let Some(entries) = resolver_obj.get_mut("Certificates").and_then(Value::as_array_mut)
        else {
            continue;
        };

        let mut remaining = Vec::with_capacity(entries.len());
        for entry in entries.drain(..) {
            let parsed = parse_certificate_entry(resolver, &entry, now);
            if let Some(cert) = parsed
                && pending.remove(cert.id.as_str())
            {
                removed.push(cert);
                continue;
            }
            remaining.push(entry);
        }
        *entries = remaining;
    }

    if !pending.is_empty() {
        let missing =
            ids.iter().copied().find(|id| pending.contains(*id)).unwrap_or_default().to_owned();
        return Err(AcmeError::CertificateNotFound { id: missing });
    }

    let mut serialized = serde_json::to_string_pretty(&Value::Object(root))
        .map_err(|e| AcmeError::InvalidJson { line: e.line(), column: e.column() })?;
    serialized.push('\n');
    Ok((serialized, removed))
}

/// Return `true` if any hostname in `active_hosts` (expected lowercase) is
/// covered by `cert`'s main domain or SANs, including single-label wildcards.
#[must_use]
pub fn is_in_use<S: std::hash::BuildHasher>(
    cert: &AcmeCertificate,
    active_hosts: &HashSet<String, S>,
) -> bool {
    let candidates =
        std::iter::once(cert.main_domain.as_str()).chain(cert.sans.iter().map(String::as_str));

    for domain in candidates {
        let lower = domain.to_ascii_lowercase();
        if active_hosts.contains(&lower) {
            return true;
        }
        if let Some(suffix) = lower.strip_prefix('*') {
            // `suffix` starts with `.` (e.g. `.example.com`). A wildcard cert
            // covers exactly one DNS label below the suffix.
            if suffix.starts_with('.') {
                for host in active_hosts {
                    if let Some(label) = host.strip_suffix(suffix)
                        && !label.is_empty()
                        && !label.contains('.')
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Populate [`AcmeCertificate::in_use`] for every certificate against `active_hosts`.
pub fn mark_in_use<S: std::hash::BuildHasher>(
    certificates: &mut [AcmeCertificate],
    active_hosts: &HashSet<String, S>,
) {
    let lower_hosts: HashSet<String> =
        active_hosts.iter().map(|h| h.trim().to_ascii_lowercase()).collect();
    for cert in certificates {
        cert.in_use = Some(is_in_use(cert, &lower_hosts));
    }
}

/// Resolve the host-side path of `acme.json` under `traefik_dir`.
///
/// Inspects `traefik_yml` for `certificatesResolvers.letsencrypt.acme.storage`
/// (or the first resolver defining `acme.storage`). Container paths prefixed
/// with [`crate::TRAEFIK_CONTAINER_CONFIG_DIR`] are mapped safely under
/// `traefik_dir`; otherwise [`ACME_FILE_REL_PATH`] is used.
#[must_use]
pub fn resolve_acme_path(traefik_dir: &Path, traefik_yml: Option<&str>) -> PathBuf {
    let default_path = traefik_dir.join(ACME_FILE_REL_PATH);
    let Some(yaml) = traefik_yml else {
        return default_path;
    };
    let Ok(root) = serde_yaml::from_str::<serde_yaml::Value>(yaml) else {
        return default_path;
    };
    let Some(resolvers) = root.get("certificatesResolvers").and_then(serde_yaml::Value::as_mapping)
    else {
        return default_path;
    };

    let storage_str = resolvers
        .get(serde_yaml::Value::String("letsencrypt".to_owned()))
        .and_then(|r| r.get("acme"))
        .and_then(|a| a.get("storage"))
        .and_then(serde_yaml::Value::as_str)
        .or_else(|| {
            resolvers.values().find_map(|r| {
                r.get("acme").and_then(|a| a.get("storage")).and_then(serde_yaml::Value::as_str)
            })
        });

    let Some(storage) = storage_str else {
        return default_path;
    };

    let prefix = format!("{}/", crate::TRAEFIK_CONTAINER_CONFIG_DIR.trim_end_matches('/'));
    let Some(rel) = storage.strip_prefix(&prefix) else {
        return default_path;
    };
    let rel = rel.trim_start_matches('/');
    if rel.is_empty() {
        return default_path;
    }

    OxployPath::new(traefik_dir).and_then(|base| base.resolve(rel)).unwrap_or(default_path)
}

/// Generate a snapshot filename for UTC timestamp `at` with an 8-hex random suffix.
///
/// Format: `acme.json.backup-YYYYMMDDTHHMMSSZ-<8 lowercase hex>`.
#[must_use]
pub fn snapshot_filename(at: OffsetDateTime) -> String {
    let utc = at.to_offset(UtcOffset::UTC);
    let mut random = [0u8; 4];
    let rng = ring::rand::SystemRandom::new();
    if rng.fill(&mut random).is_err() {
        // Fallback entropy if OS RNG unexpectedly fails: monotonic counter + pid.
        let seq = LOCAL_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let mixed = (u32::try_from(seq & 0xFFFF_FFFF).unwrap_or(0)) ^ std::process::id();
        random = mixed.to_be_bytes();
    }
    let suffix = hex::encode(random);
    format!(
        "{SNAPSHOT_PREFIX}{:04}{:02}{:02}T{:02}{:02}{:02}Z-{suffix}",
        utc.year(),
        u8::from(utc.month()),
        utc.day(),
        utc.hour(),
        utc.minute(),
        utc.second(),
    )
}

/// Parse the UTC timestamp embedded in a snapshot filename, validating its exact format.
///
/// Rejects path separators, traversal sequences, uppercase hex, or trailing characters.
#[must_use]
pub fn parse_snapshot_timestamp(name: &str) -> Option<OffsetDateTime> {
    let rest = name.strip_prefix(SNAPSHOT_PREFIX)?;
    // Exact remaining shape: YYYYMMDDTHHMMSSZ-xxxxxxxx (16 + 1 + 8 = 25 ASCII bytes)
    if rest.len() != 25 || !rest.is_ascii() {
        return None;
    }
    let (ts, tail) = rest.split_at(16);
    let suffix = tail.strip_prefix('-')?;
    if suffix.len() != 8 || !suffix.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }

    let bytes = ts.as_bytes();
    if bytes[8] != b'T' || bytes[15] != b'Z' {
        return None;
    }
    let year: i32 = ts[0..4].parse().ok()?;
    let month_num: u8 = ts[4..6].parse().ok()?;
    let day: u8 = ts[6..8].parse().ok()?;
    let hour: u8 = ts[9..11].parse().ok()?;
    let minute: u8 = ts[11..13].parse().ok()?;
    let second: u8 = ts[13..15].parse().ok()?;

    let month = Month::try_from(month_num).ok()?;
    let date = Date::from_calendar_date(year, month, day).ok()?;
    let time = Time::from_hms(hour, minute, second).ok()?;
    Some(OffsetDateTime::new_utc(date, time))
}

/// Return `true` if `name` is a valid snapshot filename produced by [`snapshot_filename`].
#[must_use]
pub fn is_valid_snapshot_name(name: &str) -> bool {
    parse_snapshot_timestamp(name).is_some()
}

/// Return the snapshot filenames that should be deleted to retain at most `keep`
/// newest valid snapshots.
#[must_use]
pub fn snapshots_to_prune(names: &[String], keep: usize) -> Vec<String> {
    let mut valid: Vec<String> =
        names.iter().filter(|n| is_valid_snapshot_name(n)).cloned().collect();
    // Lexicographical descending order matches chronological newest-first order.
    valid.sort_by(|a, b| b.cmp(a));
    if valid.len() <= keep {
        return Vec::new();
    }
    valid.split_off(keep)
}

/// Local filesystem manager for Traefik's `acme.json` and its snapshots.
///
/// Remote servers use the same pure functions in this module through
/// `ServerContext` (`oxploy_jobs::acme`).
#[derive(Debug, Clone)]
pub struct AcmeStore {
    acme_path: PathBuf,
    backups_dir: PathBuf,
    retention: usize,
}

impl AcmeStore {
    /// Construct a store rooted at a Traefik directory (`{data_dir}/traefik`).
    #[must_use]
    pub fn new(traefik_dir: impl Into<PathBuf>) -> Self {
        let dir = traefik_dir.into();
        let traefik_yml = std::fs::read_to_string(dir.join("traefik.yml")).ok();
        let acme_path = resolve_acme_path(&dir, traefik_yml.as_deref());
        let backups_dir = dir.join(SNAPSHOTS_DIR_REL_PATH);
        Self { acme_path, backups_dir, retention: DEFAULT_SNAPSHOT_RETENTION }
    }

    /// Construct a store with explicit paths and snapshot retention count.
    #[must_use]
    pub fn with_paths(acme_path: PathBuf, backups_dir: PathBuf, retention: usize) -> Self {
        Self { acme_path, backups_dir, retention }
    }

    /// Path to `acme.json`.
    #[must_use]
    pub fn acme_path(&self) -> &Path {
        &self.acme_path
    }

    /// Directory holding `acme.json` backup snapshots.
    #[must_use]
    pub fn backups_dir(&self) -> &Path {
        &self.backups_dir
    }

    /// Parse and list all issued certificates currently in `acme.json`.
    ///
    /// Returns an empty list if `acme.json` does not exist yet.
    pub fn list_certificates(&self) -> Result<Vec<AcmeCertificate>, AcmeError> {
        let Some(contents) = read_utf8_limited(&self.acme_path)? else {
            return Ok(Vec::new());
        };
        parse_certificates(&contents)
    }

    /// Snapshot the current `acme.json` (if present) with mode `0600` and prune
    /// snapshots beyond retention.
    ///
    /// Returns `Ok(None)` when `acme.json` does not exist yet. Snapshots raw
    /// bytes even when `acme.json` is currently corrupted.
    pub fn create_snapshot(&self) -> Result<Option<AcmeSnapshot>, AcmeError> {
        let Some(bytes) = read_bytes_limited(&self.acme_path)? else {
            return Ok(None);
        };
        let snapshot = write_snapshot_local(&self.backups_dir, &bytes)?;
        self.prune_snapshots()?;
        Ok(Some(snapshot))
    }

    /// List available snapshots newest-first. Succeeds even if `acme.json` is
    /// missing or corrupted.
    pub fn list_snapshots(&self) -> Result<Vec<AcmeSnapshot>, AcmeError> {
        if !self.backups_dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut snapshots = Vec::new();
        for entry in std::fs::read_dir(&self.backups_dir)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if !meta.is_file() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let Some(created) = parse_snapshot_timestamp(&name) else {
                continue;
            };
            snapshots.push(AcmeSnapshot {
                name,
                created_at: format_utc_rfc3339(created),
                size_bytes: meta.len(),
            });
        }
        snapshots.sort_by(|a, b| b.name.cmp(&a.name));
        Ok(snapshots)
    }

    /// Snapshot `acme.json`, delete the requested certificate IDs, atomically
    /// rewrite `acme.json` with mode `0600`, and prune old snapshots.
    pub fn delete_certificates(
        &self,
        ids: &[&str],
    ) -> Result<(Vec<AcmeCertificate>, Option<AcmeSnapshot>), AcmeError> {
        let Some(contents) = read_utf8_limited(&self.acme_path)? else {
            return Err(AcmeError::FileNotFound);
        };
        let (updated, removed) = delete_certificates(&contents, ids)?;
        let snapshot = write_snapshot_local(&self.backups_dir, contents.as_bytes())?;
        atomic_write_mode_0600(&self.acme_path, updated.as_bytes())?;
        self.prune_snapshots()?;
        Ok((removed, Some(snapshot)))
    }

    /// Restore a named snapshot over `acme.json`.
    ///
    /// Reads and validates the snapshot before snapshotting the current
    /// `acme.json` (which may be corrupted) and atomically rewriting it with
    /// mode `0600`. Returns the pre-restore snapshot metadata if a file existed.
    pub fn restore_snapshot(&self, name: &str) -> Result<Option<AcmeSnapshot>, AcmeError> {
        if !is_valid_snapshot_name(name) {
            return Err(AcmeError::InvalidSnapshotName { name: name.to_owned() });
        }
        let base = OxployPath::new(&self.backups_dir)
            .map_err(|e| AcmeError::InvalidPath(e.to_string()))?;
        let snap_path = base.resolve(name).map_err(|e| AcmeError::InvalidPath(e.to_string()))?;

        let Some(snapshot_bytes) = read_bytes_limited(&snap_path)? else {
            return Err(AcmeError::SnapshotNotFound { name: name.to_owned() });
        };
        let snapshot_text =
            std::str::from_utf8(&snapshot_bytes).map_err(|_| AcmeError::InvalidUtf8)?;
        let _ = parse_certificates(snapshot_text)?;

        let pre_restore = match read_bytes_limited(&self.acme_path)? {
            Some(current) => Some(write_snapshot_local(&self.backups_dir, &current)?),
            None => None,
        };

        atomic_write_mode_0600(&self.acme_path, &snapshot_bytes)?;
        self.prune_snapshots()?;
        Ok(pre_restore)
    }

    /// Delete one named snapshot from the backups directory.
    pub fn delete_snapshot(&self, name: &str) -> Result<(), AcmeError> {
        if !is_valid_snapshot_name(name) {
            return Err(AcmeError::InvalidSnapshotName { name: name.to_owned() });
        }
        let base = OxployPath::new(&self.backups_dir)
            .map_err(|e| AcmeError::InvalidPath(e.to_string()))?;
        let snap_path = base.resolve(name).map_err(|e| AcmeError::InvalidPath(e.to_string()))?;
        if !snap_path.is_file() {
            return Err(AcmeError::SnapshotNotFound { name: name.to_owned() });
        }
        std::fs::remove_file(&snap_path)?;
        Ok(())
    }

    fn prune_snapshots(&self) -> Result<(), AcmeError> {
        let names: Vec<String> = self.list_snapshots()?.into_iter().map(|s| s.name).collect();
        let base = OxployPath::new(&self.backups_dir)
            .map_err(|e| AcmeError::InvalidPath(e.to_string()))?;
        for stale in snapshots_to_prune(&names, self.retention) {
            if let Ok(path) = base.resolve(&stale) {
                let _ = std::fs::remove_file(path);
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn decode_acme_object(contents: &str) -> Result<serde_json::Map<String, Value>, AcmeError> {
    let parsed: Value = serde_json::from_str(contents)
        .map_err(|e| AcmeError::InvalidJson { line: e.line(), column: e.column() })?;
    match parsed {
        Value::Object(map) => Ok(map),
        _ => Err(AcmeError::NotAnObject),
    }
}

fn parse_certificate_entry(
    resolver: &str,
    entry: &Value,
    now: OffsetDateTime,
) -> Option<AcmeCertificate> {
    let obj = entry.as_object()?;
    let domain_obj = obj.get("domain")?.as_object()?;
    let main_domain = domain_obj.get("main")?.as_str()?.trim();
    if main_domain.is_empty() {
        return None;
    }

    let sans: Vec<String> =
        domain_obj.get("sans").and_then(Value::as_array).map_or_default(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        });

    let store =
        obj.get("Store").or_else(|| obj.get("store")).and_then(Value::as_str).map(str::to_owned);

    let cert_b64 = obj.get("certificate").and_then(Value::as_str).unwrap_or_default();
    let id = certificate_id(resolver, main_domain, &sans, store.as_deref(), cert_b64);

    let meta = parse_base64_x509_metadata(cert_b64);
    let (not_before, expires_at, expires_in_days, expired, expiring_soon, issuer, serial_number) =
        match meta {
            Some(m) => {
                let days = days_until_expiry(m.not_after, now);
                let is_expired = m.not_after <= now;
                let is_soon = is_expiring_within(m.not_after, now, EXPIRY_ALERT_DAYS);
                (
                    Some(format_utc_rfc3339(m.not_before)),
                    Some(format_utc_rfc3339(m.not_after)),
                    Some(days),
                    is_expired,
                    is_soon,
                    Some(m.issuer),
                    Some(m.serial_number),
                )
            }
            None => (None, None, None, false, false, None, None),
        };

    Some(AcmeCertificate {
        id,
        resolver: resolver.to_owned(),
        main_domain: main_domain.to_owned(),
        sans,
        store,
        not_before,
        expires_at,
        expires_in_days,
        expired,
        expiring_soon,
        issuer,
        serial_number,
        in_use: None,
    })
}

/// Deterministic SHA-256 hex digest over public certificate fields only.
///
/// Private key material is never fed into this hash.
fn certificate_id(
    resolver: &str,
    main_domain: &str,
    sans: &[String],
    store: Option<&str>,
    certificate_b64: &str,
) -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(resolver.as_bytes());
    ctx.update(&[0]);
    ctx.update(main_domain.as_bytes());
    ctx.update(&[0]);
    for san in sans {
        ctx.update(san.as_bytes());
        ctx.update(&[0x1F]);
    }
    ctx.update(&[0]);
    if let Some(s) = store {
        ctx.update(s.as_bytes());
    }
    ctx.update(&[0]);
    ctx.update(certificate_b64.trim().as_bytes());
    hex::encode(ctx.finish().as_ref())
}

fn read_bytes_limited(path: &Path) -> Result<Option<Vec<u8>>, AcmeError> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(AcmeError::Io(e)),
    };
    if meta.len() > MAX_ACME_FILE_SIZE as u64 {
        return Err(AcmeError::TooLarge { max_bytes: MAX_ACME_FILE_SIZE });
    }
    let bytes = std::fs::read(path)?;
    if bytes.len() > MAX_ACME_FILE_SIZE {
        return Err(AcmeError::TooLarge { max_bytes: MAX_ACME_FILE_SIZE });
    }
    Ok(Some(bytes))
}

fn read_utf8_limited(path: &Path) -> Result<Option<String>, AcmeError> {
    let Some(bytes) = read_bytes_limited(path)? else {
        return Ok(None);
    };
    String::from_utf8(bytes).map(Some).map_err(|_| AcmeError::InvalidUtf8)
}

fn write_snapshot_local(backups_dir: &Path, bytes: &[u8]) -> Result<AcmeSnapshot, AcmeError> {
    std::fs::create_dir_all(backups_dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(backups_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let now = OffsetDateTime::now_utc();
    let name = snapshot_filename(now);
    let dest = backups_dir.join(&name);
    atomic_write_mode_0600(&dest, bytes)?;
    Ok(AcmeSnapshot { name, created_at: format_utc_rfc3339(now), size_bytes: bytes.len() as u64 })
}

/// Atomically write `data` to `dest` with mode `0600` from creation.
fn atomic_write_mode_0600(dest: &Path, data: &[u8]) -> Result<(), AcmeError> {
    let parent = dest
        .parent()
        .ok_or_else(|| AcmeError::InvalidPath(format!("{} has no parent", dest.display())))?;
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| AcmeError::InvalidPath(format!("{} has no filename", dest.display())))?;

    std::fs::create_dir_all(parent)?;

    let seq = LOCAL_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    let write_result = (|| -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(data)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(AcmeError::Io(e));
    }

    if let Err(e) = std::fs::rename(&tmp_path, dest) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(AcmeError::Io(e));
    }

    Ok(())
}
