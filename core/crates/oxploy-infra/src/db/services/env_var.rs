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
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, Set};

/// `resource_type` of an application.
pub const APPLICATION: &str = "application";

/// `resource_type` of a compose.
pub const COMPOSE: &str = "compose";

/// `resource_type` of the variables of a team. Oxploy keeps a team as a row
/// of `organization`, and a reference in a value names the scope `team`.
pub const ORGANIZATION: &str = "organization";

/// `resource_type` of the variables of a server.
pub const SERVER: &str = "server";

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
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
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
                && !servers
                    .iter()
                    .any(|server_id| on_servers.contains(&(server_id.clone(), key.to_owned())))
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
