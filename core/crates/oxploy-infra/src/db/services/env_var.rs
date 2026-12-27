//! Per-variable environment records (P15.S02): the `env_var` table.
//!
//! A resource's variables are its rows here, in the order of `sort_order`, over
//! the lines of the `env` blob it had before: a row replaces the line of its
//! key and gives the flags; a line with no row is still a variable, with every
//! flag as it was before this table (built with and run with the container).
//! A write through this module stores the rows, and the caller writes the blob
//! back from [`export_text`], so that the two agree.
//!
//! Values are sealed with the data key as `oxploy_api::crypto` seals them:
//! `enc:` and the ciphertext. With no key the value is stored as it is.
//!
//! The variables of a team and of a server are rows of the same table, with no
//! blob behind them (P15.S01, ENV-004). A deploy merges them under the
//! variables of the project, of the environment and of the application. A
//! change to one of them marks every application that receives a key it
//! changed for a redeploy, and never redeploys anything itself: the deploy
//! that then succeeds clears the mark.

use std::collections::{HashMap, HashSet};

use crate::db::entities::{application, application_server, env_var, environment, project};
use oxploy_domain::env::{
    EnvFormatError, EnvTextVar, format_env_text, parse_env_text, parse_stored_env,
};
use oxploy_domain::permissions::SECRET_MASK;
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, Set};
use utoipa::ToSchema;

/// `resource_type` of an application.
pub const APPLICATION: &str = "application";

/// `resource_type` of a compose.
pub const COMPOSE: &str = "compose";

/// `resource_type` of the variables of a team. Oxploy keeps a team as a row
/// of `organization`, and a reference in a value names the scope `team`.
pub const ORGANIZATION: &str = "organization";

/// `resource_type` of the variables of a server.
pub const SERVER: &str = "server";

/// `resource_type` of a project group (P22.S05): several services of one
/// repository sharing variables, read under each member application.
pub const PROJECT_GROUP: &str = "project_group";

/// The prefix of a value sealed with the data key.
const ENC_PREFIX: &str = "enc:";

/// One variable as the API and a deploy see it: the value in the clear, and
/// its flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvVarRecord {
    /// `None` for a line of the blob that has no row yet.
    pub id: Option<String>,
    /// Variable name.
    pub key: String,
    /// The value in the clear.
    pub value: String,
    /// The build of the application gets the variable.
    pub is_build_time: bool,
    /// The container of the application gets the variable.
    pub is_runtime: bool,
    /// The value has a line break.
    pub is_multiline: bool,
    /// A deploy leaves the value as it is: no reference in it is resolved.
    pub is_literal: bool,
    /// Where the variable stands in the list.
    pub sort_order: i32,
}

/// A variable to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvVarInput {
    /// The record the variable continues, which keeps its ID; `None` makes a
    /// new record.
    pub id: Option<String>,
    /// Variable name.
    pub key: String,
    /// The value in the clear.
    pub value: String,
    /// The build of the application gets the variable.
    pub is_build_time: bool,
    /// The container of the application gets the variable.
    pub is_runtime: bool,
    /// A deploy leaves the value as it is.
    pub is_literal: bool,
}

/// The rows of one scope: a resource, and its production or preview variables.
fn scope(
    resource_type: &str,
    resource_id: &str,
    preview: bool,
) -> sea_orm::Select<env_var::Entity> {
    env_var::Entity::find()
        .filter(env_var::Column::ResourceType.eq(resource_type))
        .filter(env_var::Column::ResourceId.eq(resource_id))
        .filter(env_var::Column::IsPreview.eq(preview))
}

/// Seal a value for the table: `enc:` and the ciphertext, or the value as it
/// is when the panel has no key.
///
/// # Errors
///
/// [`DbErr::Custom`] when the key cannot seal the value.
pub fn seal(key: Option<&[u8]>, value: &str) -> Result<String, DbErr> {
    let Some(key) = key else {
        return Ok(value.to_owned());
    };
    oxploy_auth::encrypt(key, value)
        .map(|ciphertext| format!("{ENC_PREFIX}{ciphertext}"))
        .map_err(|e| DbErr::Custom(format!("cannot seal an environment value: {e}")))
}

/// A sealed value in the clear. A value with no `enc:` prefix is returned as
/// it is.
///
/// A sealed value is never returned sealed: handed on as a value, the
/// ciphertext would give a container a password that is not its own.
///
/// # Errors
///
/// [`DbErr::Custom`] when there is no key to open the value, or when the key
/// cannot.
pub fn reveal(key: Option<&[u8]>, sealed: &str) -> Result<String, DbErr> {
    let Some(ciphertext) = sealed.strip_prefix(ENC_PREFIX) else {
        return Ok(sealed.to_owned());
    };
    let Some(key) = key else {
        return Err(DbErr::Custom(
            "a stored environment value is sealed and OXPLOY_DATA_KEY is not set".to_owned(),
        ));
    };
    oxploy_auth::decrypt(key, ciphertext)
        .map_err(|e| DbErr::Custom(format!("cannot open a stored environment value: {e}")))
}

/// The rows of one scope, in the order of the list.
async fn rows<C>(
    db: &C,
    resource_type: &str,
    resource_id: &str,
    preview: bool,
) -> Result<Vec<env_var::Model>, DbErr>
where
    C: ConnectionTrait,
{
    scope(resource_type, resource_id, preview)
        .order_by_asc(env_var::Column::SortOrder)
        .order_by_asc(env_var::Column::Key)
        .all(db)
        .await
}

/// The variables a resource has in one scope: its rows, then the lines of its
/// `env` blob that have no row.
///
/// # Errors
///
/// [`DbErr::Custom`] when a sealed value cannot be opened.
pub async fn variables<C>(
    db: &C,
    key: Option<&[u8]>,
    resource_type: &str,
    resource_id: &str,
    preview: bool,
    blob: Option<&str>,
) -> Result<Vec<EnvVarRecord>, DbErr>
where
    C: ConnectionTrait,
{
    let mut records = Vec::new();
    for row in rows(db, resource_type, resource_id, preview).await? {
        records.push(EnvVarRecord {
            id: Some(row.id),
            key: row.key,
            value: reveal(key, &row.value)?,
            is_build_time: row.is_build_time,
            is_runtime: row.is_runtime,
            is_multiline: row.is_multiline,
            is_literal: row.is_literal,
            sort_order: row.sort_order,
        });
    }
    let stored: HashSet<String> = records.iter().map(|record| record.key.clone()).collect();
    let blob = blob.unwrap_or_default();
    for (name, sealed) in parse_stored_env(blob) {
        if stored.contains(name.as_str()) {
            continue;
        }
        // A sealed line is the value itself, or the text that encoded it in a
        // blob written before P15.S08. An unsealed line is already parsed.
        let value = if sealed.starts_with(ENC_PREFIX) {
            oxploy_domain::env::sealed_env_value(&reveal(key, &sealed)?)
        } else {
            sealed
        };
        records.push(EnvVarRecord {
            id: None,
            is_build_time: true,
            is_runtime: true,
            is_multiline: false,
            is_literal: false,
            sort_order: i32::MAX,
            key: name,
            value,
        });
    }
    Ok(records)
}

/// Store `inputs` as the whole set of a scope's rows, in this order, and
/// return what is stored. A row the scope had that is not in `inputs` is
/// deleted; an input that continues a record keeps its ID.
///
/// # Errors
///
/// [`DbErr`] when a row cannot be deleted, written or sealed.
pub async fn replace_all<C>(
    db: &C,
    key: Option<&[u8]>,
    resource_type: &str,
    resource_id: &str,
    preview: bool,
    inputs: &[EnvVarInput],
) -> Result<Vec<EnvVarRecord>, DbErr>
where
    C: ConnectionTrait,
{
    env_var::Entity::delete_many()
        .filter(env_var::Column::ResourceType.eq(resource_type))
        .filter(env_var::Column::ResourceId.eq(resource_id))
        .filter(env_var::Column::IsPreview.eq(preview))
        .exec(db)
        .await?;
    let now = chrono::Utc::now().naive_utc();
    let mut models = Vec::with_capacity(inputs.len());
    let mut records = Vec::with_capacity(inputs.len());
    for (position, input) in inputs.iter().enumerate() {
        let sort_order = <i32 as TryFrom<usize>>::try_from(position).unwrap_or(i32::MAX);
        let is_multiline = input.value.contains('\n');
        let id = input.id.clone().unwrap_or_else(super::core::generate_id);
        models.push(env_var::ActiveModel {
            id: Set(id.clone()),
            resource_type: Set(resource_type.to_owned()),
            resource_id: Set(resource_id.to_owned()),
            key: Set(input.key.clone()),
            value: Set(seal(key, &input.value)?),
            is_build_time: Set(input.is_build_time),
            is_runtime: Set(input.is_runtime),
            is_multiline: Set(is_multiline),
            is_literal: Set(input.is_literal),
            is_preview: Set(preview),
            sort_order: Set(sort_order),
            created_at: Set(now),
            updated_at: Set(now),
        });
        records.push(EnvVarRecord {
            id: Some(id),
            key: input.key.clone(),
            value: input.value.clone(),
            is_build_time: input.is_build_time,
            is_runtime: input.is_runtime,
            is_multiline,
            is_literal: input.is_literal,
            sort_order,
        });
    }
    if !models.is_empty() {
        env_var::Entity::insert_many(models).exec(db).await?;
    }
    Ok(records)
}

/// The sealed `.env` text of a list of variables (P15.S03, P15.S08): every
/// value as `KEY=enc:...`, sealing the value itself (see
/// [`oxploy_domain::env::sealable_env_value`]) so a reveal reads it back whole.
///
/// With no key there is nothing to seal with, and the text is [`export_text`]
/// as it was before the blob was sealed.
///
/// The records hold values in the clear — a record read from a sealed row or
/// blob was revealed by [`variables`] — so sealing them encrypts each value
/// once, never a ciphertext again.
///
/// # Errors
///
/// [`DbErr::Custom`] when the key cannot seal a value.
pub fn sealed_export_text(key: Option<&[u8]>, records: &[EnvVarRecord]) -> Result<String, DbErr> {
    let Some(key) = key else {
        return Ok(export_text(records));
    };
    let mut lines = Vec::with_capacity(records.len());
    for record in records {
        let value = oxploy_domain::env::sealable_env_value(&record.value);
        lines.push(format!("{}={}", record.key, seal(Some(key), &value)?));
    }
    Ok(lines.join("\n"))
}

/// Seal a plaintext `.env` text (P15.S03, P15.S08): every variable of the text
/// as `KEY=enc:...`, as [`sealed_export_text`] writes a list.
///
/// The text is fresh plaintext — a request's normalized environment, a
/// template's envs, an adopted container's environment — parsed with
/// [`parse_stored_env`], so a quoted or multi-line value is sealed as the
/// value it encodes. With no key the text is returned as it is.
///
/// # Errors
///
/// [`DbErr::Custom`] when the key cannot seal a value.
pub fn seal_env_text(key: Option<&[u8]>, text: &str) -> Result<String, DbErr> {
    let Some(key) = key else {
        return Ok(text.to_owned());
    };
    let mut lines = Vec::new();
    for (name, value) in parse_stored_env(text) {
        let value = oxploy_domain::env::sealable_env_value(&value);
        lines.push(format!("{name}={}", seal(Some(key), &value)?));
    }
    Ok(lines.join("\n"))
}

/// A stored env blob with its sealed values in the clear (P15.S03, P15.S08):
/// every `KEY=enc:...` line opened, every other line as it was written, so a
/// legacy plaintext blob is returned unchanged.
///
/// # Errors
///
/// [`DbErr::Custom`] when a sealed value cannot be opened, or there is no key
/// to open it with.
pub fn reveal_env_text(key: Option<&[u8]>, text: &str) -> Result<String, DbErr> {
    let mut revealed = Vec::new();
    for line in text.lines() {
        let Some((name, value)) =
            line.split_once('=').filter(|(_, value)| value.starts_with(ENC_PREFIX))
        else {
            revealed.push(line.to_owned());
            continue;
        };
        let plain = oxploy_domain::env::sealed_env_value(&reveal(key, value)?);
        // Written as `.env` text writes a value, so a value a parser would
        // read differently — quoted, spaced, or over lines — comes back whole.
        revealed.push(oxploy_domain::env::format_env_line(name, &plain, false));
    }
    Ok(revealed.join("\n"))
}

/// Seal a database's extra environment text (P15.S03).
///
/// Every line's value becomes `enc:...`, the value as
/// [`extra_env_pairs`](crate::databases::extra_env_pairs) reads it — trimmed,
/// with no quoting read into it — so opening each value with [`reveal`] gives
/// the pair back whole. A line with no `=` is kept as it is, as the deploy
/// ignores it. With no key the text is returned as it is.
///
/// # Errors
///
/// [`DbErr::Custom`] when the key cannot seal a value.
pub fn seal_extra_env_text(key: Option<&[u8]>, text: &str) -> Result<String, DbErr> {
    let Some(key) = key else {
        return Ok(text.to_owned());
    };
    let mut lines = Vec::new();
    for line in text.lines() {
        match line.split_once('=') {
            Some((name, value)) => {
                lines.push(format!("{}={}", name.trim(), seal(Some(key), value.trim())?));
            }
            None => lines.push(line.to_owned()),
        }
    }
    Ok(lines.join("\n"))
}

/// The `.env` text of a list of variables.
#[must_use]
pub fn export_text(records: &[EnvVarRecord]) -> String {
    let vars: Vec<EnvTextVar> = records
        .iter()
        .map(|record| EnvTextVar {
            key: record.key.clone(),
            value: record.value.clone(),
            is_literal: record.is_literal,
        })
        .collect();
    format_env_text(&vars)
}

/// Gives a variable that is sent back as the mask it was shown as its stored
/// value again.
pub fn keep_masked(inputs: &mut [EnvVarInput], current: &[EnvVarRecord]) {
    for input in inputs.iter_mut().filter(|input| input.value == SECRET_MASK) {
        let stored = current
            .iter()
            .find(|record| input.id.is_some() && record.id == input.id)
            .or_else(|| current.iter().find(|record| record.key == input.key));
        if let Some(record) = stored {
            input.value.clone_from(&record.value);
        }
    }
}

/// [`keep_masked`] for an extra environment text that is stored line by line:
/// `sealed` is `sent` as it is about to be stored.
#[must_use]
pub fn keep_masked_lines(sealed: &str, sent: &str, stored: Option<&str>) -> String {
    let stored_line = |name: &str| {
        stored?
            .lines()
            .find(|line| line.split_once('=').is_some_and(|(other, _)| other.trim() == name.trim()))
    };
    sent.lines()
        .zip(sealed.lines())
        .map(|(sent, sealed)| match sent.split_once('=') {
            Some((name, value)) if value.trim() == SECRET_MASK => {
                stored_line(name).unwrap_or(sealed)
            }
            _ => sealed,
        })
        .collect::<Vec<_>>()
        .join(
            "
",
        )
}

/// The variables to store for a pasted `.env` text, which stands for the
/// whole set, in the order of the text.
///
/// A key that has a record keeps the flags the text cannot carry (built with
/// and given to the container, literal); a new key gets both of the first two,
/// and is literal where the text holds it in single quotes. A key the text
/// names twice keeps its last value.
///
/// # Errors
///
/// [`EnvFormatError`] for text that [`parse_env_text`] refuses.
pub fn import_inputs(
    text: &str,
    current: &[EnvVarRecord],
) -> Result<Vec<EnvVarInput>, EnvFormatError> {
    let vars = parse_env_text(text)?;
    let mut inputs: Vec<EnvVarInput> = Vec::with_capacity(vars.len());
    for var in vars {
        let existing = current.iter().find(|record| record.key == var.key);
        let (is_build_time, is_runtime) =
            existing.map_or((true, true), |record| (record.is_build_time, record.is_runtime));
        let is_literal = existing.map_or(var.is_literal, |record| record.is_literal);
        let input = EnvVarInput {
            id: existing.and_then(|record| record.id.clone()),
            key: var.key,
            value: var.value,
            is_build_time,
            is_runtime,
            is_literal,
        };
        match inputs.iter().position(|other| other.key == input.key) {
            Some(at) => inputs[at] = input,
            None => inputs.push(input),
        }
    }
    keep_masked(&mut inputs, current);
    Ok(inputs)
}

// ---------------------------------------------------------------------------
// Shared variables (P15.S01, ENV-004)
// ---------------------------------------------------------------------------

/// A scope whose variables reach the applications of a team or of a server.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SharedScope {
    /// Every application of a project of the team.
    Team,
    /// Every application that deploys on the server, as its primary server or
    /// as one of its others.
    Server,
}

impl SharedScope {
    /// The `resource_type` of its rows.
    #[must_use]
    pub const fn kind(self) -> &'static str {
        match self {
            Self::Team => ORGANIZATION,
            Self::Server => SERVER,
        }
    }
}

/// An application that takes a variable of a shared scope.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, ToSchema)]
pub struct AffectedApplication {
    /// The application.
    pub application_id: String,
    /// Its name.
    pub name: String,
    /// Its environment.
    pub environment_id: String,
    /// The project of its environment.
    pub project_id: String,
    /// A change waits for its next deploy.
    pub needs_redeploy: bool,
}

/// The keys whose variable differs between the two lists. A key that is in
/// one list alone differs, and so does one whose value or flags changed; where
/// it stands in the list does not count.
#[must_use]
pub fn changed_keys(before: &[EnvVarRecord], after: &[EnvVarInput]) -> Vec<String> {
    type Shape = (String, String, bool, bool, bool);
    let shapes = |list: Vec<Shape>| list.into_iter().collect::<HashSet<Shape>>();
    let old = shapes(
        before
            .iter()
            .map(|record| {
                (
                    record.key.clone(),
                    record.value.clone(),
                    record.is_build_time,
                    record.is_runtime,
                    record.is_literal,
                )
            })
            .collect(),
    );
    let new = shapes(
        after
            .iter()
            .map(|input| {
                (
                    input.key.clone(),
                    input.value.clone(),
                    input.is_build_time,
                    input.is_runtime,
                    input.is_literal,
                )
            })
            .collect(),
    );
    let mut keys = old.symmetric_difference(&new).map(|(key, ..)| key.clone()).collect::<Vec<_>>();
    keys.sort();
    keys.dedup();
    keys
}

/// The applications a shared scope can reach: those of the projects of the
/// team, or those that deploy on the server.
async fn reachable<C>(
    db: &C,
    scope: SharedScope,
    owner_id: &str,
) -> Result<Vec<application::Model>, DbErr>
where
    C: ConnectionTrait,
{
    let mut rows = match scope {
        SharedScope::Team => {
            let projects = project::Entity::find()
                .filter(project::Column::OrganizationId.eq(owner_id))
                .all(db)
                .await?;
            let project_ids: Vec<String> = projects.into_iter().map(|row| row.project_id).collect();
            if project_ids.is_empty() {
                Vec::new()
            } else {
                let environments = environment::Entity::find()
                    .filter(environment::Column::ProjectId.is_in(project_ids))
                    .all(db)
                    .await?;
                let environment_ids: Vec<String> =
                    environments.into_iter().map(|row| row.environment_id).collect();
                if environment_ids.is_empty() {
                    Vec::new()
                } else {
                    application::Entity::find()
                        .filter(application::Column::EnvironmentId.is_in(environment_ids))
                        .all(db)
                        .await?
                }
            }
        }
        SharedScope::Server => {
            let attached = application_server::Entity::find()
                .filter(application_server::Column::ServerId.eq(owner_id))
                .all(db)
                .await?;
            let attached_ids: Vec<String> =
                attached.into_iter().map(|row| row.application_id).collect();
            let mut rows = application::Entity::find()
                .filter(application::Column::ServerId.eq(owner_id))
                .all(db)
                .await?;
            if !attached_ids.is_empty() {
                rows.extend(
                    application::Entity::find()
                        .filter(application::Column::ApplicationId.is_in(attached_ids))
                        .all(db)
                        .await?,
                );
            }
            rows
        }
    };
    rows.sort_by(|one, other| one.application_id.cmp(&other.application_id));
    rows.dedup_by(|one, other| one.application_id == other.application_id);
    Ok(rows)
}

/// The keys of the rows of one resource type over a list of owners.
async fn row_keys<C>(
    db: &C,
    resource_type: &str,
    owner_ids: &[String],
) -> Result<HashSet<(String, String)>, DbErr>
where
    C: ConnectionTrait,
{
    if owner_ids.is_empty() {
        return Ok(HashSet::new());
    }
    let rows = env_var::Entity::find()
        .filter(env_var::Column::ResourceType.eq(resource_type))
        .filter(env_var::Column::ResourceId.is_in(owner_ids.iter().cloned()))
        .filter(env_var::Column::IsPreview.eq(false))
        .all(db)
        .await?;
    Ok(rows.into_iter().map(|row| (row.resource_id, row.key)).collect())
}

/// The applications that take one of `keys` from the shared scope.
///
/// They are in its reach, and no scope above it gives them that name. A
/// variable of the application, of its environment or of its project hides a
/// shared one, and for a team a variable of a server of the application
/// hides it too.
///
/// # Errors
///
/// [`DbErr`] when a row cannot be read.
pub async fn affected<C>(
    db: &C,
    scope: SharedScope,
    owner_id: &str,
    keys: &[String],
) -> Result<Vec<AffectedApplication>, DbErr>
where
    C: ConnectionTrait,
{
    let applications = reachable(db, scope, owner_id).await?;
    let keys: HashSet<&str> = keys.iter().map(String::as_str).collect();
    if applications.is_empty() || keys.is_empty() {
        return Ok(Vec::new());
    }

    let application_ids: Vec<String> =
        applications.iter().map(|row| row.application_id.clone()).collect();
    let environment_ids: Vec<String> = applications
        .iter()
        .map(|row| row.environment_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let environments = environment::Entity::find()
        .filter(environment::Column::EnvironmentId.is_in(environment_ids))
        .all(db)
        .await?;
    let project_ids: Vec<String> = environments
        .iter()
        .map(|row| row.project_id.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let projects = project::Entity::find()
        .filter(project::Column::ProjectId.is_in(project_ids))
        .all(db)
        .await?;

    let own = row_keys(db, APPLICATION, &application_ids).await?;
    let mut servers_of: HashMap<String, Vec<String>> = HashMap::new();
    for app in &applications {
        if let Some(server_id) = &app.server_id {
            servers_of.entry(app.application_id.clone()).or_default().push(server_id.clone());
        }
    }
    for row in application_server::Entity::find()
        .filter(application_server::Column::ApplicationId.is_in(application_ids))
        .all(db)
        .await?
    {
        servers_of.entry(row.application_id).or_default().push(row.server_id);
    }
    let server_ids: Vec<String> =
        servers_of.values().flatten().cloned().collect::<HashSet<_>>().into_iter().collect();
    let on_servers = row_keys(db, SERVER, &server_ids).await?;

    let environment_of: HashMap<&str, &environment::Model> =
        environments.iter().map(|row| (row.environment_id.as_str(), row)).collect();
    let project_of: HashMap<&str, &project::Model> =
        projects.iter().map(|row| (row.project_id.as_str(), row)).collect();
    let names =
        |blob: &str| parse_stored_env(blob).into_iter().map(|(name, _)| name).collect::<Vec<_>>();

    let mut affected = Vec::new();
    for app in &applications {
        let Some(environment) = environment_of.get(app.environment_id.as_str()) else {
            continue;
        };
        let servers = servers_of.get(&app.application_id).map_or(&[] as &[String], Vec::as_slice);
        let takes = keys.iter().any(|key| {
            let key = *key;
            !own.contains(&(app.application_id.clone(), key.to_owned()))
                && !names(app.env.as_deref().unwrap_or_default()).iter().any(|name| name == key)
                && !names(&environment.env).iter().any(|name| name == key)
                && !project_of
                    .get(environment.project_id.as_str())
                    .is_some_and(|project| names(&project.env).iter().any(|name| name == key))
                // A variable of a server hides a team's, never the server
                // scope's own: the changed row is the one on this server.
                && (scope == SharedScope::Server
                    || !servers
                        .iter()
                        .any(|server_id| on_servers.contains(&(server_id.clone(), key.to_owned()))))
        });
        if takes {
            affected.push(AffectedApplication {
                application_id: app.application_id.clone(),
                name: app.name.clone(),
                environment_id: app.environment_id.clone(),
                project_id: environment.project_id.clone(),
                needs_redeploy: app.needs_redeploy,
            });
        }
    }
    Ok(affected)
}

/// Mark every application of `application_ids` for a redeploy: a shared
/// variable it takes changed. Nothing is deployed here.
///
/// # Errors
///
/// [`DbErr`] when a row cannot be written.
pub async fn mark_for_redeploy<C>(db: &C, application_ids: &[String]) -> Result<u64, DbErr>
where
    C: ConnectionTrait,
{
    if application_ids.is_empty() {
        return Ok(0);
    }
    application::Entity::update_many()
        .col_expr(application::Column::NeedsRedeploy, sea_orm::sea_query::Expr::value(true))
        .filter(application::Column::ApplicationId.is_in(application_ids.iter().cloned()))
        .exec(db)
        .await
        .map(|result| result.rows_affected)
}

/// Clear the mark of an application: a deploy of it succeeded, and what runs
/// now has the variables it resolved.
///
/// # Errors
///
/// [`DbErr`] when the row cannot be written.
pub async fn clear_redeploy_mark<C>(db: &C, application_id: &str) -> Result<(), DbErr>
where
    C: ConnectionTrait,
{
    application::Entity::update_many()
        .col_expr(application::Column::NeedsRedeploy, sea_orm::sea_query::Expr::value(false))
        .filter(application::Column::ApplicationId.eq(application_id))
        .exec(db)
        .await
        .map(|_| ())
}

#[cfg(test)]
mod sealed_blob_tests {
    use super::*;

    fn key() -> Vec<u8> {
        oxploy_auth::parse_key(&oxploy_auth::generate_key()).unwrap()
    }

    fn record(key: &str, value: &str) -> EnvVarRecord {
        EnvVarRecord {
            id: None,
            key: key.to_owned(),
            value: value.to_owned(),
            is_build_time: true,
            is_runtime: true,
            is_multiline: value.contains('\n'),
            is_literal: false,
            sort_order: 0,
        }
    }

    #[test]
    fn sealed_export_holds_no_plaintext_and_reveals_back() {
        let key = key();
        let records = vec![
            record("SECRET", "s3cr3t-value"),
            record("MULTI", "one\ntwo"),
            record("Q", "\"quoted\""),
        ];
        let sealed = sealed_export_text(Some(&key), &records).unwrap();
        assert!(sealed.contains("SECRET=enc:"), "{sealed}");
        assert!(sealed.contains("MULTI=enc:"), "{sealed}");
        assert!(!sealed.contains("s3cr3t-value"), "{sealed}");
        assert!(!sealed.contains("one\ntwo"), "{sealed}");
        let revealed = reveal_env_text(Some(&key), &sealed).unwrap();
        let pairs = parse_stored_env(&revealed);
        assert_eq!(
            pairs,
            vec![
                ("SECRET".to_owned(), "s3cr3t-value".to_owned()),
                ("MULTI".to_owned(), "one\ntwo".to_owned()),
                ("Q".to_owned(), "\"quoted\"".to_owned()),
            ]
        );
    }

    #[test]
    fn seal_env_text_roundtrips_and_legacy_plaintext_passes_through() {
        let key = key();
        let sealed = seal_env_text(Some(&key), "A=1\nB=\"two words\"").unwrap();
        assert!(sealed.contains("A=enc:") && sealed.contains("B=enc:"), "{sealed}");
        assert!(!sealed.contains("two words"), "{sealed}");
        let revealed = reveal_env_text(Some(&key), &sealed).unwrap();
        assert_eq!(
            parse_stored_env(&revealed),
            vec![("A".to_owned(), "1".to_owned()), ("B".to_owned(), "two words".to_owned())]
        );
        // Legacy plaintext blob: revealed as it is, sealed as it is with no key.
        assert_eq!(reveal_env_text(Some(&key), "A=plain").unwrap(), "A=plain");
        assert_eq!(seal_env_text(None, "A=plain").unwrap(), "A=plain");
        assert_eq!(sealed_export_text(None, &[record("A", "plain")]).unwrap(), "A=plain");
    }

    #[test]
    fn extra_env_seals_raw_values_and_reveals_pairs() {
        let key = key();
        let sealed = seal_extra_env_text(Some(&key), "EXTRA=va lue\nQUOTED=\"x\"").unwrap();
        assert!(sealed.contains("EXTRA=enc:") && sealed.contains("QUOTED=enc:"), "{sealed}");
        assert!(!sealed.contains("va lue"), "{sealed}");
        let opened: Vec<(String, String)> = sealed
            .lines()
            .map(|line| {
                let (name, value) = line.split_once('=').unwrap();
                (name.to_owned(), reveal(Some(&key), value).unwrap())
            })
            .collect();
        assert_eq!(
            opened,
            vec![
                ("EXTRA".to_owned(), "va lue".to_owned()),
                ("QUOTED".to_owned(), "\"x\"".to_owned()),
            ]
        );
        // Legacy plaintext values pass through `reveal` as they are.
        assert_eq!(reveal(Some(&key), "plain").unwrap(), "plain");
    }
}

#[cfg(test)]
mod shared_scope_tests {
    use super::*;
    use crate::db::services::auth::create_user;
    use crate::db::services::core;
    use oxploy_test_support::db::create_test_db_core;
    use oxploy_test_support::skip_without_database;
    use sea_orm::{ActiveModelTrait, EntityTrait, IntoActiveModel, Set};

    fn input(key: &str, value: &str) -> EnvVarInput {
        EnvVarInput {
            id: None,
            key: key.to_owned(),
            value: value.to_owned(),
            is_build_time: true,
            is_runtime: true,
            is_literal: false,
        }
    }

    /// P15.S01: a change to a team or server variable lists the applications
    /// that take the changed key from that scope and marks them for a
    /// redeploy, without deploying anything itself.
    #[tokio::test]
    async fn env_var_affected_lists_team_and_server_apps_and_marks_redeploy() {
        if skip_without_database().await {
            return;
        }
        let db = create_test_db_core().await;
        let user = create_user(&db, "shared-scope@example.com".into(), true).await.unwrap();
        let org = core::create_organization(&db, "Shared Scope Org".into(), user.id.clone())
            .await
            .unwrap();
        let project =
            core::create_project(&db, "Shared Scope Project".into(), org.id.clone()).await.unwrap();
        let environment =
            core::create_environment(&db, "production".into(), project.project_id.clone())
                .await
                .unwrap();
        let app = core::create_application(
            &db,
            "shared-scope-app".into(),
            "shared-scope-app".into(),
            environment.environment_id.clone(),
        )
        .await
        .unwrap();
        // The application deploys on a server named only by its id here.
        let mut active = app.clone().into_active_model();
        active.server_id = Set(Some("srv-shared-scope".to_owned()));
        let app = active.update(&db).await.unwrap();

        // A server variable the application takes (no scope above it has it).
        replace_all(&db, None, SERVER, "srv-shared-scope", false, &[input("FROM_SERVER", "s")])
            .await
            .unwrap();
        let listed =
            affected(&db, SharedScope::Server, "srv-shared-scope", &["FROM_SERVER".to_owned()])
                .await
                .unwrap();
        assert_eq!(
            listed.iter().map(|row| row.application_id.as_str()).collect::<Vec<_>>(),
            [app.application_id.as_str()],
            "the server change reaches the application on that server: {listed:?}"
        );

        // The same key from the team reaches nothing: the application's
        // server gives it that key itself, and server stands over team.
        let listed =
            affected(&db, SharedScope::Team, &org.id, &["FROM_SERVER".to_owned()]).await.unwrap();
        assert!(listed.is_empty(), "the server's FROM_SERVER hides the team's: {listed:?}");

        // A team variable the application's server does not also give it.
        replace_all(&db, None, ORGANIZATION, &org.id, false, &[input("FROM_TEAM", "t")])
            .await
            .unwrap();
        let listed =
            affected(&db, SharedScope::Team, &org.id, &["FROM_TEAM".to_owned()]).await.unwrap();
        assert_eq!(
            listed.iter().map(|row| row.application_id.as_str()).collect::<Vec<_>>(),
            [app.application_id.as_str()],
            "the team change reaches the application of the team: {listed:?}"
        );

        // A key the application itself carries hides the shared one.
        replace_all(
            &db,
            None,
            APPLICATION,
            &app.application_id,
            false,
            &[input("FROM_TEAM", "own")],
        )
        .await
        .unwrap();
        let listed =
            affected(&db, SharedScope::Team, &org.id, &["FROM_TEAM".to_owned()]).await.unwrap();
        assert!(listed.is_empty(), "the application's own FROM_TEAM hides the team's: {listed:?}");

        // The mark a write leaves, and the clear after a deploy succeeds.
        mark_for_redeploy(&db, std::slice::from_ref(&app.application_id)).await.unwrap();
        let marked = application::Entity::find_by_id(app.application_id.clone())
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        assert!(marked.needs_redeploy, "a shared change marks the application");
        clear_redeploy_mark(&db, &app.application_id).await.unwrap();
        let cleared = application::Entity::find_by_id(app.application_id.clone())
            .one(&db)
            .await
            .unwrap()
            .unwrap();
        assert!(!cleared.needs_redeploy, "a successful deploy clears the mark");
    }
}
