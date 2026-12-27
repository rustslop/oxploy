//! Moving a server from one Oxploy instance to another (SRV-022, P11.S09).
//!
//! An instance is one Oxploy: its database, its API and its workers. The
//! instance that manages a server is the source, the one that will is the
//! target. Nothing is done to the containers on the server: the source
//! exports what it knows of the server and of its resources, the target
//! writes that down and takes the server over, and the source stops reaching
//! it.
//!
//! The bundle is the server and its resources as rows, in the names of the
//! tables and columns. Every value an instance keeps `enc:`-encrypted is read
//! with the key of the source and marked in the bundle, and the target stores
//! each again with its own key: a secret never crosses as the ciphertext of
//! another instance. The bundle travels encrypted with a one-time key the
//! target gives at its check, and signed with the key pair of the source,
//! which the target checks and keeps.
//!
//! The key Oxploy reaches the server with is changed. The target makes a key
//! pair at its check, the source lets that key in over the session it holds,
//! the target proves it reaches the server with it before it says the server
//! is its own, and only then does the source take its own key out and stop
//! managing the server. Until the target says so, the source manages the
//! server as before, and takes the key it let in back out where the target
//! did not.
//!
//! Maps to: `coolify/app/Jobs/MigrateServerToInstanceJob.php`,
//!           `coolify/app/Services/ServerTransfer`

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD as BASE64, STANDARD_NO_PAD};
use oxploy_auth::{SigningKey, decrypt, encrypt, parse_key, verify_signature};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, DatabaseTransaction,
    DbBackend, DbErr, EntityTrait, QueryFilter, Set, Statement, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tracing::instrument;

use crate::db::entities::{instance_signing_key, server, server_import, server_transfer, ssh_key};
use crate::error::InfraError;
use crate::process::ProcessExecutor;
use crate::server::ServerContext;
use crate::ssh::{SshClient, SshPool};

/// The shape of the bundle, changed whenever a bundle of one version cannot
/// be read by an instance of another.
pub const BUNDLE_SCHEMA_VERSION: u32 = 1;

/// The source is giving the server away.
pub const TRANSFERRING: &str = "transferring";

/// The source gave the server away and no longer controls it.
pub const TRANSFERRED: &str = "transferred";

/// The target took the server.
pub const CLAIMED: &str = "claimed";

/// A transfer of the source did not end well; the source still manages the
/// server.
pub const FAILED: &str = "failed";

/// The target answered the check and waits for the bundle.
pub const IMPORT_CHECKED: &str = "checked";

/// The target is writing the bundle down.
pub const IMPORT_IMPORTING: &str = "importing";

/// The target took the server and reached it with its new key.
pub const IMPORT_CLAIMED: &str = "claimed";

/// The target kept nothing.
pub const IMPORT_FAILED: &str = "failed";

/// How a value the source kept `enc:`-encrypted is written in a bundle.
const SECRET: &str = "oxploy-secret:";

/// How long the target takes the bundle after its check, in seconds.
const IMPORT_TTL_SECS: i64 = 15 * 60;

/// How long the target tries to reach the server with its new key.
const SSH_PROOF_WAIT: Duration = Duration::from_secs(60);

/// The key types a key made for a server may have.
const KEY_TYPES: &[&str] = &[
    "ssh-ed25519",
    "ssh-rsa",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
];

/// A table of the bundle.
struct Carried {
    table: &'static str,
    /// The primary key.
    id: &'static str,
    /// The columns that name a row of the exporting instance, which the
    /// target does not have: they are left empty there.
    blank: &'static [&'static str],
}

const APPLICATION: Carried = Carried {
    table: "application",
    id: "applicationId",
    blank: &[
        "githubId",
        "gitlabId",
        "giteaId",
        "bitbucketId",
        "azureDevopsId",
        "buildServerId",
        "buildRegistryId",
        "registryId",
        "rollbackRegistryId",
        "buildId",
        // The application's own custom-git key (custom_git_ssh_key_id in
        // the table) is a row of the source instance, as a compose's is.
        "customGitSshKeyId",
    ],
};
const COMPOSE: Carried = Carried {
    table: "compose",
    id: "composeId",
    blank: &[
        "githubId",
        "gitlabId",
        "giteaId",
        "bitbucketId",
        "azureDevopsId",
        "customGitSshKeyId",
    ],
};
const POSTGRES: Carried = Carried { table: "postgres", id: "postgresId", blank: &[] };
const MYSQL: Carried = Carried { table: "mysql", id: "mysqlId", blank: &[] };
const MARIADB: Carried = Carried { table: "mariadb", id: "mariadbId", blank: &[] };
const MONGO: Carried = Carried { table: "mongo", id: "mongoId", blank: &[] };
const REDIS: Carried = Carried { table: "redis", id: "redisId", blank: &[] };
const LIBSQL: Carried = Carried { table: "libsql", id: "libsqlId", blank: &[] };
const ENGINE_DATABASE: Carried =
    Carried { table: "engine_database", id: "engineDatabaseId", blank: &[] };

/// The resources that are on a server.
const RESOURCES: &[Carried] =
    &[APPLICATION, COMPOSE, POSTGRES, MYSQL, MARIADB, MONGO, REDIS, LIBSQL, ENGINE_DATABASE];

/// Of every resource, the column of `mount` that names it.
const MOUNT_OWNERS: &[(&str, &str)] = &[
    ("application", "applicationId"),
    ("compose", "composeId"),
    ("postgres", "postgresId"),
    ("mysql", "mysqlId"),
    ("mariadb", "mariadbId"),
    ("mongo", "mongoId"),
    ("redis", "redisId"),
    ("libsql", "libsqlId"),
    ("engine_database", "engineDatabaseId"),
];

/// Of the resources that have domains, the column of `domain` that names it.
const DOMAIN_OWNERS: &[(&str, &str)] =
    &[("application", "applicationId"), ("compose", "composeId")];

/// What of the server's row names rows of the exporting instance, or is
/// reached through its accounts at a provider.
const SERVER_BLANK: &[&str] = &[
    "jumpServerId",
    "cloudProvider",
    "cloudProviderTokenId",
    "cloudInitScriptId",
    "cloudProvisionStatus",
    "cloudProvisionError",
    "cloudStatus",
    "cloudStatusCheckedAt",
    "cloudflareTunnelId",
    "cloudflareTunnelDnsProviderId",
];

/// The id a network had in the daemon, which the target reads again.
const NETWORK_BLANK: &[&str] = &["dockerId"];

/// The order the target writes the tables of a bundle in, each after what it
/// names; they are removed in the other order.
const WRITE_ORDER: &[&str] = &[
    "project",
    "environment",
    "network",
    "server",
    "application",
    "compose",
    "postgres",
    "mysql",
    "mariadb",
    "mongo",
    "redis",
    "libsql",
    "engine_database",
    "mount",
    "domain",
];

/// Why a transfer did not do what was asked.
#[derive(Debug, thiserror::Error)]
#[allow(clippy::large_enum_variant)]
pub enum TransferError {
    /// The request cannot be carried out and nothing was done: the message
    /// says why.
    #[error("{0}")]
    Refused(String),
    /// Something was attempted and did not end well: the message says what.
    #[error("{0}")]
    Failed(String),
    /// A stored secret could not be read, or the bundle not sealed or
    /// opened.
    #[error("{0}")]
    Crypto(String),
    /// The other instance could not be asked, or did not answer in time: it
    /// may have done what was asked all the same.
    #[error("{0}")]
    Unanswered(String),
    /// The server could not be reached.
    #[error(transparent)]
    Infra(#[from] InfraError),
    /// The database could not be asked.
    #[error(transparent)]
    Db(#[from] DbErr),
    /// A key pair or a signature could not be made.
    #[error("{0}")]
    Key(#[from] oxploy_auth::AuthError),
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn id_is_safe(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn data_key() -> Result<Option<Vec<u8>>, TransferError> {
    let hex = std::env::var("OXPLOY_DATA_KEY").unwrap_or_default();
    if hex.is_empty() {
        return Ok(None);
    }
    Ok(Some(parse_key(&hex).map_err(|e| TransferError::Crypto(e.to_string()))?))
}

/// Store a secret as this instance stores one: with no key configured as it
/// is, and with one as `enc:` and the ciphertext.
fn seal(value: &str) -> Result<String, TransferError> {
    data_key()?.map_or_else(
        || Ok(value.to_owned()),
        |key| {
            encrypt(&key, value)
                .map(|ciphertext| format!("enc:{ciphertext}"))
                .map_err(|e| TransferError::Crypto(e.to_string()))
        },
    )
}

/// Read a stored secret.
fn open(value: &str) -> Result<String, TransferError> {
    let Some(ciphertext) = value.strip_prefix("enc:") else {
        return Ok(value.to_owned());
    };
    let key = data_key()?.ok_or_else(|| {
        TransferError::Crypto(
            "OXPLOY_DATA_KEY is not set; a stored secret cannot be read".to_owned(),
        )
    })?;
    decrypt(&key, ciphertext).map_err(|e| TransferError::Crypto(e.to_string()))
}

fn read_signing_key(pkcs8: &str) -> Result<SigningKey, TransferError> {
    let bytes = BASE64
        .decode(pkcs8)
        .map_err(|_| TransferError::Crypto("the stored signing key is not base64".to_owned()))?;
    SigningKey::from_pkcs8(&bytes).map_err(|e| TransferError::Crypto(e.to_string()))
}

/// The signing key pair of this instance, made where it has none.
///
/// # Errors
///
/// [`TransferError::Crypto`] where the key pair cannot be made or read, and
/// [`TransferError::Db`] where the database cannot be asked.
#[instrument(skip_all)]
pub async fn signing_key(db: &DatabaseConnection) -> Result<SigningKey, TransferError> {
    const ID: &str = "default";
    if let Some(row) = instance_signing_key::Entity::find_by_id(ID.to_owned()).one(db).await? {
        return read_signing_key(&open(&row.private_key)?);
    }
    let pkcs8 = SigningKey::generate()?;
    let pair = read_signing_key(&BASE64.encode(&pkcs8))?;
    let row = instance_signing_key::ActiveModel {
        id: Set(ID.to_owned()),
        public_key: Set(pair.public_key()),
        private_key: Set(seal(&BASE64.encode(&pkcs8))?),
        created_at: Set(now()),
    };
    match row.insert(db).await {
        Ok(_) => Ok(pair),
        Err(error) => {
            // Two processes may make a key at once: the row that was there
            // first is the key of this instance.
            let first = instance_signing_key::Entity::find_by_id(ID.to_owned())
                .one(db)
                .await?
                .ok_or(TransferError::Db(error))?;
            read_signing_key(&open(&first.private_key)?)
        }
    }
}

/// Where the server `id` stands between two instances; `None` where it never
/// moved.
pub async fn transfer_of(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<server_transfer::Model>, DbErr> {
    server_transfer::Entity::find_by_id(id.to_owned()).one(db).await
}

/// Whether this instance gave the server `id` to another and no longer
/// controls it.
pub async fn transferred_away(db: &DatabaseConnection, id: &str) -> Result<bool, DbErr> {
    Ok(transfer_of(db, id).await?.is_some_and(|row| row.status == TRANSFERRED))
}

/// Say that the server `id` is being given to the instance at `url`.
pub async fn begin(db: &DatabaseConnection, id: &str, url: &str) -> Result<(), DbErr> {
    let now = now();
    let row = server_transfer::ActiveModel {
        server_id: Set(id.to_owned()),
        status: Set(TRANSFERRING.to_owned()),
        other_instance_url: Set(Some(url.to_owned())),
        other_instance_key: Set(None),
        export_id: Set(None),
        error: Set(None),
        started_at: Set(Some(now)),
        finished_at: Set(None),
    };
    if transfer_of(db, id).await?.is_some() {
        row.update(db).await?;
    } else {
        row.insert(db).await?;
    }
    Ok(())
}

/// Write where the server `id` stands. What [`begin`] wrote, the instance
/// and when it began, stays; `export_id` and `error` say what is new, and
/// `finished` marks the end.
pub async fn record(
    db: &DatabaseConnection,
    id: &str,
    status: &str,
    export_id: Option<&str>,
    error: Option<&str>,
    finished: bool,
) -> Result<(), DbErr> {
    let before = transfer_of(db, id).await?;
    let keep = |read: fn(&server_transfer::Model) -> Option<String>| before.as_ref().and_then(read);
    let now = now();
    let row = server_transfer::ActiveModel {
        server_id: Set(id.to_owned()),
        status: Set(status.to_owned()),
        other_instance_url: Set(keep(|row| row.other_instance_url.clone())),
        other_instance_key: Set(keep(|row| row.other_instance_key.clone())),
        export_id: Set(export_id
            .map(ToOwned::to_owned)
            .or_else(|| keep(|row| row.export_id.clone()))),
        error: Set(error.map(ToOwned::to_owned)),
        started_at: Set(before.as_ref().and_then(|row| row.started_at).or(Some(now))),
        finished_at: Set(finished.then_some(now)),
    };
    if before.is_some() {
        row.update(db).await?;
    } else {
        row.insert(db).await?;
    }
    Ok(())
}

/// The server and what is on it, as rows.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bundle {
    /// [`BUNDLE_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// When the server was exported, in seconds since the epoch.
    pub exported_at: i64,
    /// The server.
    pub server_id: String,
    /// Each table's rows, each an object of its columns.
    pub tables: BTreeMap<String, Vec<Value>>,
}

/// What the target answers its check with.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ImportCheck {
    /// The id this export is given, which the bundle carries back.
    pub export_id: String,
    /// The one-time key the bundle is encrypted with, hex.
    pub import_key: String,
    /// The public half of the key pair the target made for the server, an
    /// OpenSSH line.
    pub ssh_public_key: String,
}

/// The bundle as it travels: encrypted with the one-time key, and signed.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    /// [`BUNDLE_SCHEMA_VERSION`].
    pub schema_version: u32,
    /// The id the target's check gave this export.
    pub export_id: String,
    /// The instance that exports the server.
    pub source_url: String,
    /// The public half of its signing key, base64.
    pub signer_key: String,
    /// The bundle, encrypted with the one-time key.
    pub ciphertext: String,
    /// The signature of what [`Self::signed_message`] returns, base64.
    pub signature: String,
}

impl Envelope {
    /// What the signature is over.
    #[must_use]
    pub fn signed_message(&self) -> Vec<u8> {
        format!(
            "oxploy-server-transfer:v{}:{}:{}",
            self.schema_version, self.export_id, self.ciphertext
        )
        .into_bytes()
    }
}

/// What an import ended with.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ImportOutcome {
    /// The server, as it is on the target now.
    pub server_id: String,
    /// The target took the server and reached it with its new key.
    pub claimed: bool,
    /// What was left behind, or had to be guessed.
    pub warnings: Vec<String>,
    /// The target had taken this export already.
    pub already: bool,
}

async fn rows_where(
    db: &DatabaseConnection,
    table: &str,
    column: &str,
    value: &str,
) -> Result<Vec<Value>, DbErr> {
    let sql =
        format!(r#"SELECT to_jsonb(t)::text AS "row" FROM "{table}" t WHERE t."{column}" = $1"#);
    let rows = db
        .query_all(Statement::from_sql_and_values(DbBackend::Postgres, sql, [value.into()]))
        .await?;
    Ok(rows
        .into_iter()
        .filter_map(|row| row.try_get::<String>("", "row").ok())
        .filter_map(|text| serde_json::from_str(&text).ok())
        .collect())
}

async fn put_table(
    db: &DatabaseConnection,
    tables: &mut BTreeMap<String, Vec<Value>>,
    table: &str,
    column: &str,
    value: &str,
) -> Result<(), DbErr> {
    let rows = rows_where(db, table, column, value).await?;
    if !rows.is_empty() {
        tables.entry(table.to_owned()).or_default().extend(rows);
    }
    Ok(())
}

fn text_of<'a>(row: &'a Value, column: &str) -> Option<&'a str> {
    row.get(column)?.as_str()
}

fn rows_of<'a>(tables: &'a BTreeMap<String, Vec<Value>>, table: &str) -> &'a [Value] {
    tables.get(table).map_or(&[], Vec::as_slice)
}

/// Read every value a row keeps `enc:`-encrypted with the key of this
/// instance, and mark it in its place.
fn reveal(row: &mut Value) -> Result<(), TransferError> {
    let Value::Object(fields) = row else {
        return Ok(());
    };
    for value in fields.values_mut() {
        if let Value::String(text) = value
            && text.starts_with("enc:")
        {
            *text = format!("{SECRET}{}", open(text)?);
        }
    }
    Ok(())
}

fn id_column_of(table: &str) -> Option<&'static str> {
    match table {
        "server" => Some("serverId"),
        "network" => Some("networkId"),
        "mount" => Some("mountId"),
        "domain" => Some("domainId"),
        "project" => Some("projectId"),
        "environment" => Some("environmentId"),
        other => RESOURCES.iter().find(|carried| carried.table == other).map(|carried| carried.id),
    }
}

fn blanks_of(table: &str) -> &'static [&'static str] {
    match table {
        "server" => SERVER_BLANK,
        "network" => NETWORK_BLANK,
        other => RESOURCES
            .iter()
            .find(|carried| carried.table == other)
            .map_or(&[], |carried| carried.blank),
    }
}

/// Make a row of the bundle a row of this instance: under `organization`, with
/// the columns that named a row of the other instance empty, and every
/// secret stored again with the key of this instance.
/// `jumpServerId` as `jump_server_id`: the snake-case spelling of a
/// camelCase column name, for tables created snake-case.
fn snake_column(column: &str) -> String {
    let mut snake = String::with_capacity(column.len() + 4);
    for character in column.chars() {
        if character.is_ascii_uppercase() {
            snake.push('_');
            snake.push(character.to_ascii_lowercase());
        } else {
            snake.push(character);
        }
    }
    snake
}

/// Name the key the server row is reached with, in both spellings of its
/// column: the server table was created snake-case, so its column is
/// ssh_key_id and a bundle row carries that key (with the source key id
/// in it). Naming only sshKeyId left the source id in place on the
/// target -- jsonb_populate_record ignores a key the table does not
/// have -- and the target then proved SSH with a key it has no row for.
fn set_server_key(fields: &mut serde_json::Map<String, Value>, key_id: &str) {
    fields.insert("sshKeyId".to_owned(), Value::String(key_id.to_owned()));
    fields.insert("ssh_key_id".to_owned(), Value::String(key_id.to_owned()));
}

fn prepare(table: &str, row: &mut Value, organization: &str) -> Result<(), TransferError> {
    let Value::Object(fields) = row else {
        return Ok(());
    };
    // The organization column is `organizationId` on some tables and
    // `organization_id` on others (the project and server tables were
    // created snake-case): rewrite whichever spelling the row carries,
    // or the source organization would be inserted as-is and fail its
    // foreign key on the target.
    for key in ["organizationId", "organization_id"] {
        if let Some(owner) = fields.get_mut(key)
            && owner.is_string()
        {
            *owner = Value::String(organization.to_owned());
        }
    }
    for column in blanks_of(table) {
        fields.insert((*column).to_owned(), Value::Null);
        // The snake-case spelling too, for the same reason: populate_record
        // ignores keys the table does not have, so naming both is safe.
        fields.insert(snake_column(column), Value::Null);
    }
    for value in fields.values_mut() {
        if let Value::String(text) = value
            && let Some(plain) = text.strip_prefix(SECRET)
        {
            *text = seal(plain)?;
        }
    }
    Ok(())
}

/// Export the server `id` and what is on it.
///
/// The server's row, the networks that are its own, and the applications,
/// the composes and the databases on it, with their mounts, their domains and
/// the project and the environment each is in. Nothing else leaves: what
/// names a row of this instance and is not on the server, such as a registry
/// or a Git account, is left empty by the import.
///
/// # Errors
///
/// [`TransferError::Refused`] for the local host or a server that is not
/// there, [`TransferError::Crypto`] where a stored secret cannot be read, and
/// [`TransferError::Db`] where the database cannot be asked.
#[instrument(skip_all, fields(server_id = id))]
pub async fn export_bundle(db: &DatabaseConnection, id: &str) -> Result<Bundle, TransferError> {
    if crate::server::is_local_server_id(Some(id)) {
        return Err(TransferError::Refused(
            "the local host, on which this instance runs, cannot be transferred".to_owned(),
        ));
    }
    let mut tables = BTreeMap::new();
    put_table(db, &mut tables, "server", "serverId", id).await?;
    if rows_of(&tables, "server").is_empty() {
        return Err(TransferError::Refused(format!("server {id} not found")));
    }
    put_table(db, &mut tables, "network", "serverId", id).await?;
    for carried in RESOURCES {
        put_table(db, &mut tables, carried.table, "serverId", id).await?;
    }

    let mut environments = BTreeSet::new();
    let mut ids_of: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    for carried in RESOURCES {
        for row in rows_of(&tables, carried.table) {
            if let Some(environment) = text_of(row, "environmentId") {
                environments.insert(environment.to_owned());
            }
            if let Some(id) = text_of(row, carried.id) {
                ids_of.entry(carried.table).or_default().push(id.to_owned());
            }
        }
    }
    for environment in &environments {
        put_table(db, &mut tables, "environment", "environmentId", environment).await?;
    }
    let mut projects = BTreeSet::new();
    for environment in &environments {
        let project = rows_of(&tables, "environment")
            .iter()
            .find(|row| text_of(row, "environmentId") == Some(environment.as_str()))
            // The environment table's project column is `project_id` (its
            // migration named it through DeriveIden, snake-case), where
            // the project table's own id is `projectId`: accept either, or
            // no project is exported and the environment insert fails its
            // foreign key on the target.
            .and_then(|row| text_of(row, "projectId").or_else(|| text_of(row, "project_id")));
        if let Some(project) = project {
            projects.insert(project.to_owned());
        }
    }
    for project in &projects {
        put_table(db, &mut tables, "project", "projectId", project).await?;
    }
    for (table, column) in MOUNT_OWNERS {
        for owner in ids_of.get(table).into_iter().flatten() {
            put_table(db, &mut tables, "mount", column, owner).await?;
        }
    }
    for (table, column) in DOMAIN_OWNERS {
        for owner in ids_of.get(table).into_iter().flatten() {
            put_table(db, &mut tables, "domain", column, owner).await?;
        }
    }

    for rows in tables.values_mut() {
        for row in rows {
            reveal(row)?;
        }
    }
    Ok(Bundle {
        schema_version: BUNDLE_SCHEMA_VERSION,
        exported_at: now(),
        server_id: id.to_owned(),
        tables,
    })
}

/// Encrypt the bundle with the one-time key and sign it.
///
/// # Errors
///
/// [`TransferError::Crypto`] where the bundle cannot be encrypted.
pub fn seal_envelope(
    bundle: &Bundle,
    check: &ImportCheck,
    source_url: &str,
    key: &SigningKey,
) -> Result<Envelope, TransferError> {
    let plain = serde_json::to_vec(bundle)
        .map_err(|e| TransferError::Crypto(format!("the bundle cannot be written: {e}")))?;
    let plain = String::from_utf8(plain)
        .map_err(|_| TransferError::Crypto("the bundle is not UTF-8".to_owned()))?;
    let one_time = parse_key(&check.import_key).map_err(|e| {
        TransferError::Crypto(format!("the key given at the check cannot be read: {e}"))
    })?;
    let ciphertext = encrypt(&one_time, &plain)
        .map_err(|e| TransferError::Crypto(format!("the bundle cannot be encrypted: {e}")))?;
    let mut envelope = Envelope {
        schema_version: bundle.schema_version,
        export_id: check.export_id.clone(),
        source_url: source_url.to_owned(),
        signer_key: key.public_key(),
        ciphertext,
        signature: String::new(),
    };
    envelope.signature = key.sign(&envelope.signed_message());
    Ok(envelope)
}

/// Whether `blob` is the base64 of a public key: alphanumerics plus the
/// three standard-base64 marks. The `/` matters — most random keys carry
/// one somewhere, and refusing them made the check fail most of the time.
fn blob_is_base64(blob: &str) -> bool {
    !blob.is_empty()
        && blob.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
}

async fn make_key_pair(dir: &Path) -> Result<(String, String), TransferError> {
    let path = dir.join("key");
    let output = tokio::process::Command::new("ssh-keygen")
        .arg("-t")
        .arg("ed25519")
        .arg("-f")
        .arg(&path)
        .arg("-N")
        .arg("")
        .arg("-q")
        .output()
        .await
        .map_err(|e| TransferError::Failed(format!("ssh-keygen could not be started: {e}")))?;
    if !output.status.success() {
        return Err(TransferError::Failed(format!(
            "ssh-keygen failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let read = |file: &Path| {
        std::fs::read_to_string(file)
            .map_err(|e| TransferError::Failed(format!("the key pair could not be read: {e}")))
    };
    let private = read(&path)?;
    let public = read(Path::new(&format!("{}.pub", path.display())))?;
    let mut fields = public.split_whitespace();
    let kind = fields.next().unwrap_or_default();
    let blob = fields.next().unwrap_or_default();
    let valid = KEY_TYPES.contains(&kind) && blob_is_base64(blob);
    if !valid {
        return Err(TransferError::Failed(
            "ssh-keygen wrote a key of a type this does not read".to_owned(),
        ));
    }
    Ok((private, format!("{kind} {blob}")))
}

/// Make a key pair for the server the target takes, as `ssh-keygen` makes
/// one: with arguments alone and in a directory of its own.
async fn new_ssh_key_pair() -> Result<(String, String), TransferError> {
    let dir = std::env::temp_dir().join(format!("oxploy-transfer-{}", ulid::Ulid::new()));
    std::fs::create_dir_all(&dir)
        .map_err(|e| TransferError::Failed(format!("a key pair could not be made: {e}")))?;
    let made = make_key_pair(&dir).await;
    let _unused = std::fs::remove_dir_all(&dir);
    made
}

/// The check of the target: that it can take the server, and what the source
/// needs to send the bundle.
///
/// A key pair is made for the server here, and a one-time key for the bundle.
/// Both are kept for 15 minutes with the export's id, which is what the
/// bundle carries back. The imports whose time ran out are removed.
///
/// # Errors
///
/// [`TransferError::Refused`] for the local host, an id that cannot be a
/// server's, or a server this instance has already; [`TransferError::Failed`]
/// where no key pair can be made.
#[instrument(skip_all, fields(server_id))]
pub async fn import_check(
    db: &DatabaseConnection,
    server_id: &str,
    organization_id: &str,
) -> Result<ImportCheck, TransferError> {
    if crate::server::is_local_server_id(Some(server_id)) {
        return Err(TransferError::Refused(
            "the local host, on which this instance runs, cannot be taken over".to_owned(),
        ));
    }
    if !id_is_safe(server_id) {
        return Err(TransferError::Refused("server_id is not an id of a server".to_owned()));
    }
    if server::Entity::find_by_id(server_id.to_owned()).one(db).await?.is_some() {
        return Err(TransferError::Refused(format!(
            "this instance has a server with the id {server_id} already"
        )));
    }
    let now = now();
    server_import::Entity::delete_many()
        .filter(server_import::Column::ExpiresAt.lt(now))
        .exec(db)
        .await?;
    let (private, public) = new_ssh_key_pair().await?;
    let export_id = ulid::Ulid::new().to_string();
    let import_key = oxploy_auth::generate_key();
    server_import::ActiveModel {
        export_id: Set(export_id.clone()),
        server_id: Set(server_id.to_owned()),
        organization_id: Set(organization_id.to_owned()),
        source_url: Set(None),
        public_key: Set(public.clone()),
        private_key: Set(seal(&private)?),
        import_key: Set(seal(&import_key)?),
        status: Set(IMPORT_CHECKED.to_owned()),
        error: Set(None),
        created_at: Set(now),
        expires_at: Set(now + IMPORT_TTL_SECS),
    }
    .insert(db)
    .await?;
    Ok(ImportCheck { export_id, import_key, ssh_public_key: public })
}

/// Insert a row of `table` as the bundle has it, typed by the table itself.
async fn insert_row(
    tx: &DatabaseTransaction,
    table: &str,
    row: &Value,
    ignore_conflict: bool,
) -> Result<u64, DbErr> {
    let tail = if ignore_conflict { " ON CONFLICT DO NOTHING" } else { "" };
    let sql = format!(
        r#"INSERT INTO "{table}" SELECT * FROM jsonb_populate_record(NULL::"{table}", $1::jsonb){tail}"#
    );
    let json = serde_json::to_string(row).unwrap_or_default();
    let result =
        tx.execute(Statement::from_sql_and_values(DbBackend::Postgres, sql, [json.into()])).await?;
    Ok(result.rows_affected())
}

async fn column_text(
    tx: &DatabaseTransaction,
    table: &str,
    key_column: &str,
    key: &str,
    column: &str,
) -> Result<Option<String>, DbErr> {
    let sql =
        format!(r#"SELECT "{column}"::text AS "value" FROM "{table}" WHERE "{key_column}" = $1"#);
    let row = tx
        .query_one(Statement::from_sql_and_values(DbBackend::Postgres, sql, [key.into()]))
        .await?;
    Ok(row.and_then(|row| row.try_get::<String>("", "value").ok()))
}

/// The rows an import wrote, to remove where the server cannot be reached.
#[derive(Debug, Default)]
struct Written {
    /// Each table's rows, by id, in the order they were written.
    rows: BTreeMap<String, Vec<String>>,
    /// The key pair made for the server, once it is a row of `ssh_key`.
    key_id: String,
}

async fn write_rows(
    tx: &DatabaseTransaction,
    bundle: &Bundle,
    organization: &str,
    pending: &server_import::Model,
    envelope: &Envelope,
) -> Result<Written, TransferError> {
    let key_id = ulid::Ulid::new().to_string();
    ssh_key::ActiveModel {
        ssh_key_id: Set(key_id.clone()),
        private_key: Set(pending.private_key.clone()),
        public_key: Set(pending.public_key.clone()),
        name: Set(format!("oxploy-transfer-{}", pending.server_id)),
        description: Set(Some("Made for the server as another instance gave it away".to_owned())),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
        last_used_at: Set(None),
        organization_id: Set(organization.to_owned()),
    }
    .insert(tx)
    .await?;

    let mut written = Written { rows: BTreeMap::new(), key_id };
    for table in WRITE_ORDER {
        for row in rows_of(&bundle.tables, table) {
            let mut row = row.clone();
            prepare(table, &mut row, organization)?;
            let id_column = id_column_of(table).unwrap_or_default();
            let id = text_of(&row, id_column).unwrap_or_default().to_owned();
            let shared = *table == "project" || *table == "environment";
            // The project table was created snake-case: its organization
            // column is organization_id (the entity field carries no
            // column_name override), where network's is organizationId.
            // Asking for organizationId here failed the whole import with
            // a column that does not exist.
            if *table == "project"
                && let Some(owner) =
                    column_text(tx, "project", "projectId", &id, "organization_id").await?
                && owner != organization
            {
                return Err(TransferError::Refused(format!(
                    "the project {id} is on this instance already, in another organization"
                )));
            }
            if *table == "server" {
                let Value::Object(fields) = &mut row else {
                    return Err(TransferError::Refused(
                        "the bundle's server is not a row".to_owned(),
                    ));
                };
                set_server_key(fields, &written.key_id);
            }
            if insert_row(tx, table, &row, shared).await? == 0 {
                continue;
            }
            written.rows.entry((*table).to_owned()).or_default().push(id);
        }
    }
    let now = now();
    server_transfer::ActiveModel {
        server_id: Set(pending.server_id.clone()),
        status: Set(CLAIMED.to_owned()),
        other_instance_url: Set(Some(envelope.source_url.clone())),
        other_instance_key: Set(Some(envelope.signer_key.clone())),
        export_id: Set(Some(envelope.export_id.clone())),
        error: Set(None),
        started_at: Set(Some(now)),
        finished_at: Set(Some(now)),
    }
    .insert(tx)
    .await?;
    keep_import(tx, &pending.export_id, IMPORT_IMPORTING, None).await?;
    Ok(written)
}

/// Keep the status of an import, and its error where there is one.
async fn keep_import(
    db: &impl ConnectionTrait,
    export_id: &str,
    status: &str,
    error: Option<&str>,
) -> Result<(), DbErr> {
    let mut row: server_import::ActiveModel =
        server_import::ActiveModel { export_id: Set(export_id.to_owned()), ..Default::default() };
    row.status = Set(status.to_owned());
    row.error = Set(error.map(|reason| reason.chars().take(2000).collect()));
    row.update(db).await?;
    Ok(())
}

/// Remove what an import wrote, in the other order than it was written.
async fn unwrite(db: &DatabaseConnection, written: &Written) -> Result<(), DbErr> {
    let tx = db.begin().await?;
    for table in WRITE_ORDER.iter().rev() {
        let Some(column) = id_column_of(table) else {
            continue;
        };
        for id in written.rows.get(*table).into_iter().flatten() {
            let sql = format!(r#"DELETE FROM "{table}" WHERE "{column}" = $1"#);
            tx.execute(Statement::from_sql_and_values(
                DbBackend::Postgres,
                sql,
                [id.as_str().into()],
            ))
            .await?;
        }
    }
    ssh_key::Entity::delete_by_id(written.key_id.clone()).exec(&tx).await?;
    tx.commit().await
}

/// Take the bundle into this instance.
///
/// The signature is checked first, with the key the envelope names and this
/// instance then keeps. The rows are written in one transaction, under the
/// organization of whoever asked, with every secret stored again with the
/// key of this instance and what named a row of the other instance left
/// empty. Then the server is reached with the key made at the check: where
/// that fails, everything written is removed again and the other instance
/// still manages the server.
///
/// An export this instance took already is answered as taken, so that a
/// source which did not hear the first answer can ask again.
///
/// # Errors
///
/// [`TransferError::Refused`] where the bundle cannot be taken and nothing
/// was written; [`TransferError::Failed`] where the server could not be
/// reached with the new key and what was written was removed again.
#[instrument(skip_all, fields(export_id = envelope.export_id))]
pub async fn import_bundle(
    db: &DatabaseConnection,
    envelope: &Envelope,
    organization: &str,
    data_dir: &str,
) -> Result<ImportOutcome, TransferError> {
    if envelope.schema_version != BUNDLE_SCHEMA_VERSION {
        return Err(TransferError::Refused(format!(
            "the bundle is of version {} and this instance reads version {BUNDLE_SCHEMA_VERSION}: \
             bring both instances to the same version",
            envelope.schema_version
        )));
    }
    let pending = server_import::Entity::find_by_id(envelope.export_id.clone())
        .one(db)
        .await?
        .ok_or_else(|| {
            TransferError::Refused(format!(
                "this instance was not asked to take the export {} in the last {IMPORT_TTL_SECS} \
                 seconds, or took it already: transfer again",
                envelope.export_id
            ))
        })?;
    if pending.status == IMPORT_CLAIMED {
        return Ok(ImportOutcome {
            server_id: pending.server_id,
            claimed: true,
            warnings: Vec::new(),
            already: true,
        });
    }
    if pending.status != IMPORT_CHECKED || pending.expires_at < now() {
        return Err(TransferError::Refused(format!(
            "the export {} is {} and cannot be taken: transfer again",
            envelope.export_id, pending.status
        )));
    }
    if pending.organization_id != organization {
        return Err(TransferError::Refused(
            "the export was asked for by another organization of this instance".to_owned(),
        ));
    }
    let signed =
        verify_signature(&envelope.signer_key, &envelope.signed_message(), &envelope.signature)
            .map_err(|e| TransferError::Refused(format!("the bundle cannot be checked: {e}")))?;
    if !signed {
        return Err(TransferError::Refused(
            "the signature of the bundle does not match the key it names".to_owned(),
        ));
    }
    let one_time = open(&pending.import_key)?;
    let one_time = parse_key(&one_time)
        .map_err(|e| TransferError::Crypto(format!("the key of the check cannot be read: {e}")))?;
    let plain = decrypt(&one_time, &envelope.ciphertext).map_err(|_| {
        TransferError::Refused(
            "the bundle cannot be read with the key given at the check".to_owned(),
        )
    })?;
    let bundle: Bundle = serde_json::from_str(&plain)
        .map_err(|_| TransferError::Refused("the bundle cannot be read".to_owned()))?;
    let server_row = rows_of(&bundle.tables, "server").first();
    if bundle.schema_version != BUNDLE_SCHEMA_VERSION
        || bundle.server_id != pending.server_id
        || server_row.is_none_or(|row| text_of(row, "serverId") != Some(pending.server_id.as_str()))
    {
        return Err(TransferError::Refused(
            "the bundle is not of the server this instance was asked to take".to_owned(),
        ));
    }
    if server::Entity::find_by_id(pending.server_id.clone()).one(db).await?.is_some() {
        return Err(TransferError::Refused(format!(
            "this instance has a server with the id {} already",
            pending.server_id
        )));
    }

    let written = {
        let tx = db.begin().await?;
        match Box::pin(write_rows(&tx, &bundle, organization, &pending, envelope)).await {
            Ok(written) => {
                tx.commit().await?;
                written
            }
            Err(error) => {
                let _unused = tx.rollback().await;
                keep_import(db, &pending.export_id, IMPORT_FAILED, Some(&error.to_string()))
                    .await?;
                return Err(TransferError::Refused(format!(
                    "the bundle could not be written: {error}"
                )));
            }
        }
    };

    let known_hosts = SshClient::default_known_hosts_path(data_dir);
    let reached = tokio::time::timeout(
        SSH_PROOF_WAIT,
        SshPool::global().acquire_for_server(db, &pending.server_id, &known_hosts),
    )
    .await;
    let refused = match reached {
        Ok(Ok(_session)) => None,
        Ok(Err(error)) => Some(error.to_string()),
        Err(_) => Some(format!("it did not answer within {} seconds", SSH_PROOF_WAIT.as_secs())),
    };
    if let Some(why) = refused {
        let removed = match unwrite(db, &written).await {
            Ok(()) => String::new(),
            Err(error) => {
                format!(" What was written here could not all be removed again: {error}.")
            }
        };
        let reason = format!("the server could not be reached with the new key: {why}");
        keep_import(db, &pending.export_id, IMPORT_FAILED, Some(&reason)).await?;
        SshPool::global().evict(&pending.server_id).await;
        return Err(TransferError::Failed(format!(
            "{reason}. The other instance still manages the server.{removed}"
        )));
    }

    keep_import(db, &pending.export_id, IMPORT_CLAIMED, None).await?;
    let mut source: server_import::ActiveModel = server_import::ActiveModel {
        export_id: Set(pending.export_id.clone()),
        ..Default::default()
    };
    source.import_key = Set(seal("")?);
    server_import::Entity::update(source).exec(db).await?;
    Ok(ImportOutcome {
        server_id: pending.server_id,
        claimed: true,
        warnings: vec![format!(
            "the server was taken from {}; what named a row of that instance, such as a Git \
             account, a registry or a cloud provider account, was left empty",
            envelope.source_url
        )],
        already: false,
    })
}

/// The fingerprint of a public key, as `ssh-keygen -l` writes it; `None`
/// where it cannot be read.
#[must_use]
pub fn public_key_fingerprint(public_key: &str) -> Option<String> {
    let blob = BASE64.decode(public_key.split_whitespace().nth(1)?).ok()?;
    Some(format!("SHA256:{}", STANDARD_NO_PAD.encode(Sha256::digest(blob))))
}

/// Let the key `public_key` in on the server of `ctx`, once, for the user
/// Oxploy reaches it with. Nothing else in the file changes.
///
/// # Errors
///
/// [`TransferError::Refused`] where the key is not one of the types this
/// reads, and [`TransferError::Infra`] where the server cannot be reached or
/// did not do it.
#[allow(clippy::future_not_send)]
#[instrument(skip_all, fields(server_id))]
pub async fn authorize_key(ctx: &ServerContext, public_key: &str) -> Result<(), TransferError> {
    let mut fields = public_key.split_whitespace();
    let kind = fields.next().unwrap_or_default();
    let blob = fields.next().unwrap_or_default();
    if !KEY_TYPES.contains(&kind) || !blob_is_base64(blob) {
        return Err(TransferError::Refused(
            "the key the other instance made is not one this can let in".to_owned(),
        ));
    }
    let script = AUTHORIZE_KEY.replace("__KEY__", &format!("{kind} {blob} oxploy-import"));
    ran(ctx, &script).await
}

/// Take the key of `fingerprint` out of the keys allowed to log in as the
/// user Oxploy reaches the server of `ctx` with. A key that is not there is
/// an error.
#[allow(clippy::future_not_send)]
#[instrument(skip_all, fields(server_id, fingerprint))]
pub async fn drop_key(ctx: &ServerContext, fingerprint: &str) -> Result<(), TransferError> {
    if !crate::server::security::is_fingerprint(fingerprint) {
        return Err(TransferError::Refused("Invalid key fingerprint".to_owned()));
    }
    ran(ctx, &DROP_KEY.replace("__FINGERPRINT__", fingerprint)).await
}

async fn ran(ctx: &ServerContext, script: &str) -> Result<(), TransferError> {
    let output = ctx.executor().exec(script).await?;
    if output.exit_code != 0 {
        let reason = output
            .stderr
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty())
            .map_or_else(|| format!("exit code {}", output.exit_code), ToOwned::to_owned);
        return Err(TransferError::Failed(reason));
    }
    Ok(())
}

/// Let one key into `authorized_keys`, as the user Oxploy reaches the server
/// with, behind the lock P11.S03 takes for a removal.
const AUTHORIZE_KEY: &str = r#"
set -e
umask 077
mkdir -p "$HOME/.ssh"
f="$HOME/.ssh/authorized_keys"
touch "$f"
key="__KEY__"
# A mkdir spinlock, not flock: busybox flock (what an Alpine server has)
# takes no fd form and fails at once, which read as a lock held by another
# change. mkdir is atomic on every shell Oxploy writes for.
lockdir="$f.oxploy.lockdir"
tried=0
while ! mkdir "$lockdir" 2>/dev/null; do
    tried=$((tried + 1))
    [ "$tried" -lt 60 ] || { echo "Another change of the keys is in progress, try again" >&2; exit 1; }
    sleep 0.5
done
trap 'rmdir "$lockdir" 2>/dev/null' EXIT INT TERM
# A file whose last line has no trailing newline would merge the new
# key into that line (sshd then reads one key, not two, and the new key
# is never let in -- found by the two-instance transfer proving SSH with
# the target key on a machine whose authorized_keys ended unterminated).
if [ -s "$f" ] && [ -n "$(tail -c 1 "$f")" ]; then
    printf '\n' >> "$f"
fi
grep -qxF -- "$key" "$f" || printf '%s\n' "$key" >> "$f"
rmdir "$lockdir" 2>/dev/null
trap - EXIT INT TERM
"#;

/// Take every line of `authorized_keys` that holds the key of a fingerprint
/// out, as P11.S03 does, which refuses the key Oxploy itself uses and this
/// does not.
const DROP_KEY: &str = r#"
set -e
f="$HOME/.ssh/authorized_keys"
target=__FINGERPRINT__
# The mkdir spinlock of AUTHORIZE_KEY: busybox flock takes no fd form.
lockdir="$f.oxploy.lockdir"
tried=0
while ! mkdir "$lockdir" 2>/dev/null; do
    tried=$((tried + 1))
    [ "$tried" -lt 60 ] || { echo "Another key removal is in progress, try again" >&2; exit 1; }
    sleep 0.5
done
trap 'rmdir "$lockdir" 2>/dev/null' EXIT INT TERM
[ -f "$f" ] || { echo "Key not found" >&2; exit 1; }
tmp=$(mktemp)
removed=0
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in '' | '#'*) printf '%s\n' "$line" >> "$tmp"; continue ;; esac
    fp=$(printf '%s\n' "$line" | ssh-keygen -lf /dev/stdin 2>/dev/null | awk '{print $2}')
    if [ "$fp" = "$target" ]; then removed=$((removed+1)); continue; fi
    printf '%s\n' "$line" >> "$tmp"
done < "$f"
if [ "$removed" -eq 0 ]; then rm -f "$tmp"; echo "Key not found" >&2; exit 1; fi
cp "$f" "$f.oxploy.bak"
cat "$tmp" > "$f"
rm -f "$tmp"
"#;

/// The address of another instance, checked before anything is sent to it.
///
/// It must be `https`. Plain `http` is taken only for an address of a private
/// network or of this machine, as two instances of one network are: to any
/// other address the bundle would carry the secrets of a server in the open.
///
/// # Errors
///
/// [`TransferError::Refused`] with what is wrong with the address.
pub fn instance_url(raw: &str) -> Result<String, TransferError> {
    let refused = |why: &str| TransferError::Refused(format!("target_url {why}"));
    let trimmed = raw.trim().trim_end_matches('/');
    let mut url = reqwest::Url::parse(trimmed).map_err(|_| refused("is not an address"))?;
    let private = match url.host_str() {
        Some("localhost") => true,
        Some(host) => match host.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private(),
            Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || ip.segments()[0] & 0xfe00 == 0xfc00,
            Err(_) => false,
        },
        None => false,
    };
    if url.scheme() != "https" && !(url.scheme() == "http" && private) {
        return Err(refused(
            "must use https, because the transfer sends credentials: plain http is taken for a \
             private address only",
        ));
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(refused("must be an address alone, without a user, a query or a fragment"));
    }
    url.set_path("/");
    url.set_fragment(None);
    Ok(url.to_string().trim_end_matches('/').to_owned())
}

/// What the target answers an import with.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ImportAnswer {
    /// The target took the server and reached it with its new key.
    pub claimed: bool,
    /// Why it did not.
    pub error: Option<String>,
}

/// Where an import stands on the target.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ImportStatus {
    /// `checked`, `importing`, `claimed` or `failed`.
    pub status: String,
    /// Why it failed.
    pub error: Option<String>,
}

/// Another instance, as this one talks to it: over an address that passed
/// [`instance_url`], with the token of an API key, following no redirect so
/// that the token stays with the address it was given for.
pub struct Target {
    base: String,
    http: reqwest::Client,
}

impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Target").field("base", &self.base).finish_non_exhaustive()
    }
}

/// How long the target gets to answer the check, or where an export stands.
const ASK_WAIT: Duration = Duration::from_secs(20);

/// How long the target gets to take a bundle and reach the server.
const IMPORT_WAIT: Duration = Duration::from_secs(180);

fn detail_of(body: &str) -> String {
    let said = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| value.get("detail").and_then(Value::as_str).map(ToOwned::to_owned))
        .unwrap_or_else(|| body.trim().to_owned());
    said.chars().take(500).collect()
}

impl Target {
    /// The instance at `url`, asked with `token`.
    ///
    /// # Errors
    ///
    /// [`TransferError::Refused`] where the address is not one anything may
    /// be sent to, or the token is empty.
    pub fn new(url: &str, token: &str) -> Result<Self, TransferError> {
        let base = instance_url(url)?;
        let token = token.trim();
        let token = token
            .strip_prefix("Bearer ")
            .or_else(|| token.strip_prefix("bearer "))
            .unwrap_or(token)
            .trim();
        if token.is_empty() || token.len() > 4096 || token.chars().any(char::is_control) {
            return Err(TransferError::Refused(
                "target_token must be the API key of an administrator of the other instance"
                    .to_owned(),
            ));
        }
        let mut headers = reqwest::header::HeaderMap::new();
        let mut value = reqwest::header::HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| TransferError::Refused("target_token cannot be sent".to_owned()))?;
        value.set_sensitive(true);
        headers.insert(reqwest::header::AUTHORIZATION, value);
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| TransferError::Failed(format!("no client could be made: {e}")))?;
        Ok(Self { base, http })
    }

    /// The address of the other instance, as it was checked.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.base
    }

    async fn send(
        &self,
        request: reqwest::RequestBuilder,
        wait: Duration,
        what: &str,
    ) -> Result<reqwest::Response, TransferError> {
        request.timeout(wait).send().await.map_err(|e| {
            TransferError::Unanswered(format!("the other instance was not asked to {what}: {e}"))
        })
    }

    async fn refused_of(response: reqwest::Response, what: &str) -> TransferError {
        let status = response.status();
        let detail = response.text().await.map_or_default(|body| detail_of(&body));
        match status {
            reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN => {
                TransferError::Failed("the other instance does not accept the token".to_owned())
            }
            reqwest::StatusCode::NOT_FOUND => TransferError::Failed(format!(
                "the other instance does not support server transfer, or has no {what}"
            )),
            _ => TransferError::Failed(format!("the other instance answered {status}: {detail}")),
        }
    }

    /// Ask the target whether it can take the server `id`.
    ///
    /// # Errors
    ///
    /// [`TransferError::Unanswered`] where it could not be asked in time, and
    /// [`TransferError::Failed`] where it refused.
    #[instrument(skip_all, fields(server_id))]
    pub async fn check(&self, server_id: &str) -> Result<ImportCheck, TransferError> {
        let url = format!("{}/api/v1/servers/import/check", self.base);
        let response = self
            .send(
                self.http.get(&url).query(&[("server_id", server_id)]),
                ASK_WAIT,
                "check the server",
            )
            .await?;
        if !response.status().is_success() {
            return Err(Self::refused_of(response, "route to take a server").await);
        }
        response.json().await.map_err(|e| {
            TransferError::Failed(format!("the check of the other instance could not be read: {e}"))
        })
    }

    /// Send the bundle to the target.
    ///
    /// # Errors
    ///
    /// [`TransferError::Unanswered`] where it was not heard in time: the
    /// target can still have taken the server, so its status is asked for
    /// then; and [`TransferError::Failed`] where it refused.
    #[instrument(skip_all, fields(export_id = envelope.export_id))]
    pub async fn import(&self, envelope: &Envelope) -> Result<ImportAnswer, TransferError> {
        let url = format!("{}/api/v1/servers/import", self.base);
        let response =
            self.send(self.http.post(&url).json(envelope), IMPORT_WAIT, "take the server").await?;
        let status = response.status();
        if !status.is_success() {
            let detail = response.text().await.map_or_default(|body| detail_of(&body));
            if status == reqwest::StatusCode::NOT_FOUND {
                return Err(TransferError::Failed(
                    "the other instance does not support server transfer".to_owned(),
                ));
            }
            return Err(TransferError::Failed(format!(
                "the other instance did not take the server: {detail}"
            )));
        }
        response.json().await.map_err(|e| {
            TransferError::Unanswered(format!(
                "the answer of the other instance could not be read: {e}"
            ))
        })
    }

    /// Ask the target where the export `export_id` stands; `None` where it
    /// knows of no such export.
    ///
    /// # Errors
    ///
    /// [`TransferError::Unanswered`] and [`TransferError::Failed`] as for
    /// [`Self::check`].
    #[instrument(skip_all, fields(export_id))]
    pub async fn status_of(&self, export_id: &str) -> Result<Option<ImportStatus>, TransferError> {
        let url = format!("{}/api/v1/servers/import/{export_id}", self.base);
        let response =
            self.send(self.http.get(&url), ASK_WAIT, "say where the export stands").await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(Self::refused_of(response, "such export").await);
        }
        response.json().await.map(Some).map_err(|e| {
            TransferError::Failed(format!(
                "the answer of the other instance could not be read: {e}"
            ))
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorize_key_script_quotes_the_key_it_lets_in() {
        // The key line holds spaces ("ssh-ed25519 AAAA... oxploy-import"):
        // unquoted, the shell would run the blob as a command instead of
        // assigning it.
        assert!(AUTHORIZE_KEY.contains("key=\"__KEY__\""), "{AUTHORIZE_KEY}");
        // A file with no trailing newline gets one before the append, or
        // the new key merges into the last line and sshd never sees it.
        assert!(AUTHORIZE_KEY.contains("tail -c 1"), "{AUTHORIZE_KEY}");
        // The lock is a mkdir spinlock: busybox flock takes no fd form
        // (`flock -w 30 9` fails at once on Alpine, reading as a lock held
        // by another change), and fd-form flock is what these scripts had.
        for script in [AUTHORIZE_KEY, DROP_KEY] {
            assert!(script.contains("oxploy.lockdir"), "{script}");
            assert!(!script.contains("flock -w"), "{script}");
        }
    }

    #[test]
    fn prepare_rewrites_either_organization_spelling_and_blanks_snake_columns() {
        assert_eq!(snake_column("jumpServerId"), "jump_server_id");
        assert_eq!(
            snake_column("cloudflareTunnelDnsProviderId"),
            "cloudflare_tunnel_dns_provider_id"
        );
        assert_eq!(snake_column("dockerId"), "docker_id");
        let mut row =
            serde_json::json!({"organization_id": "source-org", "jump_server_id": "jump-1"});
        assert!(prepare("server", &mut row, "target-org").is_ok());
        assert_eq!(row["organization_id"], serde_json::json!("target-org"));
        assert_eq!(row["jump_server_id"], serde_json::Value::Null);
        // An application's custom-git key is a row of the source instance
        // (custom_git_ssh_key_id, snake-case in the table), as a compose's is.
        let mut app =
            serde_json::json!({"custom_git_ssh_key_id": "source-key", "githubId": "gh-1"});
        assert!(prepare("application", &mut app, "target-org").is_ok());
        assert_eq!(app["custom_git_ssh_key_id"], serde_json::Value::Null);
        assert_eq!(app["githubId"], serde_json::Value::Null);
    }

    #[test]
    fn set_server_key_names_both_spellings_of_the_column() {
        // The server table's column is ssh_key_id (snake-case creation);
        // the bundle row carries the source key under that spelling, so
        // setting only sshKeyId would leave the source id in place.
        let mut row = serde_json::json!({"ssh_key_id": "source-key"});
        set_server_key(row.as_object_mut().unwrap(), "target-key");
        assert_eq!(row["ssh_key_id"], serde_json::json!("target-key"));
        assert_eq!(row["sshKeyId"], serde_json::json!("target-key"));
    }

    #[test]
    fn key_blob_check_accepts_standard_base64_including_slashes() {
        assert!(blob_is_base64(
            "AAAAC3NzaC1lZDI1NTE5AAAAIIL65Rsh6l0ggErPCntQQF3gsJrqxkluZaa9j1n+Jxub"
        ));
        assert!(blob_is_base64("abc/DEF+123="));
        assert!(!blob_is_base64(""));
        assert!(!blob_is_base64("bad-blob!"));
    }

    #[test]
    fn fingerprint_matches_ssh_keygen() {
        // Generated with ssh-keygen -t ed25519; the expected value is
        // `ssh-keygen -lf` on the public half.
        let public = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMAd/tlwfA08if3YS7kA7ROTU6haAgx/bKb6fq3ciOmz axent@249013";
        assert_eq!(
            public_key_fingerprint(public).as_deref(),
            Some("SHA256:3NtqPIajktXYSm+aGRFL2AncnOIcjMyR1RGzQdmGQSU")
        );
        assert_eq!(public_key_fingerprint("ssh-ed25519"), None);
        assert_eq!(public_key_fingerprint("ssh-ed25519 !!!not-base64!!!"), None);
        assert_eq!(public_key_fingerprint(""), None);
    }

    #[test]
    fn instance_url_rules() {
        assert_eq!(instance_url("https://example.com").unwrap(), "https://example.com");
        assert_eq!(instance_url("https://example.com/").unwrap(), "https://example.com");
        assert_eq!(instance_url("http://192.168.1.5:3000").unwrap(), "http://192.168.1.5:3000");
        assert_eq!(instance_url("http://localhost:3000").unwrap(), "http://localhost:3000");
        assert_eq!(instance_url("http://127.0.0.1:3000").unwrap(), "http://127.0.0.1:3000");
        assert!(matches!(instance_url("http://8.8.8.8:3000"), Err(TransferError::Refused(_))));
        assert!(matches!(instance_url("http://example.com"), Err(TransferError::Refused(_))));
        assert!(matches!(instance_url("https://user@example.com"), Err(TransferError::Refused(_))));
        assert!(matches!(instance_url("https://example.com/?x=1"), Err(TransferError::Refused(_))));
        assert!(matches!(instance_url("not a url"), Err(TransferError::Refused(_))));
    }

    #[test]
    fn sealed_envelope_round_trips_and_verifies() {
        let pkcs8 = SigningKey::generate().unwrap();
        let key = SigningKey::from_pkcs8(&pkcs8).unwrap();
        let mut tables = BTreeMap::new();
        tables.insert(
            "server".to_owned(),
            vec![serde_json::json!({"serverId": "srv_1", "name": "vp"})],
        );
        let bundle = Bundle {
            schema_version: BUNDLE_SCHEMA_VERSION,
            exported_at: 1_700_000_000,
            server_id: "srv_1".to_owned(),
            tables: tables.clone(),
        };
        let check = ImportCheck {
            export_id: "exp_1".to_owned(),
            import_key: oxploy_auth::generate_key(),
            ssh_public_key: "ssh-ed25519 AAAAC3test".to_owned(),
        };
        let envelope = seal_envelope(&bundle, &check, "https://source.example.com", &key).unwrap();
        assert_eq!(envelope.export_id, "exp_1");
        assert_eq!(
            envelope.signed_message(),
            format!(
                "oxploy-server-transfer:v{}:exp_1:{}",
                BUNDLE_SCHEMA_VERSION, envelope.ciphertext
            )
            .into_bytes()
        );
        assert!(
            verify_signature(&envelope.signer_key, &envelope.signed_message(), &envelope.signature)
                .unwrap()
        );
        // A tampered ciphertext does not verify.
        let mut tampered = envelope.clone();
        tampered.ciphertext.push('x');
        assert!(
            !verify_signature(
                &tampered.signer_key,
                &tampered.signed_message(),
                &tampered.signature
            )
            .unwrap()
        );
        // The one-time key opens the bundle back to the same rows.
        let one_time = parse_key(&check.import_key).unwrap();
        let plain = decrypt(&one_time, &envelope.ciphertext).unwrap();
        let back: Bundle = serde_json::from_str(&plain).unwrap();
        assert_eq!(back.server_id, "srv_1");
        assert_eq!(back.tables, tables);
        // The wrong one-time key does not.
        let wrong = oxploy_auth::generate_key();
        let wrong_key = parse_key(&wrong).unwrap();
        assert!(decrypt(&wrong_key, &envelope.ciphertext).is_err());
    }
}
