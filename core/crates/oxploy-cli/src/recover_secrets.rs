//! `oxploy recover-secrets` — make sealed rows readable again when the panel
//! holds a data key other than the one that sealed them (SEC-010, P15.S07).
//!
//! `oxploy migrate-secret` turns every sealed value over to a new key and
//! stops at the first one it cannot open. This command is for what is left
//! when the key changed without a rotation: the panel ran with another key
//! before, or keys changed more than once.
//!
//! It looks for every `enc:` value in every text, JSON and `.env`-like column
//! of the database, tries the current key and then each older key on each,
//! and seals again under the current key what one of them opens. A value no
//! key opens is listed with its table, row and column, and is left as it is.
//! The rotation walks the database with the same functions
//! ([`seats`], [`tables`], [`sealed_rows`] and [`write_row`]).
//!
//! It runs only when an operator asks for it: nothing in the server or in a
//! job calls it. The older keys live in the memory of this one run and are
//! never logged, written to the database or kept on disk.
//!
//! ```text
//! OXPLOY_OLD_DATA_KEYS=<older hex>[,<yet older hex>...] oxploy recover-secrets
//! ```

use std::collections::BTreeMap;

use anyhow::{Result, bail};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait, Value,
};

use crate::migrate_secret::parse_data_key;

/// The `enc:` prefix marking an AES-256-GCM value at rest.
const ENC_PREFIX: &str = "enc:";

/// AES-256-GCM keeps a 12-byte nonce and a 16-byte tag around the plaintext,
/// so a seal is never shorter than 28 bytes: 40 characters in base64. A
/// shorter run after `enc:` is text that happens to say `enc:`.
const MIN_SEAL_CHARS: usize = 40;

/// What `LIKE` matches a column that holds an `enc:` value with.
const SEAL_PATTERN: &str = "%enc:%";

/// A character of a seal in base64 (the standard alphabet, padding included).
fn is_base64(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=')
}

/// Where a sealed value stands in a text: the base64 run after `enc:`.
#[derive(Debug, Clone, Copy)]
pub struct Seat {
    /// First byte of the run.
    pub start: usize,
    /// One past the last byte of the run.
    pub end: usize,
}

/// Every sealed value in a text: a run of base64 after `enc:` that nothing of
/// the alphabet precedes and that is long enough to be a seal.
pub fn seats(text: &str) -> Vec<Seat> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(ENC_PREFIX) {
        let start = from + at + ENC_PREFIX.len();
        from = start;
        // The character before `enc:` must not be one of the alphabet: a
        // run that is itself base64 is not a seal. `=` is padding inside a
        // run, but here it is the assignment of a `KEY=enc:` line.
        let preceded_by_alphabet = start > ENC_PREFIX.len()
            && is_base64(bytes[start - ENC_PREFIX.len() - 1])
            && bytes[start - ENC_PREFIX.len() - 1] != b'=';
        if start == ENC_PREFIX.len() || !preceded_by_alphabet {
            let mut end = start;
            while end < bytes.len() && is_base64(bytes[end]) {
                end += 1;
            }
            if end - start >= MIN_SEAL_CHARS {
                found.push(Seat { start, end });
            }
            from = end;
        }
    }
    found
}

/// What became of one sealed value.
#[derive(Debug, PartialEq, Eq)]
enum Opened {
    /// The current key opens it: nothing to do.
    Current,
    /// An older key opened it, and it is sealed again under the current key.
    Older(String),
    /// No key opens it.
    None,
}

/// Try the keys on one sealed value: the current key first, then each older
/// key in the order given.
fn open(current: &[u8], older: &[Vec<u8>], ciphertext: &str) -> Result<Opened> {
    if oxploy_auth::decrypt(current, ciphertext).is_ok() {
        return Ok(Opened::Current);
    }
    for key in older {
        if let Ok(plaintext) = oxploy_auth::decrypt(key, ciphertext) {
            return Ok(Opened::Older(format!(
                "{ENC_PREFIX}{}",
                oxploy_auth::encrypt(current, &plaintext)?
            )));
        }
    }
    Ok(Opened::None)
}

/// One column value after the keys were tried on it.
#[derive(Debug, Default)]
struct Recovered {
    /// The value with what an older key opened sealed under the current key;
    /// `None` when nothing changed.
    text: Option<String>,
    /// The sealed values no key opened.
    unopened: Vec<Seat>,
    /// How many values the current key opens.
    current: usize,
    /// How many values an older key opened.
    older: usize,
}

/// Try the keys on every sealed value of one text, wherever it stands: the
/// whole value, a string of JSON, or a line of a `.env` blob. Only the base64
/// of a value an older key opened is replaced, so the text around it is kept.
fn recover_text(current: &[u8], older: &[Vec<u8>], text: &str) -> Result<Recovered> {
    let mut out = Recovered::default();
    let found = seats(text);
    if found.is_empty() {
        return Ok(out);
    }
    let mut fresh = String::with_capacity(text.len());
    let mut copied = 0;
    for seat in found {
        let Seat { start, end } = seat;
        match open(current, older, &text[start..end])? {
            Opened::Current => out.current += 1,
            Opened::Older(sealed) => {
                fresh.push_str(&text[copied..start]);
                fresh.push_str(&sealed[ENC_PREFIX.len()..]);
                copied = end;
                out.older += 1;
            }
            Opened::None => out.unopened.push(seat),
        }
    }
    if out.older > 0 {
        fresh.push_str(&text[copied..]);
        out.text = Some(fresh);
    }
    Ok(out)
}

/// The JSON pointer of the string that holds `sealed` (`""` for the root),
/// or `None` when no string of the JSON holds it.
fn pointer_to(json: &serde_json::Value, sealed: &str, prefix: String) -> Option<String> {
    match json {
        serde_json::Value::String(text) => {
            seats(text).iter().any(|seat| &text[seat.start..seat.end] == sealed).then_some(prefix)
        }
        serde_json::Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(index, item)| pointer_to(item, sealed, format!("{prefix}/{index}"))),
        serde_json::Value::Object(map) => map.iter().find_map(|(key, item)| {
            pointer_to(
                item,
                sealed,
                format!("{prefix}/{}", key.replace('~', "~0").replace('/', "~1")),
            )
        }),
        _ => None,
    }
}

/// Say where a sealed value stands in its column, for the operator: a JSON
/// pointer, the name of the variable of a line, `-` for the whole value, or
/// the number of the line.
pub fn place_of(text: &str, seat: Seat) -> String {
    let sealed = &text[seat.start..seat.end];
    if let Ok(json) = serde_json::from_str::<serde_json::Value>(text)
        && let Some(pointer) = pointer_to(&json, sealed, String::new())
    {
        return if pointer.is_empty() { "-".to_owned() } else { pointer };
    }
    let line_start = text[..seat.start].rfind('\n').map_or(0, |at| at + 1);
    let head = &text[line_start..seat.start - ENC_PREFIX.len()];
    let name = head
        .split_once('=')
        .map(|(name, _)| name.trim().trim_start_matches("export ").trim())
        .filter(|name| !name.is_empty() && !name.contains(char::is_whitespace));
    if let Some(name) = name {
        return format!("({name})");
    }
    let after = text[seat.end..].trim_end();
    if head.trim().is_empty() && (after.is_empty() || after.starts_with(['"', '\''])) {
        return "-".to_owned();
    }
    format!("line {}", text[..seat.start].matches('\n').count() + 1)
}

/// A value no key opened, and where it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unopened {
    /// Table.
    pub table: String,
    /// The primary key of the row as text, or its `ctid` when it has none.
    pub row: String,
    /// Column.
    pub column: String,
    /// Where in the column: a JSON pointer, the variable of a line in
    /// brackets, `-` for the whole value, or the number of the line.
    pub place: String,
}

/// What one table holds.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TableCount {
    /// Rows that hold a sealed value.
    pub sealed_rows: usize,
    /// Rows written back: an older key opened at least one value of the row.
    pub recovered_rows: usize,
    /// Values the current key opens.
    pub current: usize,
    /// Values an older key opened.
    pub recovered: usize,
    /// Values no key opened.
    pub unopened: usize,
}

/// What the command found and did.
#[derive(Debug, Default)]
pub struct Report {
    /// Per table, in name order: only tables that hold a sealed value.
    pub tables: BTreeMap<String, TableCount>,
    /// Every value no key opened, in table and column order.
    pub unopened: Vec<Unopened>,
}

/// A column that can hold a sealed value: text, varchar, char, json or jsonb.
#[derive(Debug)]
pub struct Column {
    /// Name in the database.
    pub name: String,
    /// `json` or `jsonb`: a value written back is cast to the type of the column.
    cast: Option<String>,
}

/// A table of the schema, with the columns that can hold a sealed value.
#[derive(Debug)]
pub struct Table {
    /// Name in the database.
    pub name: String,
    /// Columns of the primary key, in their order; empty when there is none.
    primary_key: Vec<String>,
    /// Columns that can hold a sealed value.
    pub columns: Vec<Column>,
}

/// Every column of every ordinary table of the schema that is text, varchar,
/// char, json or jsonb, in table and column order.
const COLUMNS: &str = "SELECT c.relname AS table_name, a.attname AS column_name, \
     a.atttypid::regtype::text AS type_name FROM pg_catalog.pg_class c JOIN \
     pg_catalog.pg_namespace n ON n.oid = c.relnamespace JOIN pg_catalog.pg_attribute a ON \
     a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped AND a.attgenerated = '' WHERE \
     n.nspname = current_schema() AND c.relkind IN ('r', 'p') AND NOT c.relispartition AND \
     a.atttypid IN ('text'::regtype, 'character varying'::regtype, 'character'::regtype, \
     'json'::regtype, 'jsonb'::regtype) ORDER BY c.relname, a.attnum";

/// The columns of the primary key of every table, in the order of the key.
const PRIMARY_KEYS: &str = "SELECT c.relname AS table_name, a.attname AS column_name FROM \
     pg_catalog.pg_constraint k JOIN pg_catalog.pg_class c ON c.oid = k.conrelid JOIN \
     pg_catalog.pg_namespace n ON n.oid = c.relnamespace JOIN pg_catalog.pg_attribute a ON \
     a.attrelid = c.oid AND a.attnum = ANY (k.conkey) WHERE k.contype = 'p' AND \
     n.nspname = current_schema() ORDER BY c.relname, array_position(k.conkey, a.attnum)";

/// Quote an identifier for a statement.
pub fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Read the tables of the schema and the columns of each that can hold a
/// sealed value.
///
/// # Errors
///
/// When the catalog cannot be read.
pub async fn tables(db: &impl ConnectionTrait) -> Result<Vec<Table>> {
    let mut columns: BTreeMap<String, Vec<Column>> = BTreeMap::new();
    let rows =
        db.query_all(Statement::from_string(DatabaseBackend::Postgres, COLUMNS.to_owned())).await?;
    for row in rows {
        let table: String = row.try_get_by("table_name")?;
        let name: String = row.try_get_by("column_name")?;
        let type_name: String = row.try_get_by("type_name")?;
        let cast = matches!(type_name.as_str(), "json" | "jsonb").then_some(type_name);
        columns.entry(table).or_default().push(Column { name, cast });
    }
    let mut primary: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let rows = db
        .query_all(Statement::from_string(DatabaseBackend::Postgres, PRIMARY_KEYS.to_owned()))
        .await?;
    for row in rows {
        let table: String = row.try_get_by("table_name")?;
        let column: String = row.try_get_by("column_name")?;
        primary.entry(table).or_default().push(column);
    }
    Ok(columns
        .into_iter()
        .filter(|(_, columns)| !columns.is_empty())
        .map(|(name, columns)| Table {
            primary_key: primary.remove(&name).unwrap_or_default(),
            name,
            columns,
        })
        .collect())
}

/// A row of a table that holds a sealed value, with the columns walked as text.
#[derive(Debug)]
pub struct SealedRow {
    /// The `ctid` of the row, by which it is written back.
    ctid: String,
    /// The primary key of the row as text, or its `ctid` when it has none.
    pub name: String,
    /// The text of each column walked, in the order given; `None` when it is NULL.
    pub texts: Vec<Option<String>>,
}

/// Read the rows of a table that hold a sealed value in the columns at the
/// positions `walked` of its columns. A row is addressed by its `ctid`, which
/// is stable while the transaction holds it.
///
/// # Errors
///
/// When the table cannot be read.
pub async fn sealed_rows(
    txn: &sea_orm::DatabaseTransaction,
    table: &Table,
    walked: &[usize],
) -> Result<Vec<SealedRow>> {
    let mut select = vec!["ctid::text AS \"ctid\"".to_owned()];
    for (index, key) in table.primary_key.iter().enumerate() {
        select.push(format!("{}::text AS \"p{index}\"", quoted(key)));
    }
    let mut filter = Vec::new();
    for (position, &index) in walked.iter().enumerate() {
        let name = quoted(&table.columns[index].name);
        select.push(format!("{name}::text AS \"c{position}\""));
        filter.push(format!("{name}::text LIKE ${}", position + 1));
    }
    let sql = format!(
        "SELECT {} FROM {} WHERE {}",
        select.join(", "),
        quoted(&table.name),
        filter.join(" OR ")
    );
    let values: Vec<Value> = walked.iter().map(|_| Value::from(SEAL_PATTERN)).collect();
    let rows = txn
        .query_all(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values))
        .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let ctid: String = row.try_get_by("ctid")?;
        let mut key = String::new();
        for (index, name) in table.primary_key.iter().enumerate() {
            let part: Option<String> = row.try_get_by(format!("p{index}").as_str())?;
            key.push_str(name);
            key.push('=');
            key.push_str(part.as_deref().unwrap_or("null"));
            key.push(' ');
        }
        let name = if table.primary_key.is_empty() {
            format!("ctid={ctid}")
        } else {
            key.trim_end().to_owned()
        };
        let mut texts = Vec::with_capacity(walked.len());
        for position in 0..walked.len() {
            texts.push(row.try_get_by(format!("c{position}").as_str())?);
        }
        out.push(SealedRow { ctid, name, texts });
    }
    Ok(out)
}

/// Write back the columns of a row whose text changed: `fresh` holds, for each,
/// its position among the columns walked and its new text.
///
/// # Errors
///
/// When the row cannot be written, or another writer changed it meanwhile.
pub async fn write_row(
    txn: &sea_orm::DatabaseTransaction,
    table: &Table,
    walked: &[usize],
    row: &SealedRow,
    fresh: &[(usize, String)],
) -> Result<()> {
    let mut sets = Vec::new();
    let mut values = Vec::new();
    for (position, text) in fresh {
        let column = &table.columns[walked[*position]];
        let cast = column.cast.as_deref().map_or_else(String::new, |t| format!("::{t}"));
        sets.push(format!("{} = ${}{cast}", quoted(&column.name), values.len() + 1));
        values.push(Value::from(text.as_str()));
    }
    values.push(Value::from(row.ctid.as_str()));
    let sql = format!(
        "UPDATE {} SET {} WHERE ctid = ${}::text::tid",
        quoted(&table.name),
        sets.join(", "),
        values.len()
    );
    let done =
        txn.execute(Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)).await?;
    if done.rows_affected() != 1 {
        bail!(
            "a row of {} changed while the command ran: stop the server and run it again",
            table.name
        );
    }
    Ok(())
}

/// Read the rows of a table that hold a sealed value, try the keys on every
/// one of their values and write back each row an older key opened something
/// of.
///
/// # Errors
///
/// When a row cannot be read or written, or a value cannot be sealed again.
async fn recover_table(
    txn: &sea_orm::DatabaseTransaction,
    table: &Table,
    current: &[u8],
    older: &[Vec<u8>],
    report: &mut Report,
) -> Result<()> {
    let walked: Vec<usize> = (0..table.columns.len()).collect();
    let rows = sealed_rows(txn, table, &walked).await?;

    let mut count = TableCount { sealed_rows: rows.len(), ..TableCount::default() };
    for row in &rows {
        let mut fresh = Vec::new();
        for (position, &index) in walked.iter().enumerate() {
            let column = &table.columns[index];
            let Some(text) = &row.texts[position] else { continue };
            let recovered = recover_text(current, older, text)?;
            count.current += recovered.current;
            count.recovered += recovered.older;
            count.unopened += recovered.unopened.len();
            if let Some(sealed) = recovered.text {
                fresh.push((position, sealed));
            }
            for seat in &recovered.unopened {
                report.unopened.push(Unopened {
                    table: table.name.clone(),
                    row: row.name.clone(),
                    column: column.name.clone(),
                    place: place_of(text, *seat),
                });
            }
        }
        if !fresh.is_empty() {
            write_row(txn, table, &walked, row, &fresh).await?;
            count.recovered_rows += 1;
        }
    }
    report.tables.insert(table.name.clone(), count);
    Ok(())
}

/// Seal again under `current` every sealed value of the database that one of
/// the `older` keys opens, in one transaction: a failure leaves every row as
/// it was. Values no key opens are left as they are and listed.
///
/// # Errors
///
/// When the schema or a row cannot be read, or a row cannot be written.
#[tracing::instrument(skip_all)]
pub async fn recover_db(
    db: &DatabaseConnection,
    current: &[u8],
    older: &[Vec<u8>],
) -> Result<Report> {
    let mut report = Report::default();
    let txn = db.begin().await?;
    for table in tables(db).await? {
        recover_table(&txn, &table, current, older, &mut report).await?;
    }
    txn.commit().await?;
    Ok(report)
}

/// Resolve the keys and run the recovery over the database.
///
/// # Stop the server first
///
/// The server keeps the key it started with and may write a sealed value
/// while this runs: stop the server, run this command with the key the server
/// will start with, then start it. The command ends with a failure when a
/// value is left that no key opens, after it printed them.
///
/// # Errors
///
/// On a missing or invalid key, a database error, or a value no key opened.
// The arguments are secret material (key flags, and a DATABASE_URL that
// embeds the Postgres password): the span records none of them.
#[tracing::instrument(skip_all)]
pub async fn run(
    current_flag: Option<&str>,
    older_flags: &[String],
    database_url: &str,
) -> Result<()> {
    let current_raw = current_flag.ok_or_else(|| {
        anyhow::anyhow!(
            "current data key required: pass --current-key or set OXPLOY_DATA_KEY \
             (the key the panel uses now)"
        )
    })?;
    let current = parse_data_key(current_raw)?;
    let mut older = Vec::new();
    for raw in older_flags.iter().flat_map(|raw| raw.split([',', ';'])) {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let key = parse_data_key(raw)?;
        if key != current && !older.contains(&key) {
            older.push(key);
        }
    }
    if older.is_empty() {
        bail!(
            "an older data key is required: pass --old-key or set OXPLOY_OLD_DATA_KEYS \
             (the key or keys, separated by commas, that sealed the rows before)"
        );
    }

    tracing::info!("Connecting to database for secret recovery");
    let db = sea_orm::Database::connect(database_url).await?;
    println!("Sealing again, under the current key, what an older key opens...");
    let report = recover_db(&db, &current, &older).await?;

    let (mut rows, mut values) = (0, 0);
    for (table, count) in &report.tables {
        let TableCount { sealed_rows, recovered_rows, current: already, recovered, unopened } =
            *count;
        rows += recovered_rows;
        values += recovered;
        println!(
            "  {table}: {sealed_rows} sealed row(s): {recovered_rows} written ({recovered} \
             value(s)), {already} value(s) already under the current key, {unopened} value(s) no \
             key opened"
        );
    }
    println!(
        "Done. {values} value(s) in {rows} row(s) sealed again under the current key (single \
         transaction committed)."
    );
    if report.unopened.is_empty() {
        println!("No value is left that no key opens.");
        return Ok(());
    }
    println!("Value(s) no key could open, left as they are:");
    for Unopened { table, row, column, place } in &report.unopened {
        println!("  {table} {row} {column} {place}");
    }
    bail!("{} value(s) are still sealed with a key that was not given", report.unopened.len())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use oxploy_test_support::db::create_test_db_core;
    use oxploy_test_support::skip_without_database;
    use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, Set};

    fn seal(key: &[u8], plaintext: &str) -> String {
        format!("{ENC_PREFIX}{}", oxploy_auth::encrypt(key, plaintext).unwrap())
    }

    fn open(key: &[u8], sealed: &str) -> Option<String> {
        let ciphertext = sealed.strip_prefix(ENC_PREFIX)?;
        oxploy_auth::decrypt(key, ciphertext).ok()
    }

    #[test]
    fn key_recovery_seats_find_whole_embedded_and_skip_plain_enc_words() {
        let key = vec![3u8; 32];
        let sealed = seal(&key, "a secret value");
        let whole = seats(&sealed);
        assert_eq!(whole.len(), 1);
        assert_eq!(&sealed[whole[0].start..whole[0].end], sealed.strip_prefix(ENC_PREFIX).unwrap());
        let blob = format!("A=1\nB={sealed}\nC=enc:short");
        let found = seats(&blob);
        assert_eq!(found.len(), 1, "a short enc: run is words, not a seal: {found:?}");
        assert_eq!(place_of(&blob, found[0]), "(B)");
        assert_eq!(place_of(&sealed, whole[0]), "-");
        let json = format!("{{\"nested\":{{\"token\":\"{sealed}\"}}}}");
        assert_eq!(place_of(&json, seats(&json)[0]), "/nested/token");
    }

    async fn insert_env_var(
        db: &sea_orm::DatabaseConnection,
        id: &str,
        key_name: &str,
        value: String,
    ) -> String {
        use oxploy_infra::db::entities::env_var;
        let now = chrono::Utc::now().naive_utc();
        env_var::ActiveModel {
            id: Set(id.to_owned()),
            resource_type: Set("application".to_owned()),
            resource_id: Set("app-recovery".to_owned()),
            key: Set(key_name.to_owned()),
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
        id.to_owned()
    }

    async fn stored_env_var(db: &sea_orm::DatabaseConnection, id: &str) -> String {
        oxploy_infra::db::entities::env_var::Entity::find_by_id(id.to_owned())
            .one(db)
            .await
            .unwrap()
            .unwrap()
            .value
    }

    #[tokio::test]
    async fn key_recovery_reseals_old_key_rows_and_lists_unopened() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let current = vec![7u8; 32];
        let older = vec![3u8; 32];
        let stranger = vec![9u8; 32];

        let old_row =
            insert_env_var(&db, "env-old-key", "OLD_SECRET", seal(&older, "old-secret")).await;
        let current_row = insert_env_var(
            &db,
            "env-current-key",
            "CURRENT_SECRET",
            seal(&current, "current-secret"),
        )
        .await;
        let stranger_plain = seal(&stranger, "stranger-secret");
        let stranger_row =
            insert_env_var(&db, "env-stranger-key", "STRANGER_SECRET", stranger_plain.clone())
                .await;

        // A .env blob line sealed with the older key, on an application row.
        let user =
            oxploy_infra::db::services::auth::create_user(&db, "recovery@example.com".into(), true)
                .await
                .unwrap();
        let org = oxploy_infra::db::services::core::create_organization(
            &db,
            "Recovery Org".into(),
            user.id,
        )
        .await
        .unwrap();
        let project = oxploy_infra::db::services::core::create_project(
            &db,
            "Recovery Project".into(),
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
            "recovery-app".into(),
            "recovery-app".into(),
            environment.environment_id,
        )
        .await
        .unwrap();
        let blob_sealed = seal(&older, "blob-secret");
        let mut active = app.clone().into_active_model();
        active.env = Set(Some(format!("PLAIN=here\nBLOB_SECRET={blob_sealed}")));
        active.update(&db).await.unwrap();

        let report = recover_db(&db, &current, std::slice::from_ref(&older)).await.unwrap();

        // The older-key row opens under the current key now, and no longer
        // under the older one.
        let resealed = stored_env_var(&db, &old_row).await;
        assert_eq!(open(&current, &resealed).as_deref(), Some("old-secret"));
        assert_eq!(open(&older, &resealed), None);
        // The current-key row is untouched.
        assert_eq!(
            open(&current, &stored_env_var(&db, &current_row).await).as_deref(),
            Some("current-secret")
        );
        // The stranger row is byte for byte as it was, and listed.
        assert_eq!(stored_env_var(&db, &stranger_row).await, stranger_plain);
        assert_eq!(report.unopened.len(), 1, "{:?}", report.unopened);
        assert_eq!(report.unopened[0].table, "env_var");
        assert_eq!(report.unopened[0].row, format!("id={stranger_row}"));
        assert_eq!(report.unopened[0].column, "value");
        assert_eq!(report.unopened[0].place, "-");
        // The blob line was resealed in place, its neighbour untouched.
        let app_after =
            oxploy_infra::db::entities::application::Entity::find_by_id(app.application_id.clone())
                .one(&db)
                .await
                .unwrap()
                .unwrap();
        let blob = app_after.env.unwrap();
        let line = blob.lines().find(|l| l.starts_with("BLOB_SECRET=")).unwrap();
        let value = line.split_once('=').unwrap().1;
        assert_eq!(open(&current, value).as_deref(), Some("blob-secret"), "{blob}");
        assert!(blob.contains("PLAIN=here"), "{blob}");
        assert_eq!(report.tables["env_var"].recovered, 1);
        assert_eq!(report.tables["env_var"].current, 1);
    }
}
