use std::path::{Path, PathBuf};

use super::{
    DATA_KEY_FILE, InstanceBackupError, PanelDatabase, Unpacked, apply_files, key_fingerprint,
    refused, unpack,
};
use crate::private_fs;
use crate::update::is_newer;

/// What to restore, and where.
#[derive(Clone)]
pub struct RestoreOptions {
    /// The archive file.
    pub archive: PathBuf,
    /// The data directory of the panel.
    pub data_dir: PathBuf,
    /// The database of the panel.
    pub database_url: String,
    /// The data key of the panel that made the backup.
    pub data_key: Option<String>,
    /// The version of the running panel.
    pub panel_version: String,
    /// Where `pg_restore` is, when it is not the database container or PATH.
    pub pg_bin_dir: Option<PathBuf>,
}

impl std::fmt::Debug for RestoreOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestoreOptions")
            .field("archive", &self.archive)
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

/// What a restore did.
#[derive(Debug)]
pub struct RestoreReport {
    /// Whether the database was restored.
    pub database: bool,
    /// The name the replaced database is kept under.
    pub previous_database: Option<String>,
    /// Where the replaced files are.
    pub kept_files: Option<PathBuf>,
    /// Files of this host that were not replaced.
    pub left: Vec<String>,
    /// Whether the data key was written to the data directory.
    pub key_written: bool,
}

fn key_in_file(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines().find_map(|line| {
        let value = line.trim().strip_prefix("OXPLOY_DATA_KEY=")?;
        let value = value.trim_matches(['\'', '"']);
        (!value.is_empty()).then(|| value.to_owned())
    })
}

fn matching_key(
    unpacked: &Unpacked,
    given: Option<&str>,
    data_dir: &Path,
) -> Result<Option<String>, InstanceBackupError> {
    let Some(wanted) =
        unpacked.manifest.as_ref().and_then(|manifest| manifest.data_key_fingerprint.as_deref())
    else {
        return Ok(None);
    };
    let candidates = [
        given.map(str::to_owned),
        unpacked.data_key.clone(),
        key_in_file(&data_dir.join(DATA_KEY_FILE)),
    ];
    let found = candidates
        .into_iter()
        .flatten()
        .map(|key| key.trim().to_owned())
        .find(|key| key_fingerprint(key) == wanted);
    if unpacked.dump.is_none() {
        return Ok(found.filter(|_| key_in_file(&data_dir.join(DATA_KEY_FILE)).is_none()));
    }
    found.map(Some).ok_or_else(|| {
        refused(
            "the secrets in this backup are sealed under a data key that was not given: pass \
             the OXPLOY_DATA_KEY of the panel that made the backup",
        )
    })
}

fn write_key(data_dir: &Path, kept: &Path, key: &str) -> Result<bool, InstanceBackupError> {
    use std::io::Write as _;

    let path = data_dir.join(DATA_KEY_FILE);
    if key_in_file(&path).as_deref() == Some(key) {
        return Ok(false);
    }
    if key.contains(['\'', '\n']) {
        return Err(refused("the data key holds characters no key has"));
    }
    if path.exists() {
        private_fs::create_dir_all(kept)?;
        std::fs::copy(&path, kept.join(DATA_KEY_FILE))?;
    }
    let mut file = private_fs::create_file(&path)?;
    writeln!(file, "OXPLOY_DATA_KEY='{key}'")?;
    Ok(true)
}

async fn refuse_a_running_panel(
    database: &PanelDatabase,
    admin: &sea_orm::DatabaseConnection,
) -> Result<(), InstanceBackupError> {
    let clients = database.clients(admin).await?;
    if clients > 0 {
        return Err(refused(format!(
            "{clients} client(s) are connected to the database {}: stop the panel (and close any \
             other client) before restoring",
            database.name()
        )));
    }
    Ok(())
}

async fn restore_from(
    options: &RestoreOptions,
    database: &PanelDatabase,
    staging: &Path,
    tag: &str,
) -> Result<RestoreReport, InstanceBackupError> {
    let archive = options.archive.clone();
    let into = staging.to_path_buf();
    let unpacked = tokio::task::spawn_blocking(move || unpack(&archive, &into))
        .await
        .map_err(std::io::Error::other)??;
    if let Some(manifest) = &unpacked.manifest
        && is_newer(&manifest.panel_version, &options.panel_version)
    {
        return Err(refused(format!(
            "the backup was made by version {}, newer than this {}: restore it with that version",
            manifest.panel_version, options.panel_version
        )));
    }
    let key = matching_key(&unpacked, options.data_key.as_deref(), &options.data_dir)?;
    let admin = database.admin().await?;
    refuse_a_running_panel(database, &admin).await?;

    let loaded = match &unpacked.dump {
        Some(dump) => {
            let beside = database.create_beside(&admin, tag).await?;
            if let Err(e) = database.load(&beside, dump).await {
                PanelDatabase::drop_database(&admin, &beside).await?;
                return Err(e);
            }
            Some(beside)
        }
        None => None,
    };

    let kept = options.data_dir.join(format!("restore-backup-{tag}"));
    let key_file = options.data_dir.join(DATA_KEY_FILE);
    let had_key_file = key_file.exists();
    let outcome = async {
        refuse_a_running_panel(database, &admin).await?;
        let applied = apply_files(&unpacked.files, &options.data_dir, &kept)?;
        let replaced = applied.kept.clone();
        let left = applied.left.clone();
        let written =
            key.as_ref().map_or(Ok(false), |key| write_key(&options.data_dir, &kept, key));
        let swapped = match (&written, &loaded) {
            (Ok(_), Some(beside)) => database.swap(&admin, beside, tag).await,
            _ => Ok(None),
        };
        match (written, swapped) {
            (Ok(key_written), Ok(previous_database)) => Ok(RestoreReport {
                database: loaded.is_some(),
                previous_database,
                kept_files: replaced.or_else(|| kept.is_dir().then(|| kept.clone())),
                left,
                key_written,
            }),
            (Err(e), _) | (_, Err(e)) => {
                applied.undo()?;
                if kept.join(DATA_KEY_FILE).is_file() {
                    std::fs::copy(kept.join(DATA_KEY_FILE), &key_file)?;
                } else if !had_key_file && key_file.exists() {
                    std::fs::remove_file(&key_file)?;
                }
                Err(e)
            }
        }
    }
    .await;
    if outcome.is_err()
        && let Some(beside) = &loaded
    {
        PanelDatabase::drop_database(&admin, beside).await?;
    }
    outcome
}

/// Restore the database and files of the panel from an archive.
pub async fn restore_instance(
    options: &RestoreOptions,
) -> Result<RestoreReport, InstanceBackupError> {
    let database = PanelDatabase::detect(&options.database_url, options.pg_bin_dir.clone()).await?;
    let tag = chrono::Utc::now().format("%Y%m%d%H%M%S").to_string();
    let staging = options.data_dir.join(format!(".restore-staging-{}", ulid::Ulid::new()));
    private_fs::create_dir_all(&staging)?;
    let outcome = restore_from(options, &database, &staging, &tag).await;
    if let Err(e) = std::fs::remove_dir_all(&staging) {
        tracing::warn!(error = %e, staging = %staging.display(), "staging directory not removed");
    }
    outcome
}
