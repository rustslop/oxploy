//! The secrets of a vault provider that a deploy reads (P15.S05, SEC-006).
//!
//! A variable refers to a secret as `${{vault.provider/name}}`: `provider` is a
//! vault provider of the organization of the application or of the compose, by
//! its id or by its name, and `name` is a secret of it as
//! `GET /vault-providers/{id}/secrets` lists it. The reference is all that is
//! stored. The value lives in the memory of the deploy that read it, and the
//! redactor keeps it out of the log from its first byte (P15.S03).
//!
//! A deploy reads every secret it needs before it builds, writes or starts
//! anything. A secret that is missing, a reference that names no provider of
//! the organization, and a manager that cannot be asked fail the deploy there,
//! so the version that runs keeps running.

use std::collections::{BTreeMap, HashMap};

use oxploy_domain::DomainError;
use oxploy_domain::env::{self, VaultReference};
use oxploy_infra::db::entities::enums::VaultProviderType;
use oxploy_infra::db::entities::{
    environment as environment_entity, project as project_entity, vault_provider,
};
use oxploy_providers::vault::{SecretManager, SecretManagerClient, VaultError};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use tracing::instrument;

use crate::{JobError, JobResult};

/// A reference to a secret that cannot be read, and so stops the deploy.
fn cannot_read(reference: &VaultReference, error: impl std::fmt::Display) -> JobError {
    JobError::DeployFailed(format!(
        "the environment refers to ${{{{vault.{}}}}}, which cannot be read: {error}. Nothing was \
         deployed",
        reference.key()
    ))
}

/// A reference that is not shaped as `${{vault.provider/name}}`, or names a
/// secret that was not read, and so stops the deploy.
fn failed(error: &DomainError) -> JobError {
    JobError::DeployFailed(format!("{error}. Nothing was deployed"))
}

/// The organization of the project an environment is in.
pub async fn organization_of_environment(
    db: &DatabaseConnection,
    environment_id: &str,
) -> JobResult<String> {
    let environment = environment_entity::Entity::find_by_id(environment_id.to_owned())
        .one(db)
        .await
        .map_err(JobError::Database)?
        .ok_or_else(|| JobError::NotFound {
            resource_type: "environment".to_owned(),
            id: environment_id.to_owned(),
        })?;
    let project = project_entity::Entity::find_by_id(environment.project_id.clone())
        .one(db)
        .await
        .map_err(JobError::Database)?
        .ok_or_else(|| JobError::NotFound {
            resource_type: "project".to_owned(),
            id: environment.project_id,
        })?;
    Ok(project.organization_id)
}

/// The values of the secrets `references` name, by [`VaultReference::key`],
/// read from the vault providers of `organization_id` alone.
///
/// # Errors
///
/// [`JobError::DeployFailed`] when a reference names no provider of the
/// organization, names one of two that share a name, or names a secret the
/// manager does not have or cannot give.
#[instrument(skip_all, fields(references = references.len()))]
pub async fn values(
    db: &DatabaseConnection,
    organization_id: &str,
    references: &[VaultReference],
) -> JobResult<HashMap<String, String>> {
    let mut values = HashMap::new();
    if references.is_empty() {
        return Ok(values);
    }
    let providers = vault_provider::Entity::find()
        .filter(vault_provider::Column::OrganizationId.eq(organization_id))
        .all(db)
        .await
        .map_err(JobError::Database)?;

    let mut wanted: BTreeMap<&str, Vec<&VaultReference>> = BTreeMap::new();
    for reference in references {
        wanted.entry(&reference.provider).or_default().push(reference);
    }
    for (name, references) in wanted {
        let first = references[0];
        let provider = provider_named(&providers, name, first)?;
        let mut names = references
            .iter()
            .map(|reference| reference.secret_name().into_owned())
            .collect::<Vec<_>>();
        names.sort();
        names.dedup();
        let fetched =
            client_of(provider)?.fetch(&names).await.map_err(|error| cannot_read(first, error))?;
        // A secret of a manager is a credential: it stays out of the log from
        // its first byte (P15.S03).
        crate::redact::lock_all(fetched.values().map(String::as_str));
        for reference in references {
            let value = fetched
                .get(reference.secret_name().as_ref())
                .cloned()
                .ok_or_else(|| cannot_read(reference, "the manager gave no value for it"))?;
            values.insert(reference.key(), value);
        }
    }
    Ok(values)
}

/// The provider a reference names among those of the organization: by its id
/// first, and then by its name, which must be one provider's alone.
fn provider_named<'a>(
    providers: &'a [vault_provider::Model],
    name: &str,
    reference: &VaultReference,
) -> JobResult<&'a vault_provider::Model> {
    if let Some(provider) = providers.iter().find(|provider| provider.vault_provider_id == name) {
        return Ok(provider);
    }
    let mut named = providers.iter().filter(|provider| provider.name == name);
    match (named.next(), named.next()) {
        (Some(provider), None) => Ok(provider),
        (Some(_), Some(_)) => Err(cannot_read(
            reference,
            format!(
                "more than one vault provider of this organization is named {name:?}, so name it \
                 by its id"
            ),
        )),
        (None, _) => Err(cannot_read(
            reference,
            format!("no vault provider of this organization has the id or the name {name:?}"),
        )),
    }
}

/// The client of a stored provider, with its config decrypted for the deploy.
fn client_of(provider: &vault_provider::Model) -> Result<SecretManagerClient, JobError> {
    let manager = match provider.provider_type {
        VaultProviderType::Hashicorp => SecretManager::Hashicorp,
        VaultProviderType::Infisical => SecretManager::Infisical,
        VaultProviderType::Aws => SecretManager::Aws,
        VaultProviderType::Doppler => SecretManager::Doppler,
        VaultProviderType::Azure => SecretManager::Azure,
        VaultProviderType::Scaleway => SecretManager::Scaleway,
        VaultProviderType::Phase => SecretManager::Phase,
    };
    let mut config = provider.config.clone();
    for value in config.as_object_mut().into_iter().flatten().map(|(_, value)| value) {
        if let Some(stored) = value.as_str() {
            *value = serde_json::Value::String(crate::secrets::decrypt_stored(stored).map_err(
                |error| {
                    JobError::DeployFailed(format!(
                        "the config of vault provider {:?} cannot be decrypted: {error}. Nothing \
                         was deployed",
                        provider.name
                    ))
                },
            )?);
        }
    }
    let unreadable = |error: VaultError| {
        JobError::DeployFailed(format!(
            "the secrets of vault provider {:?} cannot be read: {error}. Nothing was deployed",
            provider.name
        ))
    };
    SecretManagerClient::new(manager, &config).map_err(unreadable)
}

/// The references in the values, each once.
fn references_in<'a>(values: impl IntoIterator<Item = &'a str>) -> JobResult<Vec<VaultReference>> {
    let mut references: Vec<VaultReference> = Vec::new();
    for value in values {
        for reference in env::vault_references_in(value).map_err(|error| failed(&error))? {
            if !references.contains(&reference) {
                references.push(reference);
            }
        }
    }
    Ok(references)
}

/// `variables` with every reference to a secret of a vault provider resolved,
/// and every other character as it was written.
///
/// For an environment that was resolved before it was recorded, as a rollback
/// snapshot's was: its other references were read then, and its references to
/// secrets are recorded as they were written (P15.S05).
///
/// # Errors
///
/// [`JobError::DeployFailed`] for a reference that cannot be read.
pub async fn resolve_recorded(
    db: &DatabaseConnection,
    organization_id: &str,
    variables: &HashMap<String, String>,
) -> JobResult<HashMap<String, String>> {
    let references = references_in(variables.values().map(String::as_str))?;
    let values = values(db, organization_id, &references).await?;
    variables
        .iter()
        .map(|(key, value)| {
            Ok((
                key.clone(),
                env::resolve_vault_only(value, &values).map_err(|error| failed(&error))?,
            ))
        })
        .collect()
}

/// The environment of a compose as its `.env` file is written from: the
/// stored text with every sealed value in the clear, every `[[NAME]]` in a
/// value replaced by the value of that instance variable (P15.S06), and every
/// reference to a secret of a vault provider in a value resolved (P15.S05).
///
/// Every other line stays as it was written. A value in single quotes is left
/// as it is, as elsewhere, with one exception: a value the stored text seals
/// comes back in single quotes, which is no choice of the user, so a reference
/// in it is resolved.
///
/// # Errors
///
/// [`JobError::DeployFailed`] when a sealed value cannot be decrypted, and for
/// a reference that cannot be read.
pub async fn compose_env(
    db: &DatabaseConnection,
    environment_id: &str,
    stored: &str,
) -> JobResult<String> {
    let sealed: Vec<String> = stored
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(_, value)| value.starts_with("enc:"))
        .map(|(key, _)| key.trim().to_owned())
        .collect();
    let plain = crate::compose_builder::decrypt_env_values(Some(stored))?.ok_or_else(|| {
        JobError::DeployFailed("the environment of the compose vanished".to_owned())
    })?;
    // An instance variable goes in first, before any other reference is read
    // (P15.S06). A name that is not one stops the deploy here.
    let instance = crate::instance::referenced(db, &[plain.as_str()]).await?;
    let plain = if instance.is_empty() {
        plain
    } else {
        crate::instance::in_env_text(&plain, &sealed, &instance)?
    };
    if !plain.contains("{{vault.") {
        return Ok(plain);
    }
    let mut references = Vec::new();
    env::map_env_values(&plain, |var| {
        if !var.is_literal || sealed.contains(&var.key) {
            references.extend(env::vault_references_in(&var.value)?);
        }
        Ok(var.value.clone())
    })
    .map_err(|error| failed(&error))?;
    let organization_id = organization_of_environment(db, environment_id).await?;
    let values = values(db, &organization_id, &references).await?;
    env::map_env_values(&plain, |var| {
        Ok(if var.is_literal && !sealed.contains(&var.key) {
            var.value.clone()
        } else {
            env::resolve_vault_only(&var.value, &values)?
        })
    })
    .map_err(|error| failed(&error))
}
