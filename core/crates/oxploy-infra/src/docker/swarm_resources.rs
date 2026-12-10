//! Docker Swarm secrets, configs and stacks, the tasks of a service and the
//! update of a node: what the panel reads and changes on a Swarm (DCK-019,
//! DCK-020).
//!
//! A secret and a config cannot change in Docker. To rotate one is the
//! procedure of Docker's documentation: a temporary one carries the new data,
//! the services that used the old one are moved onto it, the old one is
//! removed and made again under its name with the new data, the services are
//! moved back, and the temporary one is removed.

use std::collections::HashMap;
use std::time::Duration;

use bollard::models::{
    Config, ConfigSpec, Node, NodeSpecAvailabilityEnum, NodeSpecRoleEnum, Secret, SecretSpec,
    Service, Task, TaskState,
};
use tracing::instrument;

use crate::docker::DockerClient;
use crate::error::InfraError;

/// The label `docker stack deploy` puts on everything a stack holds, with the
/// name of the stack as its value.
pub const STACK_NAMESPACE_LABEL: &str = "com.docker.stack.namespace";

/// What ends the name of the temporary secret or config a rotation makes.
const ROTATION_TEMPORARY_SUFFIX: &str = "-tmp";

/// How long removing a stack waits for the tasks its services ran to end.
const STACK_TASK_WAIT: Duration = Duration::from_secs(60);

/// How often a stack removal looks at its tasks again.
const STACK_TASK_POLL: Duration = Duration::from_secs(1);

/// The registry credentials the nodes pull the image of a service with, for
/// a service a rotation is about to move (DCK-022): `None` where none is
/// known for it.
pub type ServicePullAuth<'a> =
    &'a (dyn Fn(&Service) -> Option<bollard::auth::DockerCredentials> + Send + Sync);

/// What went wrong with a secret, a config or a stack, beyond what Docker
/// said.
#[derive(Debug, thiserror::Error)]
pub enum SwarmResourceError {
    /// A rotation stopped halfway before this one and left its temporary
    /// secret or config behind.
    #[error(
        "a rotation of {kind} {name} did not finish: {temporary} exists. Move the services \
         that use it onto {name} again and remove {temporary} before rotating {name}"
    )]
    UnfinishedRotation {
        /// `secret` or `config`.
        kind: &'static str,
        /// The name that was to be rotated.
        name: String,
        /// The temporary name that is taken.
        temporary: String,
    },
    /// A step of a rotation failed; what the steps before it did stays.
    #[error("rotating {kind} {name} stopped at {step}: {source}")]
    Rotation {
        /// `secret` or `config`.
        kind: &'static str,
        /// The name that was being rotated.
        name: String,
        /// The step that failed, in the words of the procedure.
        step: String,
        /// What Docker said.
        #[source]
        source: InfraError,
    },
    /// Anything Docker said that is not one of the two above.
    #[error(transparent)]
    Infra(#[from] InfraError),
}

/// What rotating a secret or a config did.
#[derive(Debug, Clone)]
pub struct Rotation {
    /// The name the secret or the config keeps.
    pub name: String,
    /// The id it has now, which holds the new data.
    pub new_id: String,
    /// The id it had, which is gone.
    pub old_id: String,
    /// The services that were moved onto the new data, by name.
    pub services: Vec<String>,
}

/// A stack as `docker stack ls` lists it: the name the label carries, with
/// how much of everything Docker holds under it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StackSummary {
    /// The name of the stack.
    pub name: String,
    /// How many services it has.
    pub services: usize,
    /// How many networks it has.
    pub networks: usize,
    /// How many secrets it has.
    pub secrets: usize,
    /// How many configs it has.
    pub configs: usize,
}

/// What a stack holds on the daemon.
#[derive(Debug, Clone)]
pub struct Stack {
    /// The name of the stack.
    pub name: String,
    /// Its services.
    pub services: Vec<Service>,
    /// Its networks, by name.
    pub networks: Vec<String>,
    /// Its secrets, by name.
    pub secrets: Vec<String>,
    /// Its configs, by name.
    pub configs: Vec<String>,
}

impl Stack {
    /// Whether Docker holds nothing of the stack.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.services.is_empty()
            && self.networks.is_empty()
            && self.secrets.is_empty()
            && self.configs.is_empty()
    }
}

/// What removing a stack did.
#[derive(Debug, Clone, Default)]
pub struct StackRemoval {
    /// The services that were removed, by name.
    pub services: Vec<String>,
    /// The networks that were removed, by name.
    pub networks: Vec<String>,
    /// The secrets that were removed, by name.
    pub secrets: Vec<String>,
    /// The configs that were removed, by name.
    pub configs: Vec<String>,
    /// What was left, each with the reason: `network x: ...`.
    pub not_removed: Vec<String>,
}

/// What `docker node update` changes on a node.
#[derive(Debug, Clone, Default)]
pub struct NodeUpdate {
    /// `active`, `pause` or `drain`.
    pub availability: Option<NodeSpecAvailabilityEnum>,
    /// `worker` or `manager`.
    pub role: Option<NodeSpecRoleEnum>,
    /// The labels to add or to change.
    pub labels_added: HashMap<String, String>,
    /// The labels to remove.
    pub labels_removed: Vec<String>,
}

/// How many services, networks, secrets and configs each stack holds, in the
/// order the first of them was met.
#[derive(Default)]
struct StackCounts<'a> {
    names: Vec<&'a str>,
    of: HashMap<&'a str, [usize; 4]>,
}

impl<'a> StackCounts<'a> {
    /// Count one object under the stack its label names, in `slot`.
    fn note(&mut self, namespace: Option<&'a str>, slot: usize) {
        if let Some(namespace) = namespace {
            let counts = self.of.entry(namespace).or_insert_with(|| {
                self.names.push(namespace);
                [0; 4]
            });
            counts[slot] += 1;
        }
    }

    /// The stacks, by name.
    fn summaries(self) -> Vec<StackSummary> {
        let mut stacks: Vec<StackSummary> = self
            .names
            .into_iter()
            .map(|name| {
                let [services, networks, secrets, configs] =
                    self.of.get(name).copied().unwrap_or_default();
                StackSummary { name: name.to_owned(), services, networks, secrets, configs }
            })
            .collect();
        stacks.sort_by(|a, b| a.name.cmp(&b.name));
        stacks
    }
}

/// The filter that selects what a stack holds: everything with the label of
/// `name`, or with the label at all when no name is given.
fn stack_filter(name: Option<&str>) -> HashMap<String, Vec<String>> {
    let value = name.map_or_else(
        || STACK_NAMESPACE_LABEL.to_owned(),
        |name| format!("{STACK_NAMESPACE_LABEL}={name}"),
    );
    HashMap::from([("label".to_owned(), vec![value])])
}

/// The name of a service, falling back to its id.
fn service_name(service: &Service) -> String {
    service
        .spec
        .as_ref()
        .and_then(|spec| spec.name.clone())
        .or_else(|| service.id.clone())
        .unwrap_or_default()
}

/// The name of a secret or a config, falling back to its id.
fn object_name(id: Option<&String>, name: Option<&String>) -> String {
    name.or(id).cloned().unwrap_or_default()
}

/// The id Docker gave for an object it just made.
fn created_id(
    response: &bollard::models::IdResponse,
    kind: &str,
    name: &str,
) -> Result<String, InfraError> {
    if response.id.is_empty() {
        return Err(InfraError::OperationFailed(format!(
            "Docker gave no id for the {kind} {name} it made"
        )));
    }
    Ok(response.id.clone())
}

/// Whether a task is still going: not in one of the states it ends in.
fn task_alive(task: &Task) -> bool {
    !matches!(
        task.status.as_ref().and_then(|status| status.state),
        Some(TaskState::COMPLETE | TaskState::SHUTDOWN | TaskState::FAILED | TaskState::REJECTED)
    )
}

/// Move the secret references of a service's container from the secret `from`
/// onto the secret `to`, called `to_name`, leaving the file the container
/// sees as it is.
fn repoint_secrets(spec: &mut bollard::models::ServiceSpec, from: &str, to: &str, to_name: &str) {
    let Some(container) = spec.task_template.as_mut().and_then(|task| task.container_spec.as_mut())
    else {
        return;
    };
    for reference in container.secrets.iter_mut().flatten() {
        if reference.secret_id.as_deref() == Some(from) {
            reference.secret_id = Some(to.to_owned());
            reference.secret_name = Some(to_name.to_owned());
        }
    }
}

/// The same for the config references of a service's container.
fn repoint_configs(spec: &mut bollard::models::ServiceSpec, from: &str, to: &str, to_name: &str) {
    let Some(container) = spec.task_template.as_mut().and_then(|task| task.container_spec.as_mut())
    else {
        return;
    };
    for reference in container.configs.iter_mut().flatten() {
        if reference.config_id.as_deref() == Some(from) {
            reference.config_id = Some(to.to_owned());
            reference.config_name = Some(to_name.to_owned());
        }
    }
}

/// The error of a step of a rotation that failed.
fn rotation_step(
    kind: &'static str,
    name: &str,
    step: String,
    source: InfraError,
) -> SwarmResourceError {
    SwarmResourceError::Rotation { kind, name: name.to_owned(), step, source }
}

impl DockerClient {
    // -------------------------------------------------------------------------
    // Secrets
    // -------------------------------------------------------------------------

    /// List the secrets of the Swarm, narrowed by `filters` where given.
    #[instrument(skip_all)]
    pub async fn list_secrets(
        &self,
        filters: Option<HashMap<String, Vec<String>>>,
    ) -> Result<Vec<Secret>, InfraError> {
        let mut options = bollard::query_parameters::ListSecretsOptionsBuilder::default();
        if let Some(filters) = &filters {
            options = options.filters(filters);
        }
        self.bollard().list_secrets(Some(options.build())).await.map_err(InfraError::Docker)
    }

    /// Make a secret; `data` of the spec is base64-encoded.
    #[instrument(skip_all)]
    pub async fn create_secret(
        &self,
        spec: SecretSpec,
    ) -> Result<bollard::models::IdResponse, InfraError> {
        self.bollard().create_secret(spec).await.map_err(InfraError::Docker)
    }

    /// Inspect a secret by id or by name.
    #[instrument(skip(self))]
    pub async fn inspect_secret(&self, id: &str) -> Result<Secret, InfraError> {
        self.bollard().inspect_secret(id).await.map_err(InfraError::Docker)
    }

    /// Remove a secret by id or by name.
    #[instrument(skip(self))]
    pub async fn delete_secret(&self, id: &str) -> Result<(), InfraError> {
        self.bollard().delete_secret(id).await.map_err(InfraError::Docker)
    }

    /// Change the labels of a secret; its data cannot change.
    #[instrument(skip(self))]
    pub async fn update_secret(
        &self,
        id: &str,
        spec: SecretSpec,
        version: u64,
    ) -> Result<(), InfraError> {
        let version = i64::try_from(version).map_err(|_| {
            InfraError::OperationFailed(format!("secret {id} has a version too large to update"))
        })?;
        let options = bollard::query_parameters::UpdateSecretOptionsBuilder::default()
            .version(version)
            .build();
        self.bollard().update_secret(id, spec, options).await.map_err(InfraError::Docker)
    }

    /// The services whose container takes the secret `secret_id`.
    #[instrument(skip(self))]
    pub async fn services_using_secret(&self, secret_id: &str) -> Result<Vec<Service>, InfraError> {
        let services = self.list_services(None).await?;
        Ok(services
            .into_iter()
            .filter(|service| {
                service
                    .spec
                    .as_ref()
                    .and_then(|spec| spec.task_template.as_ref())
                    .and_then(|task| task.container_spec.as_ref())
                    .and_then(|container| container.secrets.as_ref())
                    .is_some_and(|secrets| {
                        secrets
                            .iter()
                            .any(|reference| reference.secret_id.as_deref() == Some(secret_id))
                    })
            })
            .collect())
    }

    /// Give the secret `name` new `data`, base64-encoded, under the same
    /// name, moving the services that use it onto it. Nothing else of the
    /// secret changes.
    ///
    /// Where no service uses it, the old one is removed and made again. Where
    /// some do, a temporary secret `name-tmp` carries the data while the
    /// services are moved onto it and back, so that Docker, which refuses to
    /// remove a secret a service uses, lets the old one go.
    ///
    /// Each move starts a new task, so it goes with the registry credentials
    /// `pull_auth` gives for the service (DCK-022), and a node which lacks
    /// the image pulls it.
    #[instrument(skip_all)]
    pub async fn rotate_secret(
        &self,
        name: &str,
        data: &str,
        pull_auth: ServicePullAuth<'_>,
    ) -> Result<Rotation, SwarmResourceError> {
        let old = self.inspect_secret(name).await?;
        let old_id = old
            .id
            .clone()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| InfraError::OperationFailed(format!("secret {name} has no id")))?;
        let spec = old
            .spec
            .clone()
            .ok_or_else(|| InfraError::OperationFailed(format!("secret {name} has no spec")))?;
        let temporary_name = format!("{name}{ROTATION_TEMPORARY_SUFFIX}");
        if self.inspect_secret(&temporary_name).await.is_ok() {
            return Err(SwarmResourceError::UnfinishedRotation {
                kind: "secret",
                name: name.to_owned(),
                temporary: temporary_name,
            });
        }

        let failed = |step: String| {
            let name = name.to_owned();
            move |source: InfraError| rotation_step("secret", &name, step, source)
        };
        let spec_named = |name: &str| SecretSpec {
            name: Some(name.to_owned()),
            data: Some(data.to_owned()),
            ..spec.clone()
        };

        let users = self.services_using_secret(&old_id).await?;
        if users.is_empty() {
            self.delete_secret(&old_id)
                .await
                .map_err(failed(format!("removing the secret {name}, which no service uses")))?;
            let response = self
                .create_secret(spec_named(name))
                .await
                .map_err(failed(format!("making secret {name} again with the new data")))?;
            let new_id = created_id(&response, "secret", name)?;
            return Ok(Rotation { name: name.to_owned(), new_id, old_id, services: Vec::new() });
        }

        let response = self
            .create_secret(spec_named(&temporary_name))
            .await
            .map_err(failed(format!("making the temporary secret {temporary_name}")))?;
        let temporary_id = created_id(&response, "secret", &temporary_name)?;
        for service in &users {
            let service_name = service_name(service);
            self.update_service_from(&service_name, service, pull_auth(service), |spec| {
                repoint_secrets(spec, &old_id, &temporary_id, &temporary_name);
            })
            .await
            .map_err(failed(format!("moving service {service_name} onto {temporary_name}")))?;
        }
        self.delete_secret(&old_id).await.map_err(failed(format!(
            "removing the secret {name}, which no service uses any more"
        )))?;
        let response = self
            .create_secret(spec_named(name))
            .await
            .map_err(failed(format!("making secret {name} again with the new data")))?;
        let new_id = created_id(&response, "secret", name)?;
        for service in &users {
            let service_name = service_name(service);
            let current = self
                .inspect_service(&service_name)
                .await
                .map_err(failed(format!("reading service {service_name} again")))?;
            self.update_service_from(&service_name, &current, pull_auth(&current), |spec| {
                repoint_secrets(spec, &temporary_id, &new_id, name);
            })
            .await
            .map_err(failed(format!("moving service {service_name} back onto {name}")))?;
        }
        self.delete_secret(&temporary_id)
            .await
            .map_err(failed(format!("removing the temporary secret {temporary_name}")))?;

        Ok(Rotation {
            name: name.to_owned(),
            new_id,
            old_id,
            services: users.iter().map(service_name).collect(),
        })
    }

    // -------------------------------------------------------------------------
    // Configs
    // -------------------------------------------------------------------------

    /// List the configs of the Swarm, narrowed by `filters` where given.
    #[instrument(skip_all)]
    pub async fn list_configs(
        &self,
        filters: Option<HashMap<String, Vec<String>>>,
    ) -> Result<Vec<Config>, InfraError> {
        let mut options = bollard::query_parameters::ListConfigsOptionsBuilder::default();
        if let Some(filters) = &filters {
            options = options.filters(filters);
        }
        self.bollard().list_configs(Some(options.build())).await.map_err(InfraError::Docker)
    }

    /// Make a config; `data` of the spec is base64-encoded.
    #[instrument(skip_all)]
    pub async fn create_config(
        &self,
        spec: ConfigSpec,
    ) -> Result<bollard::models::IdResponse, InfraError> {
        self.bollard().create_config(spec).await.map_err(InfraError::Docker)
    }

    /// Inspect a config by id or by name.
    #[instrument(skip(self))]
    pub async fn inspect_config(&self, id: &str) -> Result<Config, InfraError> {
        self.bollard().inspect_config(id).await.map_err(InfraError::Docker)
    }

    /// Remove a config by id or by name.
    #[instrument(skip(self))]
    pub async fn delete_config(&self, id: &str) -> Result<(), InfraError> {
        self.bollard().delete_config(id).await.map_err(InfraError::Docker)
    }

    /// Change the labels of a config; its data cannot change.
    #[instrument(skip(self))]
    pub async fn update_config(
        &self,
        id: &str,
        spec: ConfigSpec,
        version: u64,
    ) -> Result<(), InfraError> {
        let version = i64::try_from(version).map_err(|_| {
            InfraError::OperationFailed(format!("config {id} has a version too large to update"))
        })?;
        let options = bollard::query_parameters::UpdateConfigOptionsBuilder::default()
            .version(version)
            .build();
        self.bollard().update_config(id, spec, options).await.map_err(InfraError::Docker)
    }

    /// The services whose container takes the config `config_id`.
    #[instrument(skip(self))]
    pub async fn services_using_config(&self, config_id: &str) -> Result<Vec<Service>, InfraError> {
        let services = self.list_services(None).await?;
        Ok(services
            .into_iter()
            .filter(|service| {
                service
                    .spec
                    .as_ref()
                    .and_then(|spec| spec.task_template.as_ref())
                    .and_then(|task| task.container_spec.as_ref())
                    .and_then(|container| container.configs.as_ref())
                    .is_some_and(|configs| {
                        configs
                            .iter()
                            .any(|reference| reference.config_id.as_deref() == Some(config_id))
                    })
            })
            .collect())
    }

    /// Give the config `name` new `data`, base64-encoded, under the same
    /// name, with the registry credentials `pull_auth` gives for each service
    /// it moves, as [`Self::rotate_secret`] does for a secret.
    #[instrument(skip_all)]
    pub async fn rotate_config(
        &self,
        name: &str,
        data: &str,
        pull_auth: ServicePullAuth<'_>,
    ) -> Result<Rotation, SwarmResourceError> {
        let old = self.inspect_config(name).await?;
        let old_id = old
            .id
            .clone()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| InfraError::OperationFailed(format!("config {name} has no id")))?;
        let spec = old
            .spec
            .clone()
            .ok_or_else(|| InfraError::OperationFailed(format!("config {name} has no spec")))?;
        let temporary_name = format!("{name}{ROTATION_TEMPORARY_SUFFIX}");
        if self.inspect_config(&temporary_name).await.is_ok() {
            return Err(SwarmResourceError::UnfinishedRotation {
                kind: "config",
                name: name.to_owned(),
                temporary: temporary_name,
            });
        }

        let failed = |step: String| {
            let name = name.to_owned();
            move |source: InfraError| rotation_step("config", &name, step, source)
        };
        let spec_named = |name: &str| ConfigSpec {
            name: Some(name.to_owned()),
            data: Some(data.to_owned()),
            ..spec.clone()
        };

        let users = self.services_using_config(&old_id).await?;
        if users.is_empty() {
            self.delete_config(&old_id)
                .await
                .map_err(failed(format!("removing the config {name}, which no service uses")))?;
            let response = self
                .create_config(spec_named(name))
                .await
                .map_err(failed(format!("making config {name} again with the new data")))?;
            let new_id = created_id(&response, "config", name)?;
            return Ok(Rotation { name: name.to_owned(), new_id, old_id, services: Vec::new() });
        }

        let response = self
            .create_config(spec_named(&temporary_name))
            .await
            .map_err(failed(format!("making the temporary config {temporary_name}")))?;
        let temporary_id = created_id(&response, "config", &temporary_name)?;
        for service in &users {
            let service_name = service_name(service);
            self.update_service_from(&service_name, service, pull_auth(service), |spec| {
                repoint_configs(spec, &old_id, &temporary_id, &temporary_name);
            })
            .await
            .map_err(failed(format!("moving service {service_name} onto {temporary_name}")))?;
        }
        self.delete_config(&old_id).await.map_err(failed(format!(
            "removing the config {name}, which no service uses any more"
        )))?;
        let response = self
            .create_config(spec_named(name))
            .await
            .map_err(failed(format!("making config {name} again with the new data")))?;
        let new_id = created_id(&response, "config", name)?;
        for service in &users {
            let service_name = service_name(service);
            let current = self
                .inspect_service(&service_name)
                .await
                .map_err(failed(format!("reading service {service_name} again")))?;
            self.update_service_from(&service_name, &current, pull_auth(&current), |spec| {
                repoint_configs(spec, &temporary_id, &new_id, name);
            })
            .await
            .map_err(failed(format!("moving service {service_name} back onto {name}")))?;
        }
        self.delete_config(&temporary_id)
            .await
            .map_err(failed(format!("removing the temporary config {temporary_name}")))?;

        Ok(Rotation {
            name: name.to_owned(),
            new_id,
            old_id,
            services: users.iter().map(service_name).collect(),
        })
    }

    // -------------------------------------------------------------------------
    // Stacks
    // -------------------------------------------------------------------------

    /// The networks with the label of a stack.
    async fn stack_networks(
        &self,
        name: Option<&str>,
    ) -> Result<Vec<bollard::models::Network>, InfraError> {
        let filters = stack_filter(name);
        let options = bollard::query_parameters::ListNetworksOptionsBuilder::default()
            .filters(&filters)
            .build();
        self.bollard().list_networks(Some(options)).await.map_err(InfraError::Docker)
    }

    /// What Docker holds under the label of the stack `name`.
    #[instrument(skip(self))]
    pub async fn stack(&self, name: &str) -> Result<Stack, InfraError> {
        let filter = Some(stack_filter(Some(name)));
        let services = self.list_services(filter.clone()).await?;
        let networks = self.stack_networks(Some(name)).await?;
        let secrets = self.list_secrets(filter.clone()).await?;
        let configs = self.list_configs(filter).await?;
        Ok(Stack {
            name: name.to_owned(),
            services,
            networks: networks
                .into_iter()
                .map(|network| object_name(network.id.as_ref(), network.name.as_ref()))
                .collect(),
            secrets: secrets
                .into_iter()
                .map(|secret| {
                    object_name(
                        secret.id.as_ref(),
                        secret.spec.as_ref().and_then(|spec| spec.name.as_ref()),
                    )
                })
                .collect(),
            configs: configs
                .into_iter()
                .map(|config| {
                    object_name(
                        config.id.as_ref(),
                        config.spec.as_ref().and_then(|spec| spec.name.as_ref()),
                    )
                })
                .collect(),
        })
    }

    /// Every stack, as `docker stack ls` lists them: the names the label of a
    /// stack carries, each with how much of everything Docker holds under it.
    #[instrument(skip(self))]
    pub async fn list_stacks(&self) -> Result<Vec<StackSummary>, InfraError> {
        let filter = Some(stack_filter(None));
        let services = self.list_services(filter.clone()).await?;
        let networks = self.stack_networks(None).await?;
        let secrets = self.list_secrets(filter.clone()).await?;
        let configs = self.list_configs(filter).await?;

        let mut counts = StackCounts::default();
        for service in &services {
            counts.note(
                service
                    .spec
                    .as_ref()
                    .and_then(|spec| spec.labels.as_ref())
                    .and_then(|labels| labels.get(STACK_NAMESPACE_LABEL).map(String::as_str)),
                0,
            );
        }
        for network in &networks {
            counts.note(
                network
                    .labels
                    .as_ref()
                    .and_then(|labels| labels.get(STACK_NAMESPACE_LABEL).map(String::as_str)),
                1,
            );
        }
        for secret in &secrets {
            counts.note(
                secret
                    .spec
                    .as_ref()
                    .and_then(|spec| spec.labels.as_ref())
                    .and_then(|labels| labels.get(STACK_NAMESPACE_LABEL).map(String::as_str)),
                2,
            );
        }
        for config in &configs {
            counts.note(
                config
                    .spec
                    .as_ref()
                    .and_then(|spec| spec.labels.as_ref())
                    .and_then(|labels| labels.get(STACK_NAMESPACE_LABEL).map(String::as_str)),
                3,
            );
        }
        Ok(counts.summaries())
    }

    /// The ids of the tasks the stack `name` runs now.
    async fn stack_task_ids(&self, name: &str) -> Result<Vec<String>, InfraError> {
        let tasks = self.list_tasks(Some(stack_filter(Some(name)))).await?;
        Ok(tasks
            .iter()
            .filter(|task| task_alive(task))
            .filter_map(|task| task.id.clone())
            .collect())
    }

    /// Wait up to `limit` for every task of `ids` to end, and say how many
    /// were still going when the time was up.
    async fn wait_for_tasks(&self, ids: &[String], limit: Duration) -> Result<usize, InfraError> {
        let deadline = tokio::time::Instant::now() + limit;
        let filters = HashMap::from([("id".to_owned(), ids.to_vec())]);
        loop {
            let alive = self
                .list_tasks(Some(filters.clone()))
                .await?
                .iter()
                .filter(|task| task_alive(task))
                .count();
            if alive == 0 || tokio::time::Instant::now() >= deadline {
                return Ok(alive);
            }
            tokio::time::sleep(STACK_TASK_POLL).await;
        }
    }

    /// Remove the stack `name` as `docker stack rm` does: its services first,
    /// then, once the tasks they ran have ended, its networks, secrets and
    /// configs. Docker, which refuses to remove a secret or a config a service
    /// uses, is asked only after the services are gone.
    ///
    /// Without waiting (`detach`), the rest is removed as soon as the
    /// services are, and a network a task still runs on is left by Docker.
    /// With waiting, a network is left alone and named when the tasks of the
    /// stack were still running a minute after their services were removed.
    /// The answer is `None` where Docker holds nothing of the stack.
    #[instrument(skip(self))]
    pub async fn remove_stack(
        &self,
        name: &str,
        detach: bool,
    ) -> Result<Option<StackRemoval>, InfraError> {
        let stack = self.stack(name).await?;
        if stack.is_empty() {
            return Ok(None);
        }
        let mut removal = StackRemoval::default();

        let tasks = if detach { Vec::new() } else { self.stack_task_ids(name).await? };
        for service in &stack.services {
            let service_name = service_name(service);
            self.remove_service(&service_name).await.map_err(|error| {
                InfraError::OperationFailed(format!(
                    "removing service {service_name} of stack {name}: {error}"
                ))
            })?;
            removal.services.push(service_name);
        }
        let tasks_left =
            if tasks.is_empty() { 0 } else { self.wait_for_tasks(&tasks, STACK_TASK_WAIT).await? };

        for network in &stack.networks {
            if tasks_left > 0 {
                removal.not_removed.push(format!(
                    "network {network}: {tasks_left} task(s) of the stack still run"
                ));
            } else {
                match self.remove_network(network).await {
                    Ok(()) => removal.networks.push(network.clone()),
                    Err(error) => {
                        removal.not_removed.push(format!("network {network}: {error}"));
                    }
                }
            }
        }
        for secret in &stack.secrets {
            match self.delete_secret(secret).await {
                Ok(()) => removal.secrets.push(secret.clone()),
                Err(error) => {
                    removal.not_removed.push(format!("secret {secret}: {error}"));
                }
            }
        }
        for config in &stack.configs {
            match self.delete_config(config).await {
                Ok(()) => removal.configs.push(config.clone()),
                Err(error) => {
                    removal.not_removed.push(format!("config {config}: {error}"));
                }
            }
        }
        Ok(Some(removal))
    }

    // -------------------------------------------------------------------------
    // Tasks
    // -------------------------------------------------------------------------

    /// Inspect a task by id.
    #[instrument(skip(self))]
    pub async fn inspect_task(&self, task_id: &str) -> Result<Task, InfraError> {
        self.bollard().inspect_task(task_id).await.map_err(InfraError::Docker)
    }

    /// The tasks of the service `service`, a name or an id, where their
    /// desired state is `desired_state` where given, as `running`.
    #[instrument(skip(self))]
    pub async fn list_service_tasks(
        &self,
        service: &str,
        desired_state: Option<&str>,
    ) -> Result<Vec<Task>, InfraError> {
        let mut filters = HashMap::from([("service".to_owned(), vec![service.to_owned()])]);
        if let Some(state) = desired_state {
            filters.insert("desired-state".to_owned(), vec![state.to_owned()]);
        }
        self.list_tasks(Some(filters)).await
    }

    // -------------------------------------------------------------------------
    // Nodes
    // -------------------------------------------------------------------------

    /// Change a node as `docker node update` does, all under the version
    /// Docker holds for it now, and answer the node as it is after.
    #[instrument(skip(self))]
    pub async fn update_node(
        &self,
        node_id: &str,
        update: &NodeUpdate,
    ) -> Result<Node, InfraError> {
        let node = self.inspect_node(node_id).await?;
        let version = node
            .version
            .as_ref()
            .and_then(|version| version.index)
            .and_then(|index| i64::try_from(index).ok())
            .ok_or_else(|| {
                InfraError::OperationFailed(format!("node {node_id} has no version index"))
            })?;
        let spec = node
            .spec
            .clone()
            .ok_or_else(|| InfraError::OperationFailed(format!("node {node_id} has no spec")))?;

        let mut spec = spec;
        if let Some(availability) = update.availability {
            spec.availability = Some(availability);
        }
        if let Some(role) = update.role {
            spec.role = Some(role);
        }
        let labels = spec.labels.get_or_insert_with(HashMap::new);
        for key in &update.labels_removed {
            labels.remove(key);
        }
        labels.extend(update.labels_added.clone());

        let options =
            bollard::query_parameters::UpdateNodeOptionsBuilder::default().version(version).build();
        self.bollard().update_node(node_id, spec, options).await.map_err(InfraError::Docker)?;
        self.inspect_node(node_id).await
    }
}
