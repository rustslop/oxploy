//! `oxploy migrate-secret` — re-encrypt secrets at rest after an
//! `OXPLOY_DATA_KEY` rotation.
//!
//! Maps to: dokploy/apps/dokploy/scripts/migrate-auth-secret.ts (the upstream
//! equivalent rotates `BETTER_AUTH_SECRET` over 2FA rows). In oxploy, TOTP
//! secrets are stored plaintext and backup codes are argon2-hashed, so
//! `OXPLOY_SECRET` rotation needs NO data migration; the values keyed on a
//! rotatable key are the `enc:`-prefixed AES-256-GCM fields protected by
//! `OXPLOY_DATA_KEY` (see `oxploy-api::crypto` / `oxploy_jobs::secrets`).
//!
//! Every `enc:` value in the database is re-encrypted under the new key in
//! ONE transaction, wherever it stands: a whole column, a string of JSON or a
//! line of a `.env` blob. The first value the old key cannot open fails the
//! whole migration and rolls it back (mirroring the upstream script), leaving
//! the data readable under the old key. Run this BEFORE restarting with the
//! new key:
//!
//! ```text
//! OXPLOY_OLD_DATA_KEY=<old hex> OXPLOY_NEW_DATA_KEY=<new hex> oxploy migrate-secret
//! ```
//!
//! Keys are read from the environment (preferred) or `--old`/`--new` flags
//! (argv is visible in `ps` output — prefer the env). Keys are never logged.

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use sea_orm::{
    ActiveModelTrait, DatabaseConnection, EntityName, EntityTrait, IdenStatic, IntoActiveModel,
    Set, TransactionTrait,
};

use crate::recover_secrets::{Seat, Table, place_of, sealed_rows, seats, tables, write_row};

/// The `enc:` prefix marking an AES-256-GCM value at rest (must match
/// `oxploy-api::crypto` / `oxploy_jobs::secrets`).
const ENC_PREFIX: &str = "enc:";

// ---------------------------------------------------------------------------
// Pure re-encryption helpers (unit-tested; no env / DB access)
// ---------------------------------------------------------------------------

/// Re-encrypt one stored value under a new key.
///
/// Values without the `enc:` prefix are plaintext (gradual-migration mode)
/// and are passed through UNCHANGED (`None`), exactly like
/// `crypto::decrypt_value` treats them at read time.
///
/// # Errors
///
/// Returns an error when the value claims `enc:` but cannot be decrypted
/// under the old key (wrong key / corrupted ciphertext) or re-encryption
/// fails.
pub fn reencrypt_value(old_key: &[u8], new_key: &[u8], stored: &str) -> Result<Option<String>> {
    let Some(ciphertext) = stored.strip_prefix(ENC_PREFIX) else {
        return Ok(None);
    };
    let plaintext = oxploy_auth::decrypt(old_key, ciphertext)?;
    let fresh = oxploy_auth::encrypt(new_key, &plaintext)?;
    Ok(Some(format!("{ENC_PREFIX}{fresh}")))
}

/// Re-encrypt every `enc:`-prefixed string found anywhere in a JSON value
/// (recursively), in place.
///
/// Covers the JSON-backed secret surfaces: `dns_provider.config` /
/// `vault_provider.config` (per-value encryption), `backup.metadata`
/// (`databasePassword`), and `sso_provider.oidc_config` (`client_secret`).
/// Plaintext strings pass through untouched.
///
/// Returns `true` when at least one value changed (callers skip the DB write
/// for untouched rows so legacy plaintext rows are not churned).
pub fn reencrypt_json(
    old_key: &[u8],
    new_key: &[u8],
    value: &mut serde_json::Value,
) -> Result<bool> {
    match value {
        serde_json::Value::String(s) => {
            let rotated = reencrypt_value(old_key, new_key, s)?;
            let changed = rotated.is_some();
            if let Some(fresh) = rotated {
                *s = fresh;
            }
            Ok(changed)
        }
        serde_json::Value::Array(items) => {
            let mut changed = false;
            for item in items {
                changed |= reencrypt_json(old_key, new_key, item)?;
            }
            Ok(changed)
        }
        serde_json::Value::Object(map) => {
            let mut changed = false;
            for item in map.values_mut() {
                changed |= reencrypt_json(old_key, new_key, item)?;
            }
            Ok(changed)
        }
        _ => Ok(false),
    }
}

/// Parse and validate a hex-encoded 32-byte data key.
pub fn parse_data_key(raw: &str) -> Result<Vec<u8>> {
    let key = oxploy_auth::parse_key(raw)?;
    if key.len() != 32 {
        bail!("data key must decode to 32 bytes, got {}", key.len());
    }
    Ok(key)
}

// ---------------------------------------------------------------------------
// Per-table migration (single transaction)
// ---------------------------------------------------------------------------

/// Per-table outcome counts.
#[derive(Debug, Default, Clone, Copy)]
pub struct TableSummary {
    /// Rows read for the table: every row of a table that is re-encrypted
    /// through its entity, and each row that holds a sealed value of any other.
    pub scanned: usize,
    /// Rows whose values were re-encrypted.
    pub rotated: usize,
}

/// Re-encrypt every `enc:` value in the database.
///
/// The tables that have an entity here are re-encrypted through it. Every
/// other column of the schema that can hold a sealed value is then walked for
/// `enc:` values as `oxploy recover-secrets` walks it, so that a column whose
/// code seals with the data key is never left out.
///
/// All writes run in ONE transaction: the first value the old key cannot open
/// fails the whole rotation and rolls it back, leaving every row readable
/// under the old key.
///
/// # Errors
///
/// At the first value the old key cannot open, and on a database or crypto
/// error; the transaction is rolled back.
#[tracing::instrument(skip(db, old_key, new_key))]
pub async fn rotate_all(
    db: &DatabaseConnection,
    old_key: &[u8],
    new_key: &[u8],
) -> Result<BTreeMap<String, TableSummary>> {
    let txn = db.begin().await?;
    let mut summary = BTreeMap::new();

    // Each line names the function that re-encrypts a table through its entity
    // and the columns it walks, under the names the database knows them by.
    // The walk of every other column leaves these alone: a value already
    // sealed again under the new key is one the old key cannot open.
    let mut covered: Vec<(String, Vec<&'static str>)> = Vec::new();
    macro_rules! named {
        ($rotate:ident, $entity:ident: $($column:ident),+ $(,)?) => {{
            use oxploy_infra::db::entities::$entity::{Column, Entity};
            summary.insert(Entity.table_name().to_owned(), $rotate(&txn, old_key, new_key).await?);
            covered.push((Entity.table_name().to_owned(), vec![$(Column::$column.as_str()),+]));
        }};
    }
    named!(rotate_certificates, certificate: CertificateData, PrivateKey);
    named!(rotate_destinations, destination: AccessKey, SecretAccessKey);
    named!(rotate_ssh_keys, ssh_key: PrivateKey);
    named!(rotate_sso_providers, sso_provider: OidcConfig, SamlConfig);
    named!(rotate_oauth_provider_settings, oauth_provider_setting: ConfigEncrypted);
    named!(rotate_dns_providers, dns_provider: Config);
    named!(rotate_vault_providers, vault_provider: Config);
    named!(rotate_backups, backup: Metadata);
    named!(rotate_postgres, postgres: DatabasePassword);
    named!(rotate_mysql, mysql: DatabasePassword, DatabaseRootPassword);
    named!(rotate_mariadb, mariadb: DatabasePassword, DatabaseRootPassword);
    named!(rotate_mongo, mongo: DatabasePassword);
    named!(rotate_redis, redis: DatabasePassword);
    named!(rotate_libsql, libsql: DatabasePassword);

    rotate_other_columns(&txn, old_key, new_key, &covered, &mut summary).await?;

    txn.commit().await?;
    Ok(summary)
}

/// Whether one of the per-table functions re-encrypts the column itself.
fn is_covered(covered: &[(String, Vec<&'static str>)], table: &Table, index: usize) -> bool {
    covered.iter().any(|(name, columns)| {
        *name == table.name && columns.iter().any(|column| *column == table.columns[index].name)
    })
}

/// Re-encrypt every sealed value in every text, varchar, char, JSON and JSONB
/// column of the schema that the per-table functions do not name, wherever it
/// stands: a whole value, a string of JSON, or a line of a `.env` blob. Only
/// the tables that hold a sealed value are added to the summary.
///
/// # Errors
///
/// At the first value the old key cannot open, which fails the whole rotation;
/// also when the schema or a row cannot be read, or a row cannot be written.
async fn rotate_other_columns(
    txn: &sea_orm::DatabaseTransaction,
    old_key: &[u8],
    new_key: &[u8],
    covered: &[(String, Vec<&'static str>)],
    summary: &mut BTreeMap<String, TableSummary>,
) -> Result<()> {
    for table in tables(txn).await? {
        let walked: Vec<usize> =
            (0..table.columns.len()).filter(|&index| !is_covered(covered, &table, index)).collect();
        if walked.is_empty() {
            continue;
        }
        let count = rotate_table(txn, &table, &walked, old_key, new_key).await?;
        if count.scanned > 0 {
            summary.insert(table.name.clone(), count);
        }
    }
    Ok(())
}

/// Re-encrypt every sealed value of the rows of a table, in the columns at the
/// positions `walked` of its columns.
///
/// # Errors
///
/// At the first value the old key cannot open, naming its table, row and
/// column; also when a row cannot be read or written.
async fn rotate_table(
    txn: &sea_orm::DatabaseTransaction,
    table: &Table,
    walked: &[usize],
    old_key: &[u8],
    new_key: &[u8],
) -> Result<TableSummary> {
    let rows = sealed_rows(txn, table, walked).await?;
    let mut out = TableSummary { scanned: rows.len(), rotated: 0 };
    for row in &rows {
        let mut fresh = Vec::new();
        for (position, &index) in walked.iter().enumerate() {
            let Some(text) = &row.texts[position] else { continue };
            let sealed = rotate_text(old_key, new_key, text).map_err(|e| {
                e.context(format!("{} {} {}", table.name, row.name, table.columns[index].name))
            })?;
            if let Some(sealed) = sealed {
                fresh.push((position, sealed));
            }
        }
        if !fresh.is_empty() {
            write_row(txn, table, walked, row, &fresh).await?;
            out.rotated += 1;
        }
    }
    Ok(out)
}

/// Seal again under the new key every sealed value of a text, wherever it
/// stands. Only the base64 of a value is replaced, so the text around it is
/// kept.
///
/// # Errors
///
/// At the first value the old key cannot open, saying where it stands, and
/// when a value cannot be sealed under the new key.
fn rotate_text(old_key: &[u8], new_key: &[u8], text: &str) -> Result<Option<String>> {
    let found = seats(text);
    if found.is_empty() {
        return Ok(None);
    }
    let mut fresh = String::with_capacity(text.len());
    let mut copied = 0;
    for seat in found {
        let Seat { start, end } = seat;
        let plaintext = oxploy_auth::decrypt(old_key, &text[start..end]).map_err(|e| {
            anyhow::Error::new(e).context(format!(
                "the old data key cannot open the sealed value at {}: nothing was rotated. When \
                 an older key sealed it, run oxploy recover-secrets with that key first, then \
                 the rotation again",
                place_of(text, seat)
            ))
        })?;
        fresh.push_str(&text[copied..start]);
        fresh.push_str(&oxploy_auth::encrypt(new_key, &plaintext)?);
        copied = end;
    }
    fresh.push_str(&text[copied..]);
    Ok(Some(fresh))
}

// -- certificate: private_key, certificate_data (chain) ----------------------

async fn rotate_certificates(
    txn: &sea_orm::DatabaseTransaction,
    old_key: &[u8],
    new_key: &[u8],
) -> Result<TableSummary> {
    use oxploy_infra::db::entities::certificate;
    let rows = certificate::Entity::find().all(txn).await?;
    let mut out = TableSummary { scanned: rows.len(), rotated: 0 };
    for row in rows {
        let key = reencrypt_value(old_key, new_key, &row.private_key)?;
        let chain = reencrypt_value(old_key, new_key, &row.certificate_data)?;
        if key.is_none() && chain.is_none() {
            continue;
        }
        let mut active = row.clone().into_active_model();
        if let Some(k) = key {
            active.private_key = Set(k);
        }
        if let Some(c) = chain {
            active.certificate_data = Set(c);
        }
        active.update(txn).await?;
        out.rotated += 1;
    }
    Ok(out)
}

// -- destination: access_key, secret_access_key ------------------------------

async fn rotate_destinations(
    txn: &sea_orm::DatabaseTransaction,
    old_key: &[u8],
    new_key: &[u8],
) -> Result<TableSummary> {
    use oxploy_infra::db::entities::destination;
    let rows = destination::Entity::find().all(txn).await?;
    let mut out = TableSummary { scanned: rows.len(), rotated: 0 };
    for row in rows {
        let access = reencrypt_value(old_key, new_key, &row.access_key)?;
        let secret = reencrypt_value(old_key, new_key, &row.secret_access_key)?;
        if access.is_none() && secret.is_none() {
            continue;
        }
        let mut active = row.clone().into_active_model();
        if let Some(a) = access {
            active.access_key = Set(a);
        }
        if let Some(s) = secret {
            active.secret_access_key = Set(s);
        }
        active.update(txn).await?;
        out.rotated += 1;
    }
    Ok(out)
}

// -- ssh_key: private_key -----------------------------------------------------

async fn rotate_ssh_keys(
    txn: &sea_orm::DatabaseTransaction,
    old_key: &[u8],
    new_key: &[u8],
) -> Result<TableSummary> {
    use oxploy_infra::db::entities::ssh_key;
    let rows = ssh_key::Entity::find().all(txn).await?;
    let mut out = TableSummary { scanned: rows.len(), rotated: 0 };
    for row in rows {
        if let Some(fresh) = reencrypt_value(old_key, new_key, &row.private_key)? {
            let mut active = row.clone().into_active_model();
            active.private_key = Set(fresh);
            active.update(txn).await?;
            out.rotated += 1;
        }
    }
    Ok(out)
}

// -- sso_provider: oidc_config / saml_config (JSON with enc: secrets) --------

async fn rotate_sso_providers(
    txn: &sea_orm::DatabaseTransaction,
    old_key: &[u8],
    new_key: &[u8],
) -> Result<TableSummary> {
    use oxploy_infra::db::entities::sso_provider;
    let rows = sso_provider::Entity::find().all(txn).await?;
    let mut out = TableSummary { scanned: rows.len(), rotated: 0 };
    for row in rows {
        let mut active = row.clone().into_active_model();
        let oidc_changed = if let Some(raw) = row.oidc_config.clone()
            && let Ok(mut parsed) = serde_json::from_str::<serde_json::Value>(&raw)
            && reencrypt_json(old_key, new_key, &mut parsed)?
        {
            active.oidc_config = Set(Some(serde_json::to_string(&parsed)?));
            true
        } else {
            false
        };

        let saml_changed = if let Some(raw) = row.saml_config.clone()
            && let Ok(mut parsed) = serde_json::from_str::<serde_json::Value>(&raw)
            && reencrypt_json(old_key, new_key, &mut parsed)?
        {
            active.saml_config = Set(Some(serde_json::to_string(&parsed)?));
            true
        } else {
            false
        };

        if !oidc_changed && !saml_changed {
            continue;
        }
        active.update(txn).await?;
        out.rotated += 1;
    }
    Ok(out)
}

// -- oauth_provider_setting: config_encrypted ---------------------------------

async fn rotate_oauth_provider_settings(
    txn: &sea_orm::DatabaseTransaction,
    old_key: &[u8],
    new_key: &[u8],
) -> Result<TableSummary> {
    use oxploy_infra::db::entities::oauth_provider_setting;
    let rows = oauth_provider_setting::Entity::find().all(txn).await?;
    let mut out = TableSummary { scanned: rows.len(), rotated: 0 };
    for row in rows {
        if let Some(fresh) = reencrypt_value(old_key, new_key, &row.config_encrypted)? {
            let mut active = row.clone().into_active_model();
            active.config_encrypted = Set(fresh);
            active.update(txn).await?;
            out.rotated += 1;
        }
    }
    Ok(out)
}

// -- dns_provider / vault_provider: config JSON (per-value encryption) -------

async fn rotate_dns_providers(
    txn: &sea_orm::DatabaseTransaction,
    old_key: &[u8],
    new_key: &[u8],
) -> Result<TableSummary> {
    use oxploy_infra::db::entities::dns_provider;
    let rows = dns_provider::Entity::find().all(txn).await?;
    let mut out = TableSummary { scanned: rows.len(), rotated: 0 };
    for row in rows {
        let mut config = row.config.clone();
        if !reencrypt_json(old_key, new_key, &mut config)? {
            continue;
        }
        let mut active = row.clone().into_active_model();
        active.config = Set(config);
        active.update(txn).await?;
        out.rotated += 1;
    }
    Ok(out)
}

async fn rotate_vault_providers(
    txn: &sea_orm::DatabaseTransaction,
    old_key: &[u8],
    new_key: &[u8],
) -> Result<TableSummary> {
    use oxploy_infra::db::entities::vault_provider;
    let rows = vault_provider::Entity::find().all(txn).await?;
    let mut out = TableSummary { scanned: rows.len(), rotated: 0 };
    for row in rows {
        let mut config = row.config.clone();
        if !reencrypt_json(old_key, new_key, &mut config)? {
            continue;
        }
        let mut active = row.clone().into_active_model();
        active.config = Set(config);
        active.update(txn).await?;
        out.rotated += 1;
    }
    Ok(out)
}

// -- backup: metadata JSON (databasePassword) --------------------------------

async fn rotate_backups(
    txn: &sea_orm::DatabaseTransaction,
    old_key: &[u8],
    new_key: &[u8],
) -> Result<TableSummary> {
    use oxploy_infra::db::entities::backup;
    let rows = backup::Entity::find().all(txn).await?;
    let mut out = TableSummary { scanned: rows.len(), rotated: 0 };
    for row in rows {
        let Some(mut meta) = row.metadata.clone() else { continue };
        if !reencrypt_json(old_key, new_key, &mut meta)? {
            continue;
        }
        let mut active = row.clone().into_active_model();
        active.metadata = Set(Some(meta));
        active.update(txn).await?;
        out.rotated += 1;
    }
    Ok(out)
}

// -- six database engines -----------------------------------------------------

macro_rules! rotate_engine {
    ($fn_name:ident, $entity:ident, $($field:ident),+) => {
        async fn $fn_name(
            txn: &sea_orm::DatabaseTransaction,
            old_key: &[u8],
            new_key: &[u8],
        ) -> Result<TableSummary> {
            use oxploy_infra::db::entities::$entity;
            let rows = $entity::Entity::find().all(txn).await?;
            let mut out = TableSummary { scanned: rows.len(), rotated: 0 };
            for row in rows {
                let mut changed = false;
                let mut active = row.clone().into_active_model();
                $(
                    if let Some(fresh) = reencrypt_value(old_key, new_key, &row.$field)? {
                        active.$field = Set(fresh);
                        changed = true;
                    }
                )+
                if changed {
                    active.update(txn).await?;
                    out.rotated += 1;
                }
            }
            Ok(out)
        }
    };
}

rotate_engine!(rotate_postgres, postgres, database_password);
rotate_engine!(rotate_mysql, mysql, database_password, database_root_password);
rotate_engine!(rotate_mariadb, mariadb, database_password, database_root_password);
rotate_engine!(rotate_mongo, mongo, database_password);
rotate_engine!(rotate_redis, redis, database_password);
rotate_engine!(rotate_libsql, libsql, database_password);

// ---------------------------------------------------------------------------
// CLI entry
// ---------------------------------------------------------------------------

/// Resolve the old/new keys (flags override env) and run the rotation.
///
/// # Stop the server first
///
/// STOP the oxploy server before rotating. Rotation runs as ONE database
/// transaction across all secret tables: each rewritten row takes an ordinary
/// row-exclusive lock for the life of that transaction, so a concurrent
/// writer touching the same row blocks until commit (readers stay unblocked
/// by MVCC) — no long-lived locks are held outside the single transaction,
/// but correctness does not depend on that. A running server still holds the
/// OLD `OXPLOY_DATA_KEY` in memory and may read or write `enc:` rows while
/// this transaction rewrites them, so both processes race the same rows (and
/// the server would keep writing ciphertext under the old key afterwards).
/// Stop the server → run this command → point the server at the new key →
/// start it.
///
/// # Errors
///
/// Fails on missing/invalid keys, equal keys, DB errors, or any row that
/// cannot be decrypted under the old key (after transaction rollback).
// All three arguments are secret material (raw key flags and a DATABASE_URL
// that embeds the Postgres password) — skip the whole span rather than risk
// key or credential leakage into traces.
#[tracing::instrument(skip_all)]
pub async fn run(old_flag: Option<&str>, new_flag: Option<&str>, database_url: &str) -> Result<()> {
    let old_raw =
        match (old_flag, std::env::var("OXPLOY_OLD_DATA_KEY").ok().filter(|v| !v.is_empty())) {
            (Some(v), _) => v.to_owned(),
            (None, Some(v)) => v,
            (None, None) => bail!(
                "old data key required: pass --old or set OXPLOY_OLD_DATA_KEY \
             (the key that encrypted the CURRENT rows)"
            ),
        };
    let new_raw =
        match (new_flag, std::env::var("OXPLOY_NEW_DATA_KEY").ok().filter(|v| !v.is_empty())) {
            (Some(v), _) => v.to_owned(),
            (None, Some(v)) => v,
            (None, None) => bail!(
                "new data key required: pass --new or set OXPLOY_NEW_DATA_KEY \
             (the key the rows will be re-encrypted under)"
            ),
        };

    let old_key = parse_data_key(&old_raw)?;
    let new_key = parse_data_key(&new_raw)?;
    if old_raw == new_raw {
        bail!("old and new data keys must differ");
    }

    tracing::info!("Connecting to database for secret rotation");
    let db = sea_orm::Database::connect(database_url).await?;

    println!("Re-encrypting all enc: secrets under the new OXPLOY_DATA_KEY...");
    let summary = rotate_all(&db, &old_key, &new_key).await?;

    let total_scanned: usize = summary.values().map(|s| s.scanned).sum();
    let total_rotated: usize = summary.values().map(|s| s.rotated).sum();
    for (table, s) in &summary {
        let TableSummary { scanned, rotated } = *s;
        println!("  {table}: {rotated}/{scanned} row(s) rotated");
    }
    println!(
        "Done. {total_rotated} of {total_scanned} row(s) re-encrypted (single transaction committed)."
    );
    println!("You can now restart oxploy with OXPLOY_DATA_KEY set to the NEW key.");
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn keys() -> (Vec<u8>, Vec<u8>) {
        (vec![1u8; 32], vec![2u8; 32])
    }

    fn enc(old_key: &[u8], plaintext: &str) -> String {
        format!("{ENC_PREFIX}{}", oxploy_auth::encrypt(old_key, plaintext).unwrap())
    }

    // ---- reencrypt_value ----------------------------------------------------

    #[test]
    fn reencrypt_value_roundtrip() {
        let (old, new) = keys();
        let stored = enc(&old, "hunter2");
        let rotated = reencrypt_value(&old, &new, &stored).unwrap().unwrap();
        assert!(rotated.starts_with(ENC_PREFIX));
        assert_ne!(rotated, stored, "ciphertext must change under the new key");
        let plaintext =
            oxploy_auth::decrypt(&new, rotated.strip_prefix(ENC_PREFIX).unwrap()).unwrap();
        assert_eq!(plaintext, "hunter2");
        // The old key must no longer decrypt the fresh ciphertext.
        assert!(oxploy_auth::decrypt(&old, rotated.strip_prefix(ENC_PREFIX).unwrap()).is_err());
    }

    #[test]
    fn reencrypt_value_plaintext_passthrough_unchanged() {
        let (old, new) = keys();
        assert_eq!(reencrypt_value(&old, &new, "plain-password").unwrap(), None);
    }

    #[test]
    fn reencrypt_value_wrong_old_key_fails() {
        let (old, new) = keys();
        let stored = enc(&old, "secret");
        let wrong = vec![9u8; 32];
        assert!(reencrypt_value(&wrong, &new, &stored).is_err());
    }

    #[test]
    fn reencrypt_value_tampered_ciphertext_fails() {
        let (old, new) = keys();
        let mut stored = enc(&old, "secret");
        stored.push('A'); // corrupt base64 payload
        assert!(reencrypt_value(&old, &new, &stored).is_err());
    }

    // ---- reencrypt_json -------------------------------------------------------

    #[test]
    fn reencrypt_json_provider_config_rotates_enc_values_only() {
        let (old, new) = keys();
        let mut config = json!({
            "api_token": enc(&old, "cf-token"),
            "email": "ops@example.com",
            "nested": { "client_secret": enc(&old, "shh") },
            "count": 3
        });
        assert!(reencrypt_json(&old, &new, &mut config).unwrap());
        assert_eq!(config["email"], "ops@example.com");
        assert_eq!(config["count"], 3);
        let token = config["api_token"].as_str().unwrap();
        assert!(token.starts_with(ENC_PREFIX));
        assert_eq!(
            oxploy_auth::decrypt(&new, token.strip_prefix(ENC_PREFIX).unwrap()).unwrap(),
            "cf-token"
        );
        let inner = config["nested"]["client_secret"].as_str().unwrap();
        assert_eq!(
            oxploy_auth::decrypt(&new, inner.strip_prefix(ENC_PREFIX).unwrap()).unwrap(),
            "shh"
        );
    }

    #[test]
    fn reencrypt_json_all_plaintext_reports_unchanged() {
        let (old, new) = keys();
        let mut config = json!({ "a": "plain", "b": [1, "two"], "c": null });
        assert!(!reencrypt_json(&old, &new, &mut config).unwrap());
        assert_eq!(config, json!({ "a": "plain", "b": [1, "two"], "c": null }));
    }

    #[test]
    fn reencrypt_json_backup_metadata_database_password() {
        let (old, new) = keys();
        let mut meta = json!({ "databasePassword": enc(&old, "pg-pass"), "tables": 12 });
        assert!(reencrypt_json(&old, &new, &mut meta).unwrap());
        let pw = meta["databasePassword"].as_str().unwrap();
        assert_eq!(
            oxploy_auth::decrypt(&new, pw.strip_prefix(ENC_PREFIX).unwrap()).unwrap(),
            "pg-pass"
        );
        assert_eq!(meta["tables"], 12);
    }

    // ---- parse_data_key ---------------------------------------------------------

    #[test]
    fn parse_data_key_accepts_32_byte_hex() {
        let hex = oxploy_auth::generate_key();
        assert_eq!(parse_data_key(&hex).unwrap().len(), 32);
    }

    #[test]
    fn parse_data_key_rejects_short_key() {
        assert!(parse_data_key("aabbcc").is_err());
    }

    #[test]
    fn parse_data_key_rejects_non_hex() {
        assert!(parse_data_key("zz").is_err());
    }

    fn open_with(key: &[u8], sealed: &str) -> Option<String> {
        sealed.strip_prefix(ENC_PREFIX).and_then(|c| oxploy_auth::decrypt(key, c).ok())
    }

    async fn insert_sealed_env_var(db: &sea_orm::DatabaseConnection, id: &str, value: String) {
        use oxploy_infra::db::entities::env_var;
        use sea_orm::{ActiveModelTrait, Set};
        let now = chrono::Utc::now().naive_utc();
        env_var::ActiveModel {
            id: Set(id.to_owned()),
            resource_type: Set("application".to_owned()),
            resource_id: Set(format!("app-rotation-{id}")),
            key: Set("ROTATED".to_owned()),
            value: Set(value),
            is_build_time: Set(true),
            is_runtime: Set(true),
            is_multiline: Set(false),
            is_literal: Set(false),
            is_preview: Set(false),
            sort_order: Set(0),
            created_at: Set(now),
            updated_at: Set(now),
        }
        .insert(db)
        .await
        .unwrap();
    }

    /// P15.S09: the walk re-seals the columns the 14 named tables do not
    /// cover (env_var, instance_variable, registry) in the same single
    /// transaction, and a value the old key cannot open stops the whole
    /// rotation leaving every row as it was.
    #[tokio::test]
    async fn migrate_secret_walk_rotates_uncovered_tables_and_rolls_back() {
        use oxploy_infra::db::entities::{env_var, instance_variable, registry};
        use oxploy_test_support::db::create_test_db_core;
        use oxploy_test_support::skip_without_database;
        use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, Set};

        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let (old, new) = keys();
        let stranger = vec![9u8; 32];
        let now = chrono::Utc::now().naive_utc();

        insert_sealed_env_var(&db, "env-rotate", enc(&old, "env-secret")).await;
        instance_variable::ActiveModel {
            id: Set("inst-rotate".to_owned()),
            name: Set("ROTATED_INSTANCE".to_owned()),
            value: Set(enc(&old, "instance-secret")),
            is_secret: Set(true),
            created_at: Set(now),
            updated_at: Set(now),
        }
        .insert(&db)
        .await
        .unwrap();
        registry::ActiveModel {
            registry_id: Set("registry-rotate".to_owned()),
            registry_name: Set("rotate-reg".to_owned()),
            image_prefix: Set(None),
            username: Set("robot".to_owned()),
            password: Set(enc(&old, "registry-pw")),
            registry_url: Set("https://registry.example.invalid".to_owned()),
            created_at: Set(String::new()),
            registry_type: Set(oxploy_infra::db::entities::enums::RegistryType::Cloud),
            organization_id: Set("org-rotation".to_owned()),
        }
        .insert(&db)
        .await
        .unwrap();

        // A .env blob line sealed with the old key, on an application row:
        // the walk re-seals it in place, its neighbour untouched.
        let user =
            oxploy_infra::db::services::auth::create_user(&db, "rotation@example.com".into(), true)
                .await
                .unwrap();
        let org = oxploy_infra::db::services::core::create_organization(
            &db,
            "Rotation Org".into(),
            user.id,
        )
        .await
        .unwrap();
        let project = oxploy_infra::db::services::core::create_project(
            &db,
            "Rotation Project".into(),
            org.id,
        )
        .await
        .unwrap();
        let environment = oxploy_infra::db::services::core::create_environment(
            &db,
            "production".into(),
            project.project_id,
        )
        .await
        .unwrap();
        let app = oxploy_infra::db::services::core::create_application(
            &db,
            "rotation-app".into(),
            "rotation-app".into(),
            environment.environment_id,
        )
        .await
        .unwrap();
        let blob_sealed = enc(&old, "blob-secret");
        let mut app_active = app.clone().into_active_model();
        app_active.env = Set(Some(format!("PLAIN=here\nBLOB_SECRET={blob_sealed}")));
        app_active.update(&db).await.unwrap();
        let summary =
            rotate_all(&db, &old, &new).await.expect("the walk rotates every sealed value");
        assert!(summary.contains_key("env_var"), "{summary:?}");
        assert!(summary.contains_key("instance_variable"), "{summary:?}");
        assert!(summary.contains_key("registry"), "{summary:?}");

        let env_now = env_var::Entity::find_by_id("env-rotate".to_owned())
            .one(&db)
            .await
            .unwrap()
            .unwrap()
            .value;
        assert_eq!(open_with(&new, &env_now).as_deref(), Some("env-secret"));
        assert_eq!(open_with(&old, &env_now), None, "no sealed value opens under the old key");
        let inst_now = instance_variable::Entity::find_by_id("inst-rotate".to_owned())
            .one(&db)
            .await
            .unwrap()
            .unwrap()
            .value;
        assert_eq!(open_with(&new, &inst_now).as_deref(), Some("instance-secret"));
        assert_eq!(open_with(&old, &inst_now), None);
        let reg_now = registry::Entity::find_by_id("registry-rotate".to_owned())
            .one(&db)
            .await
            .unwrap()
            .unwrap()
            .password;
        assert_eq!(open_with(&new, &reg_now).as_deref(), Some("registry-pw"));
        assert_eq!(open_with(&old, &reg_now), None);
        let blob_now =
            oxploy_infra::db::entities::application::Entity::find_by_id(app.application_id.clone())
                .one(&db)
                .await
                .unwrap()
                .unwrap()
                .env
                .unwrap();
        let blob_line = blob_now
            .lines()
            .find(|line| line.starts_with("BLOB_SECRET="))
            .unwrap()
            .split_once('=')
            .unwrap()
            .1;
        assert_eq!(open_with(&new, blob_line).as_deref(), Some("blob-secret"), "{blob_now}");
        assert_eq!(open_with(&old, blob_line), None);
        assert!(blob_now.contains("PLAIN=here"), "{blob_now}");

        // A value the (new) old key cannot open fails the whole next
        // rotation and leaves every row as it was.
        let stranger_sealed = enc(&stranger, "stranger-secret");
        insert_sealed_env_var(&db, "env-stranger", stranger_sealed.clone()).await;
        let failed = rotate_all(&db, &new, &old).await;
        assert!(failed.is_err(), "a value the old key cannot open must stop the rotation");
        let env_after = env_var::Entity::find_by_id("env-rotate".to_owned())
            .one(&db)
            .await
            .unwrap()
            .unwrap()
            .value;
        assert_eq!(env_after, env_now, "the rolled-back rotation changed nothing");
        let stranger_after = env_var::Entity::find_by_id("env-stranger".to_owned())
            .one(&db)
            .await
            .unwrap()
            .unwrap()
            .value;
        assert_eq!(stranger_after, stranger_sealed);
    }
}
