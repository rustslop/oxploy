//! ACME certificate management over [`ServerContext`] (P09.S07: DOM-010,
//! DOM-011, DOM-012) and scheduled certificate expiry alerts.
//!
//! Every Traefik `acme.json` read, atomic rewrite, snapshot, and restore goes
//! through `ServerContext` (D-05), so the local host and remote servers take
//! one path. Key material is never logged, included in errors, or returned in
//! API payloads.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use oxploy_domain::OxployPath;
use oxploy_infra::db::entities::{
    application, certificate, compose, domain, forward_auth_settings, preview_deployment,
    server_certificate,
};
use oxploy_infra::db::services::core::{find_all_servers, find_web_server_settings};
use oxploy_infra::error::InfraError;
use oxploy_infra::process::ProcessExecutor as _;
use oxploy_infra::server::{FileApi, ServerContext, is_local_server_id};
use oxploy_notifications::NotificationEvent;
use oxploy_notifications::fanout::certificate_expiring_message;
use oxploy_proxy::ProxyType;
use oxploy_traefik::TRAEFIK_CONTAINER_NAME;
use oxploy_traefik::acme::{
    AcmeCertificate, AcmeError, AcmeSnapshot, DEFAULT_SNAPSHOT_RETENTION, EXPIRY_ALERT_DAYS,
    MAX_ACME_FILE_SIZE, SNAPSHOT_PREFIX, SNAPSHOTS_DIR_REL_PATH, days_until_expiry,
    delete_certificates as remove_certs_from_json, format_utc_rfc3339, is_expiring_within,
    is_valid_snapshot_name, mark_in_use, parse_certificates, parse_certificates_at,
    parse_pem_x509_metadata, parse_snapshot_timestamp, resolve_acme_path, snapshot_filename,
    snapshots_to_prune,
};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde::Serialize;
use thiserror::Error;
use time::{OffsetDateTime, UtcOffset};
use tokio::sync::Mutex as AsyncMutex;
use tracing::{info, instrument, warn};
use utoipa::ToSchema;

use crate::proxy_routes::proxy_type_for_server;

/// Daily cron schedule for certificate expiry checks (06:30 UTC).
pub const CERT_EXPIRY_CHECK_CRON: &str = "0 30 6 * * *";

/// File under `{data_dir}` storing already-sent certificate expiry alerts so
/// daily runs do not duplicate alerts for the same certificate expiry date.
/// Stores only public domain/ID keys and expiry timestamps — never keys.
const EXPIRY_STATE_FILE: &str = "traefik/cert-expiry-alerts.json";

/// Maximum size for reading an individual public Caddy `.crt` file (1 MiB).
const MAX_CADDY_CERT_SIZE: u64 = 1024 * 1024;

/// Per-server lock table serializing `acme.json` mutations on the same host.
static ACME_LOCKS: OnceLock<StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>> = OnceLock::new();

fn server_lock(server_id: Option<&str>) -> Arc<AsyncMutex<()>> {
    let key = server_id.filter(|s| !s.is_empty()).unwrap_or("local").to_owned();
    let table = ACME_LOCKS.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut guard = table.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    Arc::clone(guard.entry(key).or_insert_with(|| Arc::new(AsyncMutex::new(()))))
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Errors from ACME store operations on a local or remote server.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum AcmeOpError {
    /// Parsing, validation, missing certificate, or snapshot error.
    #[error(transparent)]
    Acme(#[from] AcmeError),

    /// Remote or local server I/O error.
    #[error(transparent)]
    Infra(#[from] Box<InfraError>),

    /// Database lookup error.
    #[error("database error: {0}")]
    Database(#[from] sea_orm::DbErr),
}

impl From<InfraError> for AcmeOpError {
    fn from(err: InfraError) -> Self {
        Self::Infra(Box::new(err))
    }
}

/// Result of listing issued ACME certificates on a server.
#[derive(Debug, Serialize)]
pub struct AcmeCertificateList {
    /// Whether `acme.json` exists on the server.
    pub acme_file_exists: bool,
    /// Parsed certificate entries (public metadata only).
    pub certificates: Vec<AcmeCertificate>,
}

/// Result of deleting one or more certificates from `acme.json`.
#[derive(Debug, Serialize)]
pub struct DeleteCertificatesResult {
    /// Metadata of the certificates removed from `acme.json`.
    pub deleted: Vec<AcmeCertificate>,
    /// Snapshot captured immediately before the rewrite.
    pub snapshot: Option<AcmeSnapshot>,
    /// Whether `oxploy-traefik` was restarted so it drops removed certificates
    /// from memory.
    pub proxy_reloaded: bool,
    /// Explanation when `acme.json` was updated but Traefik could not restart.
    pub warning: Option<String>,
}

/// Result of restoring an `acme.json` snapshot.
#[derive(Debug, Serialize)]
pub struct RestoreSnapshotResult {
    /// Filename of the snapshot that was restored.
    pub restored_snapshot: String,
    /// Snapshot of the pre-restore `acme.json` captured before overwriting it.
    pub pre_restore_snapshot: Option<AcmeSnapshot>,
    /// Number of certificates present in the restored `acme.json`.
    pub certificates_count: usize,
    /// Whether `oxploy-traefik` was restarted to load the restored store.
    pub proxy_reloaded: bool,
    /// Explanation when `acme.json` was restored but Traefik could not restart.
    pub warning: Option<String>,
}

/// Summary of one certificate expiry check pass (DOM-012).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
pub struct CertificateExpiryReport {
    /// Total certificates inspected across ACME stores, custom uploads,
    /// internal CAs, and Caddy stores.
    pub checked: usize,
    /// Certificates expiring within [`EXPIRY_ALERT_DAYS`] days (or already expired).
    pub expiring: usize,
    /// New [`NotificationEvent::CertificateExpiring`] alerts dispatched.
    pub alerted: usize,
    /// Servers skipped because they could not be reached or their ACME file
    /// could not be parsed.
    pub skipped_servers: usize,
}

/// Resolve `(acme_json_path, backups_dir)` on `ctx` under `data_dir`.
async fn acme_paths(ctx: &ServerContext, data_dir: &str) -> (PathBuf, PathBuf) {
    let traefik_dir = PathBuf::from(data_dir).join("traefik");
    let traefik_yml_path = traefik_dir.join("traefik.yml");
    let traefik_yml = ctx
        .files()
        .read(&traefik_yml_path)
        .await
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok());
    let acme_path = resolve_acme_path(&traefik_dir, traefik_yml.as_deref());
    let backups_dir = traefik_dir.join(SNAPSHOTS_DIR_REL_PATH);
    (acme_path, backups_dir)
}

/// Read `path` from `ctx`, enforcing [`MAX_ACME_FILE_SIZE`] before downloading.
///
/// Returns `Ok(None)` when `path` does not exist.
async fn read_acme_bytes_limited(
    ctx: &ServerContext,
    path: &Path,
) -> Result<Option<Vec<u8>>, AcmeOpError> {
    let Some(size) = ctx.file_size(path).await? else {
        return Ok(None);
    };
    if size > MAX_ACME_FILE_SIZE as u64 {
        return Err(AcmeOpError::Acme(AcmeError::TooLarge { max_bytes: MAX_ACME_FILE_SIZE }));
    }
    let bytes = ctx.files().read(path).await?;
    if bytes.len() > MAX_ACME_FILE_SIZE {
        return Err(AcmeOpError::Acme(AcmeError::TooLarge { max_bytes: MAX_ACME_FILE_SIZE }));
    }
    Ok(Some(bytes))
}

/// Write `bytes` as a new timestamped snapshot inside `backups_dir` with mode `0600`.
async fn write_snapshot_remote(
    ctx: &ServerContext,
    backups_dir: &Path,
    bytes: &[u8],
) -> Result<AcmeSnapshot, AcmeOpError> {
    ctx.create_dir_all(backups_dir).await?;
    ctx.set_file_mode(backups_dir, 0o700).await?;

    let now = OffsetDateTime::now_utc();
    let name = snapshot_filename(now);
    let dest = backups_dir.join(&name);
    ctx.write_file_atomic_mode(&dest, bytes, 0o600).await?;

    Ok(AcmeSnapshot { name, created_at: format_utc_rfc3339(now), size_bytes: bytes.len() as u64 })
}

/// Remove snapshots beyond [`DEFAULT_SNAPSHOT_RETENTION`] in `backups_dir`.
async fn prune_snapshots_remote(ctx: &ServerContext, backups_dir: &Path) {
    let snapshots = match list_snapshots_in_dir(ctx, backups_dir).await {
        Ok(list) => list,
        Err(e) => {
            warn!(error = %e, "could not list acme.json snapshots for pruning");
            return;
        }
    };
    let names: Vec<String> = snapshots.into_iter().map(|s| s.name).collect();
    let Ok(base) = OxployPath::new(backups_dir) else {
        return;
    };
    for stale in snapshots_to_prune(&names, DEFAULT_SNAPSHOT_RETENTION) {
        if let Ok(path) = base.resolve(&stale)
            && let Err(e) = ctx.remove_file_if_exists(&path).await
        {
            warn!(snapshot = %stale, error = %e, "could not remove pruned acme.json snapshot");
        }
    }
}

async fn list_snapshots_in_dir(
    ctx: &ServerContext,
    backups_dir: &Path,
) -> Result<Vec<AcmeSnapshot>, AcmeOpError> {
    let mut snapshots = Vec::new();
    if ctx.is_local() {
        let mut dir = match tokio::fs::read_dir(backups_dir).await {
            Ok(d) => d,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(InfraError::Io(e).into()),
        };
        while let Some(entry) = dir.next_entry().await.map_err(InfraError::Io)? {
            let meta = entry.metadata().await.map_err(InfraError::Io)?;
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
    } else {
        let Some(dir_str) = backups_dir.to_str() else {
            return Err(InfraError::InvalidPath(backups_dir.to_path_buf()).into());
        };
        let quoted_dir = shell_quote(dir_str);
        // Only the server-side backups directory path is interpolated; no user
        // input ever reaches the shell.
        let cmd = format!(
            "if [ -d {quoted_dir} ]; then for f in {quoted_dir}/{SNAPSHOT_PREFIX}*; do [ -f \"$f\" ] && printf '%s %s\\n' \"${{f##*/}}\" \"$(wc -c < \"$f\")\"; done; fi"
        );
        let out = ctx.executor().exec(&cmd).await?;
        if out.exit_code != 0 {
            return Err(InfraError::OperationFailed(format!(
                "list snapshots failed (exit {}): {}",
                out.exit_code,
                out.stderr.trim()
            ))
            .into());
        }
        for line in out.stdout.lines() {
            let mut parts = line.split_whitespace();
            let (Some(name), Some(size_str), None) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let Ok(size_bytes) = size_str.parse::<u64>() else {
                continue;
            };
            let Some(created) = parse_snapshot_timestamp(name) else {
                continue;
            };
            snapshots.push(AcmeSnapshot {
                name: name.to_owned(),
                created_at: format_utc_rfc3339(created),
                size_bytes,
            });
        }
    }
    snapshots.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(snapshots)
}

/// Restart `oxploy-traefik` so it drops deleted certificates or loads a
/// restored `acme.json` (Traefik loads `acme.json` only at startup).
async fn reload_traefik_after_acme_change(ctx: &ServerContext) -> (bool, Option<String>) {
    match ctx.docker().restart_container(TRAEFIK_CONTAINER_NAME, None).await {
        Ok(()) => (true, None),
        Err(e) => {
            warn!(
                container = TRAEFIK_CONTAINER_NAME,
                error = %e,
                "acme.json updated, but Traefik could not be restarted"
            );
            (
                false,
                Some(format!(
                    "acme.json was updated, but {TRAEFIK_CONTAINER_NAME} could not be restarted ({e}); Traefik keeps loaded certificates in memory until it restarts"
                )),
            )
        }
    }
}

/// Collect active hostnames configured on `server_id` (applications, composes,
/// running previews, forward auth, and panel addresses for the local host).
async fn active_hosts_for_server(
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> Result<HashSet<String>, sea_orm::DbErr> {
    let local = is_local_server_id(server_id);
    let mut hosts = HashSet::new();

    let app_ids: Vec<String> = {
        let mut q = application::Entity::find();
        q = if local {
            q.filter(application::Column::ServerId.is_null())
        } else {
            q.filter(application::Column::ServerId.eq(server_id.unwrap_or_default()))
        };
        q.all(db).await?.into_iter().map(|a| a.application_id).collect()
    };

    let compose_ids: Vec<String> = {
        let mut q = compose::Entity::find();
        q = if local {
            q.filter(compose::Column::ServerId.is_null())
        } else {
            q.filter(compose::Column::ServerId.eq(server_id.unwrap_or_default()))
        };
        q.all(db).await?.into_iter().map(|c| c.compose_id).collect()
    };

    if !app_ids.is_empty() {
        for d in domain::Entity::find()
            .filter(domain::Column::ApplicationId.is_in(app_ids.clone()))
            .all(db)
            .await?
        {
            hosts.insert(d.host.to_ascii_lowercase());
        }

        let preview_ids: Vec<String> = preview_deployment::Entity::find()
            .filter(preview_deployment::Column::ApplicationId.is_in(app_ids))
            .all(db)
            .await?
            .into_iter()
            .map(|p| p.preview_deployment_id)
            .collect();
        if !preview_ids.is_empty() {
            for d in domain::Entity::find()
                .filter(domain::Column::PreviewDeploymentId.is_in(preview_ids))
                .all(db)
                .await?
            {
                hosts.insert(d.host.to_ascii_lowercase());
            }
        }
    }

    if !compose_ids.is_empty() {
        for d in domain::Entity::find()
            .filter(domain::Column::ComposeId.is_in(compose_ids))
            .all(db)
            .await?
        {
            hosts.insert(d.host.to_ascii_lowercase());
        }
    }

    let auth_rows = {
        let mut q = forward_auth_settings::Entity::find();
        q = if local {
            q.filter(forward_auth_settings::Column::ServerId.is_null())
        } else {
            q.filter(forward_auth_settings::Column::ServerId.eq(server_id.unwrap_or_default()))
        };
        q.all(db).await?
    };
    for row in auth_rows {
        let h = row.auth_domain.trim();
        if !h.is_empty() {
            hosts.insert(h.to_ascii_lowercase());
        }
    }

    if local && let Some(settings) = find_web_server_settings(db, "default").await? {
        if let Some(host) = settings.host.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
            hosts.insert(host.to_ascii_lowercase());
        }
        if let Some(arr) = settings.panel_domains.as_ref().and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(h) = item.as_str().map(str::trim).filter(|h| !h.is_empty()) {
                    hosts.insert(h.to_ascii_lowercase());
                }
            }
        }
    }

    Ok(hosts)
}

/// List all issued ACME certificates from Traefik's `acme.json` on `ctx` (DOM-010).
#[instrument(skip(db, ctx), fields(server_id = ?server_id))]
pub async fn list_certificates(
    db: &DatabaseConnection,
    ctx: &ServerContext,
    server_id: Option<&str>,
    data_dir: &str,
) -> Result<AcmeCertificateList, AcmeOpError> {
    let (acme_path, _) = acme_paths(ctx, data_dir).await;
    let Some(bytes) = read_acme_bytes_limited(ctx, &acme_path).await? else {
        return Ok(AcmeCertificateList { acme_file_exists: false, certificates: Vec::new() });
    };
    let text = String::from_utf8(bytes).map_err(|_| AcmeError::InvalidUtf8)?;
    let mut certificates = parse_certificates(&text)?;

    match active_hosts_for_server(db, server_id).await {
        Ok(hosts) => mark_in_use(&mut certificates, &hosts),
        Err(e) => warn!(error = %e, "could not load active hostnames for ACME in_use check"),
    }

    Ok(AcmeCertificateList { acme_file_exists: true, certificates })
}

/// List available `acme.json` snapshots on `ctx`, newest-first (DOM-011).
///
/// Works even when `acme.json` is missing or corrupted.
#[instrument(skip(ctx), fields(local = ctx.is_local()))]
pub async fn list_snapshots(
    ctx: &ServerContext,
    data_dir: &str,
) -> Result<Vec<AcmeSnapshot>, AcmeOpError> {
    let (_, backups_dir) = acme_paths(ctx, data_dir).await;
    list_snapshots_in_dir(ctx, &backups_dir).await
}

/// Take an explicit snapshot of the current `acme.json` on `ctx` (DOM-011).
#[instrument(skip(ctx), fields(server_id = ?server_id))]
pub async fn create_snapshot(
    ctx: &ServerContext,
    server_id: Option<&str>,
    data_dir: &str,
) -> Result<AcmeSnapshot, AcmeOpError> {
    let lock = server_lock(server_id);
    let _guard = lock.lock().await;

    let (acme_path, backups_dir) = acme_paths(ctx, data_dir).await;
    let Some(bytes) = read_acme_bytes_limited(ctx, &acme_path).await? else {
        return Err(AcmeOpError::Acme(AcmeError::FileNotFound));
    };
    let snapshot = write_snapshot_remote(ctx, &backups_dir, &bytes).await?;
    prune_snapshots_remote(ctx, &backups_dir).await;
    info!(snapshot = %snapshot.name, size_bytes = snapshot.size_bytes, "created acme.json snapshot");
    Ok(snapshot)
}

/// Delete one or more issued certificates from `acme.json` on `ctx` (DOM-010).
///
/// Snapshots `acme.json` first, atomically rewrites it with mode `0600`,
/// prunes old snapshots, and restarts Traefik so the removed certificates are
/// unloaded from memory.
#[instrument(skip(ctx, ids), fields(server_id = ?server_id, count = ids.len()))]
pub async fn delete_certificates(
    ctx: &ServerContext,
    server_id: Option<&str>,
    data_dir: &str,
    ids: &[String],
) -> Result<DeleteCertificatesResult, AcmeOpError> {
    let lock = server_lock(server_id);
    let _guard = lock.lock().await;

    let (acme_path, backups_dir) = acme_paths(ctx, data_dir).await;
    let Some(bytes) = read_acme_bytes_limited(ctx, &acme_path).await? else {
        return Err(AcmeOpError::Acme(AcmeError::FileNotFound));
    };
    let text = String::from_utf8(bytes).map_err(|_| AcmeError::InvalidUtf8)?;
    let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let (updated, deleted) = remove_certs_from_json(&text, &id_refs)?;

    let snapshot = write_snapshot_remote(ctx, &backups_dir, text.as_bytes()).await?;
    ctx.write_file_atomic_mode(&acme_path, updated.as_bytes(), 0o600).await?;
    prune_snapshots_remote(ctx, &backups_dir).await;

    let (proxy_reloaded, warning) = reload_traefik_after_acme_change(ctx).await;
    info!(
        deleted = deleted.len(),
        snapshot = %snapshot.name,
        proxy_reloaded,
        "deleted ACME certificate(s) and updated acme.json"
    );

    Ok(DeleteCertificatesResult { deleted, snapshot: Some(snapshot), proxy_reloaded, warning })
}

/// Restore a named snapshot over `acme.json` on `ctx` (DOM-011).
///
/// Reads and validates the chosen snapshot first (before any pruning),
/// snapshots the current `acme.json` even if corrupted, atomically replaces
/// `acme.json` with mode `0600`, prunes old snapshots, and restarts Traefik.
#[instrument(skip(ctx), fields(server_id = ?server_id, snapshot = %snapshot_name))]
pub async fn restore_snapshot(
    ctx: &ServerContext,
    server_id: Option<&str>,
    data_dir: &str,
    snapshot_name: &str,
) -> Result<RestoreSnapshotResult, AcmeOpError> {
    if !is_valid_snapshot_name(snapshot_name) {
        return Err(AcmeOpError::Acme(AcmeError::InvalidSnapshotName {
            name: snapshot_name.to_owned(),
        }));
    }

    let lock = server_lock(server_id);
    let _guard = lock.lock().await;

    let (acme_path, backups_dir) = acme_paths(ctx, data_dir).await;
    let base = OxployPath::new(&backups_dir).map_err(|e| AcmeError::InvalidPath(e.to_string()))?;
    let snap_path =
        base.resolve(snapshot_name).map_err(|e| AcmeError::InvalidPath(e.to_string()))?;

    // Read and validate the snapshot BEFORE taking a pre-restore backup or
    // pruning, since pruning might delete this snapshot if it is the oldest.
    let Some(snapshot_bytes) = read_acme_bytes_limited(ctx, &snap_path).await? else {
        return Err(AcmeOpError::Acme(AcmeError::SnapshotNotFound {
            name: snapshot_name.to_owned(),
        }));
    };
    let snapshot_text = std::str::from_utf8(&snapshot_bytes).map_err(|_| AcmeError::InvalidUtf8)?;
    let parsed_certs = parse_certificates(snapshot_text)?;

    let pre_restore_snapshot = match read_acme_bytes_limited(ctx, &acme_path).await? {
        Some(current_bytes) => {
            Some(write_snapshot_remote(ctx, &backups_dir, &current_bytes).await?)
        }
        None => None,
    };

    ctx.write_file_atomic_mode(&acme_path, &snapshot_bytes, 0o600).await?;
    prune_snapshots_remote(ctx, &backups_dir).await;

    let (proxy_reloaded, warning) = reload_traefik_after_acme_change(ctx).await;
    info!(
        restored = %snapshot_name,
        certificates = parsed_certs.len(),
        proxy_reloaded,
        "restored acme.json from snapshot"
    );

    Ok(RestoreSnapshotResult {
        restored_snapshot: snapshot_name.to_owned(),
        pre_restore_snapshot,
        certificates_count: parsed_certs.len(),
        proxy_reloaded,
        warning,
    })
}

/// Delete a named `acme.json` snapshot from `ctx` (DOM-011).
#[instrument(skip(ctx), fields(server_id = ?server_id, snapshot = %snapshot_name))]
pub async fn delete_snapshot(
    ctx: &ServerContext,
    server_id: Option<&str>,
    data_dir: &str,
    snapshot_name: &str,
) -> Result<(), AcmeOpError> {
    if !is_valid_snapshot_name(snapshot_name) {
        return Err(AcmeOpError::Acme(AcmeError::InvalidSnapshotName {
            name: snapshot_name.to_owned(),
        }));
    }

    let lock = server_lock(server_id);
    let _guard = lock.lock().await;

    let (_, backups_dir) = acme_paths(ctx, data_dir).await;
    let base = OxployPath::new(&backups_dir).map_err(|e| AcmeError::InvalidPath(e.to_string()))?;
    let snap_path =
        base.resolve(snapshot_name).map_err(|e| AcmeError::InvalidPath(e.to_string()))?;

    if !ctx.files().exists(&snap_path).await? {
        return Err(AcmeOpError::Acme(AcmeError::SnapshotNotFound {
            name: snapshot_name.to_owned(),
        }));
    }
    ctx.files().remove(&snap_path).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// DOM-012: Certificate expiry alerts (14 days before any certificate expires)
// ---------------------------------------------------------------------------

/// Inspect certificates across all servers and alert 14 days before expiry (DOM-012).
///
/// Checks Traefik ACME stores, Caddy certificate stores, custom uploaded
/// certificates, and internal CA/server certificates, raising a
/// [`NotificationEvent::CertificateExpiring`] alert for each certificate
/// expiring within [`EXPIRY_ALERT_DAYS`] days. Alerts are deduplicated per
/// `(certificate_key, expires_at)` in `{data_dir}/traefik/cert-expiry-alerts.json`
/// so daily runs alert once per expiry window and alert again after renewal.
#[instrument(skip(db))]
pub async fn check_certificate_expiry(
    db: &DatabaseConnection,
    data_dir: &str,
) -> CertificateExpiryReport {
    let now = OffsetDateTime::now_utc();
    let state_path = PathBuf::from(data_dir).join(EXPIRY_STATE_FILE);
    let mut told: HashMap<String, String> = std::fs::read(&state_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();

    let mut report = CertificateExpiryReport::default();
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut checked_prefixes: Vec<String> = Vec::new();

    let servers = match find_all_servers(db).await {
        Ok(list) => list,
        Err(e) => {
            warn!(error = %e, "certificate expiry check could not load servers");
            Vec::new()
        }
    };
    let server_names: HashMap<String, String> =
        servers.iter().map(|s| (s.server_id.clone(), s.name.clone())).collect();

    // 1. Proxy-managed certificates on local host and every remote server.
    let mut targets: Vec<(String, Option<String>, String)> =
        vec![("local".to_owned(), None, String::new())];
    for s in &servers {
        targets.push((s.server_id.clone(), Some(s.server_id.clone()), s.name.clone()));
    }

    for (server_key, server_id, server_name) in targets {
        let proxy_type = proxy_type_for_server(db, server_id.as_deref()).await;
        match proxy_type {
            ProxyType::Traefik => {
                let ctx = match ServerContext::resolve(db, server_id.as_deref()).await {
                    Ok(ctx) => ctx,
                    Err(e) => {
                        warn!(server = %server_key, error = %e, "skipping Traefik certificate expiry check: server unreachable");
                        report.skipped_servers += 1;
                        continue;
                    }
                };
                let (acme_path, _) = acme_paths(&ctx, data_dir).await;
                let read_res = read_acme_bytes_limited(&ctx, &acme_path).await;
                ctx.close().await;

                let certs = match read_res {
                    Ok(None) => Vec::new(),
                    Ok(Some(bytes)) => match String::from_utf8(bytes)
                        .map_err(|_| AcmeError::InvalidUtf8)
                        .and_then(|t| parse_certificates_at(&t, now))
                    {
                        Ok(list) => list,
                        Err(e) => {
                            warn!(server = %server_key, error = %e, "skipping Traefik certificate expiry check: acme.json unreadable");
                            report.skipped_servers += 1;
                            continue;
                        }
                    },
                    Err(e) => {
                        warn!(server = %server_key, error = %e, "skipping Traefik certificate expiry check");
                        report.skipped_servers += 1;
                        continue;
                    }
                };

                let prefix = format!("acme:{server_key}:");
                checked_prefixes.push(prefix.clone());

                for cert in certs {
                    let Some(expires_at) = cert.expires_at.as_deref() else {
                        continue;
                    };
                    report.checked += 1;
                    let key = format!("{prefix}{}:{}", cert.resolver, cert.main_domain);
                    seen_keys.insert(key.clone());

                    if cert.expiring_soon {
                        report.expiring += 1;
                        let days_left = u32::try_from(cert.expires_in_days.unwrap_or(0).max(0))
                            .unwrap_or(u32::MAX);
                        if maybe_alert_expiry(
                            db,
                            &mut told,
                            &key,
                            CertificateSource::on(&server_key, &server_name),
                            &cert.main_domain,
                            expires_at,
                            days_left,
                        )
                        .await
                        {
                            report.alerted += 1;
                        }
                    } else {
                        told.remove(&key);
                    }
                }
            }
            ProxyType::Caddy => {
                let ctx = match ServerContext::resolve(db, server_id.as_deref()).await {
                    Ok(ctx) => ctx,
                    Err(e) => {
                        warn!(server = %server_key, error = %e, "skipping Caddy certificate expiry check: server unreachable");
                        report.skipped_servers += 1;
                        continue;
                    }
                };
                let caddy_certs = scan_caddy_certificates(&ctx, data_dir).await;
                ctx.close().await;

                match caddy_certs {
                    Ok(items) => {
                        let prefix = format!("caddy:{server_key}:");
                        checked_prefixes.push(prefix.clone());
                        for (domain_label, not_after) in items {
                            report.checked += 1;
                            let key = format!("{prefix}{domain_label}");
                            seen_keys.insert(key.clone());
                            evaluate_expiry(
                                db,
                                &mut told,
                                &mut report,
                                &key,
                                CertificateSource::on(&server_key, &server_name),
                                &domain_label,
                                not_after,
                                now,
                            )
                            .await;
                        }
                    }
                    Err(e) => {
                        warn!(server = %server_key, error = %e, "skipping Caddy certificate expiry check");
                        report.skipped_servers += 1;
                    }
                }
            }
            ProxyType::None => {}
        }
    }

    // 2. Custom uploaded certificates (`certificate` table — public chain only,
    // never touches `private_key`).
    match certificate::Entity::find().all(db).await {
        Ok(rows) => {
            checked_prefixes.push("custom:".to_owned());
            for row in rows {
                let key = format!("custom:{}", row.certificate_id);
                let pem = match crate::secrets::decrypt_stored(&row.certificate_data) {
                    Ok(text) => text,
                    Err(e) => {
                        warn!(
                            certificate_id = %row.certificate_id,
                            error = %e,
                            "could not decrypt stored certificate chain for expiry check"
                        );
                        seen_keys.insert(key);
                        continue;
                    }
                };
                let Some(meta) = parse_pem_x509_metadata(pem.as_bytes()) else {
                    continue;
                };
                report.checked += 1;
                seen_keys.insert(key.clone());
                let server_name = row
                    .server_id
                    .as_deref()
                    .and_then(|id| server_names.get(id))
                    .map_or("", String::as_str);
                let domain_label = meta
                    .subject_cn
                    .as_deref()
                    .or_else(|| meta.dns_sans.first().map(String::as_str))
                    .unwrap_or(&row.name);
                evaluate_expiry(
                    db,
                    &mut told,
                    &mut report,
                    &key,
                    CertificateSource {
                        server_name,
                        server_id: None,
                        organization_id: Some(&row.organization_id),
                    },
                    domain_label,
                    meta.not_after,
                    now,
                )
                .await;
            }
        }
        Err(e) => {
            warn!(error = %e, "certificate expiry check could not load uploaded certificates");
        }
    }

    // 3. Internal CA and server-issued certificates (`server_certificate` table).
    match server_certificate::Entity::find().all(db).await {
        Ok(rows) => {
            checked_prefixes.push("server_ca:".to_owned());
            for row in rows {
                report.checked += 1;
                let key = format!("server_ca:{}", row.id);
                seen_keys.insert(key.clone());
                let server_name =
                    server_names.get(&row.server_id).map_or(row.server_id.as_str(), String::as_str);
                let domain_label = if row.is_ca {
                    format!("{} (Internal CA)", row.common_name)
                } else {
                    row.common_name.clone()
                };
                let not_after = row.valid_until.to_offset(UtcOffset::UTC);
                evaluate_expiry(
                    db,
                    &mut told,
                    &mut report,
                    &key,
                    CertificateSource::on(&row.server_id, server_name),
                    &domain_label,
                    not_after,
                    now,
                )
                .await;
            }
        }
        Err(e) => {
            warn!(error = %e, "certificate expiry check could not load server CA certificates");
        }
    }

    // Drop dedup records for certificates removed from checked sources, while
    // keeping records for temporarily unreachable servers.
    told.retain(|k, _| {
        let was_checked = checked_prefixes.iter().any(|p| k.starts_with(p));
        !was_checked || seen_keys.contains(k)
    });

    if let Some(parent) = state_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(&told)
        && let Err(e) = oxploy_traefik::writer::write_raw_config(&state_path, &bytes)
    {
        warn!(path = %state_path.display(), error = %e, "could not persist certificate expiry alert state");
    }

    info!(
        checked = report.checked,
        expiring = report.expiring,
        alerted = report.alerted,
        skipped_servers = report.skipped_servers,
        "certificate expiry check complete"
    );
    report
}

#[derive(Clone, Copy)]
struct CertificateSource<'a> {
    server_name: &'a str,
    server_id: Option<&'a str>,
    organization_id: Option<&'a str>,
}

impl<'a> CertificateSource<'a> {
    fn on(server_id: &'a str, server_name: &'a str) -> Self {
        Self { server_name, server_id: Some(server_id), organization_id: None }
    }
}

#[allow(clippy::too_many_arguments)]
async fn evaluate_expiry(
    db: &DatabaseConnection,
    told: &mut HashMap<String, String>,
    report: &mut CertificateExpiryReport,
    key: &str,
    source: CertificateSource<'_>,
    domain_label: &str,
    not_after: OffsetDateTime,
    now: OffsetDateTime,
) {
    if is_expiring_within(not_after, now, EXPIRY_ALERT_DAYS) {
        report.expiring += 1;
        let expires_at = format_utc_rfc3339(not_after);
        let days_left = u32::try_from(days_until_expiry(not_after, now).max(0)).unwrap_or(u32::MAX);
        if maybe_alert_expiry(db, told, key, source, domain_label, &expires_at, days_left).await {
            report.alerted += 1;
        }
    } else {
        told.remove(key);
    }
}

async fn maybe_alert_expiry(
    db: &DatabaseConnection,
    told: &mut HashMap<String, String>,
    key: &str,
    source: CertificateSource<'_>,
    domain_label: &str,
    expires_at: &str,
    days_left: u32,
) -> bool {
    if told.get(key).is_some_and(|prev| prev == expires_at) {
        return false;
    }
    let mut message =
        certificate_expiring_message(source.server_name, domain_label, expires_at, days_left);
    message.server_id = source.server_id.map(ToOwned::to_owned);
    message.owner_organization_id = source.organization_id.map(ToOwned::to_owned);
    crate::notify_event(db, NotificationEvent::CertificateExpiring, message).await;
    told.insert(key.to_owned(), expires_at.to_owned());
    true
}

/// Scan Caddy's managed certificate directory for public `.crt` files only
/// (never reads `.key` files) and return `(domain, not_after)` pairs.
async fn scan_caddy_certificates(
    ctx: &ServerContext,
    data_dir: &str,
) -> Result<Vec<(String, OffsetDateTime)>, InfraError> {
    let cert_root = PathBuf::from(data_dir).join("caddy/data/caddy/certificates");
    let crt_paths = find_crt_files(ctx, &cert_root).await?;
    let mut results = Vec::new();
    for path in crt_paths {
        let Some(size) = ctx.file_size(&path).await? else {
            continue;
        };
        if size > MAX_CADDY_CERT_SIZE {
            continue;
        }
        let Ok(bytes) = ctx.files().read(&path).await else {
            continue;
        };
        let Some(meta) = parse_pem_x509_metadata(&bytes) else {
            continue;
        };
        let label = meta
            .subject_cn
            .or_else(|| meta.dns_sans.into_iter().next())
            .or_else(|| path.file_stem().and_then(|s| s.to_str()).map(str::to_owned))
            .unwrap_or_else(|| "unknown".to_owned());
        results.push((label, meta.not_after));
    }
    Ok(results)
}

async fn find_crt_files(ctx: &ServerContext, root: &Path) -> Result<Vec<PathBuf>, InfraError> {
    if ctx.is_local() {
        let mut found = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let mut entries = match tokio::fs::read_dir(&dir).await {
                Ok(e) => e,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(InfraError::Io(e)),
            };
            while let Some(entry) = entries.next_entry().await.map_err(InfraError::Io)? {
                let path = entry.path();
                let meta = entry.metadata().await.map_err(InfraError::Io)?;
                if meta.is_dir() {
                    stack.push(path);
                } else if meta.is_file() && path.extension().and_then(|e| e.to_str()) == Some("crt")
                {
                    found.push(path);
                }
            }
        }
        return Ok(found);
    }

    let Some(root_str) = root.to_str() else {
        return Err(InfraError::InvalidPath(root.to_path_buf()));
    };
    let quoted = shell_quote(root_str);
    let out = ctx
        .executor()
        .exec(&format!("if [ -d {quoted} ]; then find {quoted} -type f -name '*.crt'; fi"))
        .await?;
    if out.exit_code != 0 {
        return Err(InfraError::OperationFailed(format!(
            "find Caddy certificates failed (exit {}): {}",
            out.exit_code,
            out.stderr.trim()
        )));
    }
    Ok(out.stdout.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect())
}
