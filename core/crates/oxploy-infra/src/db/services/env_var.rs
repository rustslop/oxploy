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

use std::collections::HashSet;

use crate::db::entities::env_var;
use oxploy_domain::env::{
    EnvFormatError, EnvTextVar, format_env_text, parse_env_text, parse_stored_env,
};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder, Set};

/// `resource_type` of an application.
pub const APPLICATION: &str = "application";

/// `resource_type` of a compose.
pub const COMPOSE: &str = "compose";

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
        records.push(EnvVarRecord {
            id: None,
            is_build_time: true,
            is_runtime: true,
            is_multiline: false,
            is_literal: false,
            sort_order: i32::MAX,
            key: name,
            value: reveal(key, &sealed)?,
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
