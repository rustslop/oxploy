//! The variables of the whole instance (P15.S06, ENV-011): the
//! `instance_variable` table.
//!
//! A deploy puts the value of a variable in place of `[[NAME]]`. The table has
//! no owner and no scope: every application and every compose of every team
//! reads the same rows, and only an admin of the instance writes them
//! (`oxploy-api`, `/settings/instance-variables`).
//!
//! A value is sealed with the data key as the variables of a resource are
//! (`services::env_var`): `enc:` and the ciphertext. A secret is never stored
//! unsealed: storing one where there is no key is refused. A variable that is
//! not a secret is stored as it is where there is none.

use crate::db::entities::instance_variable;
use crate::db::services::env_var::{reveal, seal};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DbErr, EntityTrait, QueryFilter, QueryOrder,
    Set,
};

/// The prefix of a value sealed with the data key.
const ENC_PREFIX: &str = "enc:";

/// One instance variable as the API and a deploy see it: the value in the
/// clear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceVariableRecord {
    /// The record.
    pub id: String,
    /// Variable name.
    pub name: String,
    /// The value in the clear.
    pub value: String,
    /// The value is a secret.
    pub is_secret: bool,
}

/// A variable to add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceVariableInput {
    /// Variable name.
    pub name: String,
    /// The value in the clear.
    pub value: String,
    /// The value is a secret.
    pub is_secret: bool,
}

/// What a change holds: each field that is set replaces the stored one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstanceVariableChange {
    /// A new name, which no other variable may have.
    pub name: Option<String>,
    /// A new value.
    pub value: Option<String>,
    /// Whether the value is a secret.
    pub is_secret: Option<bool>,
}

/// Every instance variable, by name.
///
/// # Errors
///
/// [`DbErr::Custom`] when a sealed value cannot be opened.
pub async fn all<C>(db: &C, key: Option<&[u8]>) -> Result<Vec<InstanceVariableRecord>, DbErr>
where
    C: ConnectionTrait,
{
    instance_variable::Entity::find()
        .order_by_asc(instance_variable::Column::Name)
        .all(db)
        .await?
        .into_iter()
        .map(|row| record(row, key))
        .collect()
}

/// The instance variable that has `name`, if one does.
///
/// # Errors
///
/// [`DbErr::Custom`] when its sealed value cannot be opened.
pub async fn named<C>(
    db: &C,
    key: Option<&[u8]>,
    name: &str,
) -> Result<Option<InstanceVariableRecord>, DbErr>
where
    C: ConnectionTrait,
{
    let row = instance_variable::Entity::find()
        .filter(instance_variable::Column::Name.eq(name))
        .one(db)
        .await?;
    row.map(|row| record(row, key)).transpose()
}

/// The instance variables that have one of `names`, which a deploy refers to.
/// No name asks for nothing, and so opens no row: a variable that no
/// deployment refers to cannot stop one.
///
/// # Errors
///
/// [`DbErr::Custom`] when a sealed value cannot be opened.
pub async fn by_names<C>(
    db: &C,
    key: Option<&[u8]>,
    names: &[String],
) -> Result<Vec<InstanceVariableRecord>, DbErr>
where
    C: ConnectionTrait,
{
    if names.is_empty() {
        return Ok(Vec::new());
    }
    instance_variable::Entity::find()
        .filter(instance_variable::Column::Name.is_in(names.iter().cloned()))
        .all(db)
        .await?
        .into_iter()
        .map(|row| record(row, key))
        .collect()
}

/// The instance variable `id`, if there is one.
///
/// # Errors
///
/// [`DbErr::Custom`] when its sealed value cannot be opened.
pub async fn by_id<C>(
    db: &C,
    key: Option<&[u8]>,
    id: &str,
) -> Result<Option<InstanceVariableRecord>, DbErr>
where
    C: ConnectionTrait,
{
    instance_variable::Entity::find_by_id(id.to_owned())
        .one(db)
        .await?
        .map(|row| record(row, key))
        .transpose()
}

/// A row in the clear.
fn record(
    row: instance_variable::Model,
    key: Option<&[u8]>,
) -> Result<InstanceVariableRecord, DbErr> {
    Ok(InstanceVariableRecord {
        id: row.id,
        name: row.name,
        value: reveal(key, &row.value)?,
        is_secret: row.is_secret,
    })
}

/// A value as it is stored: sealed where there is a key, and refused where a
/// secret would be stored without one.
fn stored(key: Option<&[u8]>, value: &str, is_secret: bool) -> Result<String, DbErr> {
    if is_secret && key.is_none() {
        return Err(DbErr::Custom(
            "the value is a secret and OXPLOY_DATA_KEY is not set, so it cannot be stored sealed"
                .to_owned(),
        ));
    }
    seal(key, value)
}

/// Add a variable.
///
/// # Errors
///
/// [`DbErr::Custom`] when a secret is stored and there is no key, or when the
/// key cannot seal the value; the error of the database for a name another
/// variable has.
pub async fn add<C>(
    db: &C,
    key: Option<&[u8]>,
    input: &InstanceVariableInput,
) -> Result<InstanceVariableRecord, DbErr>
where
    C: ConnectionTrait,
{
    let value = stored(key, &input.value, input.is_secret)?;
    let id = super::core::generate_id();
    let now = chrono::Utc::now().naive_utc();
    instance_variable::Entity::insert(instance_variable::ActiveModel {
        id: Set(id.clone()),
        name: Set(input.name.clone()),
        value: Set(value),
        is_secret: Set(input.is_secret),
        created_at: Set(now),
        updated_at: Set(now),
    })
    .exec(db)
    .await?;
    Ok(InstanceVariableRecord {
        id,
        name: input.name.clone(),
        value: input.value.clone(),
        is_secret: input.is_secret,
    })
}

/// Change a variable: each field that `change` holds replaces the stored one.
/// A value that stays is sealed where its variable becomes a secret and it
/// was stored as it was.
///
/// # Errors
///
/// [`DbErr::Custom`] when a secret is stored and there is no key, or when the
/// key cannot seal or open a value; [`DbErr::RecordNotFound`] when there is no
/// such variable, and the error of the database for a name another variable
/// has.
pub async fn change<C>(
    db: &C,
    key: Option<&[u8]>,
    id: &str,
    change: &InstanceVariableChange,
) -> Result<InstanceVariableRecord, DbErr>
where
    C: ConnectionTrait,
{
    let row = instance_variable::Entity::find_by_id(id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound("instance variable not found".to_owned()))?;
    let name = change.name.clone().unwrap_or_else(|| row.name.clone());
    let is_secret = change.is_secret.unwrap_or(row.is_secret);
    let value = match &change.value {
        Some(value) => stored(key, value, is_secret)?,
        // A value that stays is sealed where its variable becomes a secret.
        None if is_secret && !row.value.starts_with(ENC_PREFIX) => stored(key, &row.value, true)?,
        None => row.value.clone(),
    };
    let mut active: instance_variable::ActiveModel = row.into();
    active.name = Set(name);
    active.value = Set(value);
    active.is_secret = Set(is_secret);
    active.updated_at = Set(chrono::Utc::now().naive_utc());
    record(active.update(db).await?, key)
}

/// Remove a variable. Returns whether there was one.
///
/// # Errors
///
/// [`DbErr`] when the row cannot be deleted.
pub async fn remove<C>(db: &C, id: &str) -> Result<bool, DbErr>
where
    C: ConnectionTrait,
{
    instance_variable::Entity::delete_by_id(id.to_owned())
        .exec(db)
        .await
        .map(|result| result.rows_affected > 0)
}
