//! The instance variables a deploy puts in place of `[[NAME]]` (P15.S06,
//! ENV-011).
//!
//! An instance variable is a name and a value that belong to no team: an
//! application and a compose of any of them write `[[NAME]]` where the value
//! is to go. Only an admin of the instance stores them
//! (`oxploy-api`, `/settings/instance-variables`).
//!
//! A deploy puts the values in before it reads any other reference, so a
//! value can take part in one, and before anything is built, written or
//! started. A name that is not an instance variable, and one whose value is
//! empty, stop the deploy there: nothing is ever deployed with an empty value
//! in place of a reference.
//!
//! A value is data, not a template. The environment of an application goes
//! through [`oxploy_domain::env::EnvResolver`] afterwards and a compose file
//! through Docker Compose, and both read a `$`: there a `$` of an instance
//! variable is written `$$`, which each gives back as `$`.
//!
//! The value of a variable marked secret is kept out of the log from its first
//! byte, from the moment the deploy reads it (P15.S03). A rollback snapshot
//! records the reference, never the value.

use std::collections::{HashMap, HashSet};

use oxploy_domain::DomainError;
use oxploy_domain::env;
use oxploy_infra::db::services::instance_variable;
use sea_orm::{DatabaseConnection, DbErr};
use tracing::instrument;

use crate::{JobError, JobResult};

/// A reference that cannot be put in, and so stops the deploy.
fn failed(error: &DomainError) -> JobError {
    JobError::DeployFailed(format!("{error}. Nothing was deployed"))
}

/// The instance variables that `texts` refer to as `[[NAME]]`, by name.
///
/// Text that refers to none asks the database for nothing. Only the variables
/// referred to are opened, so one that no deploy refers to cannot stop a
/// deploy, whatever became of its value.
///
/// # Errors
///
/// [`JobError::DeployFailed`] when a referred value cannot be opened, and
/// [`JobError::Database`] when the table cannot be read.
#[instrument(skip_all, fields(texts = texts.len()))]
pub async fn referenced(
    db: &DatabaseConnection,
    texts: &[&str],
) -> JobResult<HashMap<String, String>> {
    let names: HashSet<String> =
        texts.iter().flat_map(|text| env::instance_references_in(text)).collect();
    if names.is_empty() {
        return Ok(HashMap::new());
    }
    let names: Vec<String> = names.into_iter().collect();
    let key = crate::secrets::data_key();
    let records = instance_variable::by_names(db, key.as_deref(), &names).await.map_err(
        |error| match error {
            DbErr::Custom(reason) => JobError::DeployFailed(format!(
                "an instance variable this deployment refers to cannot be opened: {reason}. \
                 Nothing was deployed"
            )),
            other => JobError::Database(other),
        },
    )?;
    // A secret of the instance is a credential: it stays out of the log from
    // its first byte (P15.S03).
    crate::redact::lock_all(
        records.iter().filter(|record| record.is_secret).map(|record| record.value.as_str()),
    );
    Ok(records.into_iter().map(|record| (record.name, record.value)).collect())
}

/// `text` with every `[[NAME]]` replaced by the value of that instance
/// variable.
///
/// # Errors
///
/// [`JobError::DeployFailed`] for a name that is not an instance variable and
/// for one whose value is empty.
pub fn interpolate(text: &str, variables: &HashMap<String, String>) -> JobResult<String> {
    env::interpolate_instance(text, variables).map_err(|error| failed(&error))
}

/// The values with every `$` written `$$`, for a text that something
/// interpolates after this.
///
/// [`EnvResolver`] does for the environment of an application and Docker
/// Compose for a compose file. Each gives the `$$` back as `$`, so a `$` of
/// an instance variable is data there and no reference.
///
/// [`EnvResolver`]: oxploy_domain::env::EnvResolver
#[must_use]
pub fn values_for_a_reader(variables: &HashMap<String, String>) -> HashMap<String, String> {
    variables.iter().map(|(name, value)| (name.clone(), value.replace('$', "$$"))).collect()
}

/// A compose file with every `[[NAME]]` in place of the value of that
/// instance variable, and every other character as it was written.
///
/// # Errors
///
/// [`JobError::DeployFailed`] for a name that is not an instance variable and
/// for one whose value is empty.
pub fn in_compose_file(text: &str, variables: &HashMap<String, String>) -> JobResult<String> {
    interpolate(text, &values_for_a_reader(variables))
}

/// The `.env` text of a compose with every `[[NAME]]` in a value replaced by
/// the value of that instance variable.
///
/// A value in single quotes is left as it is, with one exception: a value the
/// stored text seals comes back in single quotes, which is no choice of the
/// user, so a reference in it is put in. Every other line stays as it was
/// written, and a value that changed is written again as `map_env_values`
/// writes it.
///
/// # Errors
///
/// [`JobError::DeployFailed`] for a name that is not an instance variable and
/// for one whose value is empty, and [`JobError::Other`] for text that is not
/// `.env` text.
pub fn in_env_text(
    text: &str,
    sealed: &[String],
    variables: &HashMap<String, String>,
) -> JobResult<String> {
    env::map_env_values(text, |var| {
        Ok(if var.is_literal && !sealed.contains(&var.key) {
            var.value.clone()
        } else {
            interpolate(&var.value, variables)?
        })
    })
    .map_err(|error| match error {
        JobError::DeployFailed(_) => error,
        other => JobError::Other(format!("the environment of the compose cannot be read: {other}")),
    })
}

/// An environment that was resolved before it was recorded, as a rollback
/// snapshot's was, with every `[[NAME]]` in its values put in again.
///
/// The snapshot keeps the reference and never the value.
///
/// # Errors
///
/// [`JobError::DeployFailed`] for a reference that cannot be put in, and
/// [`JobError::Database`] when the instance variables cannot be read.
pub async fn resolve_recorded(
    db: &DatabaseConnection,
    variables: &HashMap<String, String>,
) -> JobResult<HashMap<String, String>> {
    let texts: Vec<&str> = variables.values().map(String::as_str).collect();
    let instance = referenced(db, &texts).await?;
    if instance.is_empty() {
        return Ok(variables.clone());
    }
    variables.iter().map(|(key, value)| Ok((key.clone(), interpolate(value, &instance)?))).collect()
}
