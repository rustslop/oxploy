//! The resource sync engine (AUT-005..007, P20.S05).
//!
//! A sync reads a desired TOML document — from a Git repository cloned
//! on a server through `ServerContext`, or from TOML pasted in the UI
//! — diffs it against the panel ([`oxploy_domain::automation::compute_diff`]),
//! and applies only on approval or when auto-apply is on. Deletes are
//! listed only when the sync enables them (off by default), creates and
//! updates apply in dependency order, and applying a diff makes the
//! next diff empty. UI changes commit back to the repository as one
//! TOML file (AUT-007) or back into the stored UI text.

use std::path::Path;

use oxploy_domain::automation::{ResourceDocument, SyncDiff, compute_diff};
use oxploy_infra::db::entities::resource_sync;
use oxploy_infra::process::ProcessExecutor;
use oxploy_infra::server::{FileApi, ServerContext};
use sea_orm::{ActiveModelTrait, DatabaseConnection, EntityTrait, Set};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tracing::{instrument, warn};

use crate::automation_config::{self, ApplyOptions, ApplyReport, ConfigError};
use crate::{JobError, JobResult};

/// Payload of an `automation_sync` job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncJob {
    /// The sync to run.
    pub sync_id: String,
    /// `preview`, `apply` or `run` (preview, plus apply when auto-apply is on).
    pub mode: String,
    /// Canonical data directory (the clone of a Git source lives under it).
    pub data_dir: String,
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn config_err(error: ConfigError) -> JobError {
    match error {
        ConfigError::Database(e) => JobError::Database(e),
        other => JobError::Other(other.to_string()),
    }
}

/// Load the desired document for a sync, from its Git repository or its UI text.
#[instrument(skip(db, sync), fields(sync_id = %sync.id, source = %sync.source_type))]
pub async fn load_desired(
    db: &DatabaseConnection,
    sync: &resource_sync::Model,
    data_dir: &str,
) -> JobResult<ResourceDocument> {
    match sync.source_type.as_str() {
        "ui" => {
            let text = sync.toml_text.as_deref().unwrap_or("");
            automation_config::parse_document(text).map_err(config_err)
        }
        "git" => load_git_document(db, sync, data_dir).await,
        other => {
            Err(JobError::Other(format!("unknown sync source '{other}' (expected git or ui)")))
        }
    }
}

fn sync_clone_dir(sync: &resource_sync::Model, data_dir: &str) -> String {
    format!("{}/sync/{}", data_dir.trim_end_matches('/'), sync.id)
}

/// Clone or pull the sync's repository on its server; returns the context and clone dir.
async fn checkout(
    db: &DatabaseConnection,
    sync: &resource_sync::Model,
    data_dir: &str,
) -> JobResult<(ServerContext, String)> {
    let url = sync
        .git_url
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| JobError::Other("a git sync needs git_url".into()))?
        .to_owned();
    let ctx =
        ServerContext::resolve(db, sync.server_id.as_deref()).await.map_err(JobError::Infra)?;
    let dir = sync_clone_dir(sync, data_dir);
    let executor = ctx.executor();
    let probe = format!("if [ -d {}/.git ]; then echo present; fi", shell_quote(&dir));
    let probe_out = executor.exec(&probe).await.map_err(JobError::Infra)?;
    let branch = sync.branch.as_deref().filter(|s| !s.trim().is_empty());
    let command = if probe_out.stdout.trim() == "present" {
        branch.map_or_else(
            || format!("git -C {} pull --ff-only", shell_quote(&dir)),
            |branch| {
                format!(
                    "git -C {} fetch origin {} && git -C {} checkout {} && git -C {} pull --ff-only origin {}",
                    shell_quote(&dir),
                    shell_quote(branch),
                    shell_quote(&dir),
                    shell_quote(branch),
                    shell_quote(&dir),
                    shell_quote(branch)
                )
            },
        )
    } else {
        branch.map_or_else(
            || {
                format!(
                    "mkdir -p {} && git clone {} {}",
                    shell_quote(&parent_dir(&dir)),
                    shell_quote(&url),
                    shell_quote(&dir)
                )
            },
            |branch| {
                format!(
                    "mkdir -p {} && git clone --branch {} --single-branch {} {}",
                    shell_quote(&parent_dir(&dir)),
                    shell_quote(branch),
                    shell_quote(&url),
                    shell_quote(&dir)
                )
            },
        )
    };
    let out = executor.exec(&command).await.map_err(JobError::Infra)?;
    if out.exit_code != 0 {
        return Err(JobError::Other(format!(
            "could not clone or pull the sync repository (exit {}): {}{}",
            out.exit_code, out.stdout, out.stderr
        )));
    }
    Ok((ctx, dir))
}

fn parent_dir(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((parent, _)) if !parent.is_empty() => parent.to_owned(),
        _ => ".".to_owned(),
    }
}

async fn load_git_document(
    db: &DatabaseConnection,
    sync: &resource_sync::Model,
    data_dir: &str,
) -> JobResult<ResourceDocument> {
    let (ctx, dir) = checkout(db, sync, data_dir).await?;
    let rel = sync.repo_path.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("oxploy.toml");
    let full = format!("{}/{rel}", dir.trim_end_matches('/'));
    let executor = ctx.executor().clone();
    // A directory of TOML files or one file: ask the server which.
    let probe = format!(
        "if [ -d {0} ]; then echo dir; elif [ -f {0} ]; then echo file; fi",
        shell_quote(&full)
    );
    let probe_out = executor.exec(&probe).await.map_err(JobError::Infra)?;
    match probe_out.stdout.trim() {
        "file" => {
            let bytes = ctx.files().read(Path::new(&full)).await.map_err(JobError::Infra)?;
            let text = String::from_utf8_lossy(&bytes);
            automation_config::parse_document(&text).map_err(config_err)
        }
        "dir" => {
            let list = format!("ls {}/*.toml 2>/dev/null", shell_quote(&full));
            let out = executor.exec(&list).await.map_err(JobError::Infra)?;
            let mut merged = ResourceDocument::new(Vec::new());
            for file in out.stdout.lines().filter(|l| !l.trim().is_empty()) {
                let bytes =
                    ctx.files().read(Path::new(file.trim())).await.map_err(JobError::Infra)?;
                let doc = automation_config::parse_document(&String::from_utf8_lossy(&bytes))
                    .map_err(config_err)?;
                merged.resources.extend(doc.resources);
            }
            Ok(merged)
        }
        _ => Err(JobError::Other(format!(
            "the sync repository has no TOML at '{rel}' in its checkout"
        ))),
    }
}

/// The existing entries a sync diffs against: everything in its
/// organization scope except created or deleted a sync never proposes
/// deleting the organization the scope is anchored on.
#[allow(clippy::large_futures)]
async fn existing_entries(
    db: &DatabaseConnection,
    sync: &resource_sync::Model,
) -> JobResult<Vec<oxploy_domain::automation::ResourceEntry>> {
    let mut entries = automation_config::export_all(db, sync.organization_id.as_deref())
        .await
        .map_err(config_err)?;
    entries.retain(|e| e.resource_type != "organization");
    Ok(entries)
}

/// Compute the sync's diff and store it as its pending preview.
#[instrument(skip(db, sync, data_dir))]
#[allow(clippy::large_futures)]
pub async fn compute_preview(
    db: &DatabaseConnection,
    sync: &resource_sync::Model,
    data_dir: &str,
) -> JobResult<SyncDiff> {
    let desired = load_desired(db, sync, data_dir).await?;
    let existing = existing_entries(db, sync).await?;
    let diff = compute_diff(&desired.resources, &existing, sync.delete_enabled);
    let mut active: resource_sync::ActiveModel = sync.clone().into();
    active.pending_diff =
        Set(Some(serde_json::to_value(&diff).map_err(|e| JobError::Other(e.to_string()))?));
    active.updated_at = Set(now());
    active.update(db).await.map_err(JobError::Database)?;
    Ok(diff)
}

/// Apply a sync: preview first, then create/update in dependency order
/// and delete (only when deletes are enabled) in reverse order.
#[instrument(skip(db, sync, opts, data_dir))]
#[allow(clippy::large_futures)]
pub async fn apply_sync(
    db: &DatabaseConnection,
    sync: &resource_sync::Model,
    opts: &ApplyOptions,
    data_dir: &str,
) -> JobResult<ApplyReport> {
    let desired = load_desired(db, sync, data_dir).await?;
    let existing = existing_entries(db, sync).await?;
    let diff = compute_diff(&desired.resources, &existing, sync.delete_enabled);

    let mut report = automation_config::apply_document(db, &desired, opts).await;

    if sync.delete_enabled {
        for delete in &diff.deletes {
            let Some(id) = &delete.id else {
                continue;
            };
            match automation_config::delete_resource(db, &delete.resource_type, id).await {
                Ok(()) => {}
                Err(e) => report
                    .errors
                    .push(format!("delete {}/{}: {e}", delete.resource_type, delete.name)),
            }
        }
    }

    let mut active: resource_sync::ActiveModel = sync.clone().into();
    active.pending_diff =
        Set(Some(serde_json::to_value(&diff).map_err(|e| JobError::Other(e.to_string()))?));
    active.last_applied_at = Set(Some(now()));
    active.updated_at = Set(now());
    if let Err(e) = active.update(db).await {
        warn!(sync_id = %sync.id, error = %e, "could not stamp the applied sync");
    }
    Ok(report)
}

/// Commit the panel's current resources back to the sync's repository (AUT-007).
///
/// One TOML file holding every resource in scope; for a UI source the
/// same export replaces the stored TOML text. Returns the commit the
/// push landed on (or `ui` for a UI source).
#[instrument(skip(db, sync, data_dir))]
#[allow(clippy::large_futures)]
pub async fn commit_back(
    db: &DatabaseConnection,
    sync: &resource_sync::Model,
    data_dir: &str,
) -> JobResult<String> {
    let entries = automation_config::export_all(db, sync.organization_id.as_deref())
        .await
        .map_err(config_err)?;
    let doc = ResourceDocument::new(entries);
    let text = automation_config::document_to_toml(&doc).map_err(config_err)?;

    if sync.source_type == "ui" {
        let mut active: resource_sync::ActiveModel = sync.clone().into();
        active.toml_text = Set(Some(text));
        active.updated_at = Set(now());
        active.update(db).await.map_err(JobError::Database)?;
        return Ok("ui".to_owned());
    }

    let (ctx, dir) = checkout(db, sync, data_dir).await?;
    let rel = sync.repo_path.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("oxploy.toml");
    let rel_path = if rel.rsplit('.').next().is_some_and(|ext| ext.eq_ignore_ascii_case("toml")) {
        rel.to_owned()
    } else {
        format!("{}/oxploy.toml", rel.trim_end_matches('/'))
    };
    let full = format!("{}/{rel_path}", dir.trim_end_matches('/'));
    let executor = ctx.executor().clone();
    let mkdir = format!("mkdir -p {}", shell_quote(&parent_dir(&full)));
    executor.exec(&mkdir).await.map_err(JobError::Infra)?;
    ctx.files().write(Path::new(&full), text.as_bytes()).await.map_err(JobError::Infra)?;

    let commit = format!(
        "git -C {} add {} && git -C {} -c user.email={} -c user.name={} commit -m {}",
        shell_quote(&dir),
        shell_quote(&rel_path),
        shell_quote(&dir),
        shell_quote("sync@oxploy.local"),
        shell_quote("Oxploy Sync"),
        shell_quote("oxploy: sync resources from the panel")
    );
    let out = executor.exec(&commit).await.map_err(JobError::Infra)?;
    if out.exit_code != 0 && !format!("{}{}", out.stdout, out.stderr).contains("nothing to commit")
    {
        return Err(JobError::Other(format!(
            "committing the sync export failed (exit {}): {}{}",
            out.exit_code, out.stdout, out.stderr
        )));
    }
    if out.exit_code == 0 {
        let push_target = sync.branch.as_deref().filter(|s| !s.trim().is_empty()).unwrap_or("HEAD");
        let push = format!("git -C {} push origin {}", shell_quote(&dir), shell_quote(push_target));
        let pushed = executor.exec(&push).await.map_err(JobError::Infra)?;
        if pushed.exit_code != 0 {
            return Err(JobError::Other(format!(
                "pushing the sync export failed (exit {}): {}{}",
                pushed.exit_code, pushed.stdout, pushed.stderr
            )));
        }
    }
    let head = format!("git -C {} rev-parse HEAD", shell_quote(&dir));
    let out = executor.exec(&head).await.map_err(JobError::Infra)?;
    Ok(out.stdout.trim().to_owned())
}

/// Run an `automation_sync` job.
#[instrument(skip(db, payload))]
#[allow(clippy::large_futures)]
pub async fn run_sync_job(
    db: &DatabaseConnection,
    payload: SyncJob,
    actor_user_id: Option<&str>,
) -> JobResult<serde_json::Value> {
    let Some(sync) = resource_sync::Entity::find_by_id(payload.sync_id.clone()).one(db).await?
    else {
        return Err(JobError::NotFound {
            resource_type: "resource sync".into(),
            id: payload.sync_id,
        });
    };
    let opts = ApplyOptions {
        organization_id: sync.organization_id.clone(),
        owner_user_id: actor_user_id.unwrap_or("automation-sync").to_owned(),
    };
    let (summary, diff) = if payload.mode.as_str() == "apply" {
        let report = apply_sync(db, &sync, &opts, &payload.data_dir).await?;
        let diff = compute_diff(
            &load_desired(db, &sync, &payload.data_dir).await?.resources,
            &existing_entries(db, &sync).await?,
            sync.delete_enabled,
        );
        (
            format!(
                "applied: {} created, {} updated, {} error(s)",
                report.created.len(),
                report.updated.len(),
                report.errors.len()
            ),
            diff,
        )
    } else {
        let diff = compute_preview(db, &sync, &payload.data_dir).await?;
        if payload.mode == "run" && sync.auto_apply {
            let fresh = resource_sync::Entity::find_by_id(payload.sync_id.clone())
                .one(db)
                .await?
                .ok_or_else(|| JobError::Other("the sync vanished".into()))?;
            let report = apply_sync(db, &fresh, &opts, &payload.data_dir).await?;
            (
                format!(
                    "auto-applied: {} created, {} updated, {} error(s)",
                    report.created.len(),
                    report.updated.len(),
                    report.errors.len()
                ),
                diff,
            )
        } else {
            (
                format!(
                    "preview: {} to create, {} to update, {} to delete",
                    diff.creates.len(),
                    diff.updates.len(),
                    diff.deletes.len()
                ),
                diff,
            )
        }
    };
    Ok(serde_json::json!({
        "sync_id": payload.sync_id,
        "summary": summary,
        "diff": diff,
    }))
}
