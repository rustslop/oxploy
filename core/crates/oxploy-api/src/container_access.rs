use std::collections::HashMap;

use bollard::models::ContainerSummary;
use oxploy_domain::groups::{Capability, CapabilityResource};
use oxploy_domain::permissions::Action;
use oxploy_infra::db::entities::{engine_database, server};
use oxploy_infra::db::services::{core as core_svc, infra as infra_svc};
use oxploy_infra::error::InfraError;
use sea_orm::{DatabaseConnection, EntityTrait};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use crate::tenancy;

const LOCAL: &str = "local";
const COMPOSE_PROJECT: &str = "com.docker.compose.project";
const COMPOSE_FOLDER: &str = "com.docker.compose.project.working_dir";
const STACK: &str = "com.docker.stack.namespace";
const DATABASE_ID: &str = "com.oxploy.serviceId";
const LISTENER_OF: &str = "com.oxploy.tlsOf";
const APPLICATION_ID: &str = "com.oxploy.application-id";
const APP_NAME: &str = "com.oxploy.app-name";
const PLACEMENT: &str = "com.oxploy.placement";

type Labels = HashMap<String, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainerOwner {
    pub resource: CapabilityResource,
    pub server_id: Option<String>,
    pub environment_id: String,
    pub service_id: String,
}

#[derive(Default)]
struct Named(HashMap<String, Vec<String>>);

impl Named {
    fn add(&mut self, name: &str, id: &str) {
        let ids = self.0.entry(name.to_owned()).or_default();
        if !ids.iter().any(|known| known == id) {
            ids.push(id.to_owned());
        }
    }

    fn only(&self, name: &str) -> Option<&str> {
        match self.0.get(name)?.as_slice() {
            [id] => Some(id),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct ContainerOwners {
    services: HashMap<String, ContainerOwner>,
    applications: Named,
    composes: Named,
    databases: Named,
}

fn deployed_by_oxploy(labels: &Labels, project: &str) -> bool {
    labels.get(COMPOSE_FOLDER).is_some_and(|folder| {
        let parts: Vec<&str> = folder.split('/').collect();
        parts.windows(3).any(|part| part == ["compose", project, "code"])
    })
}

impl ContainerOwners {
    pub(crate) async fn load(db: &DatabaseConnection) -> Result<Self, ApiError> {
        let failed = |what: &str, e: &dyn std::fmt::Display| {
            ApiError::Internal(format!("failed to list {what}: {e}"))
        };
        let mut owners = Self::default();

        for app in
            core_svc::find_all_applications(db).await.map_err(|e| failed("applications", &e))?
        {
            owners.applications.add(&app.app_name, &app.application_id);
            owners.add(
                CapabilityResource::Application,
                app.server_id,
                app.environment_id,
                app.application_id,
            );
        }
        for preview in infra_svc::find_all_preview_deployments(db)
            .await
            .map_err(|e| failed("preview deployments", &e))?
        {
            owners.applications.add(&preview.app_name, &preview.application_id);
        }
        for stack in core_svc::find_all_composes(db).await.map_err(|e| failed("composes", &e))? {
            owners.composes.add(&stack.app_name, &stack.compose_id);
            owners.add(
                CapabilityResource::Compose,
                stack.server_id,
                stack.environment_id,
                stack.compose_id,
            );
        }

        macro_rules! databases {
            ($find:ident, $id:ident, $resource:ident, $what:literal) => {
                for row in infra_svc::$find(db).await.map_err(|e| failed($what, &e))? {
                    owners.databases.add(&row.app_name, &row.$id);
                    owners.add(
                        CapabilityResource::$resource,
                        row.server_id,
                        row.environment_id,
                        row.$id,
                    );
                }
            };
        }
        databases!(find_all_postgres, postgres_id, Database, "postgres");
        databases!(find_all_mysql, mysql_id, Database, "mysql");
        databases!(find_all_mariadb, mariadb_id, Database, "mariadb");
        databases!(find_all_mongo, mongo_id, Database, "mongo");
        databases!(find_all_redis, redis_id, Redis, "redis");
        databases!(find_all_libsql, libsql_id, Database, "libsql");
        for row in engine_database::Entity::find().all(db).await? {
            owners.databases.add(&row.app_name, &row.engine_database_id);
            owners.add(
                CapabilityResource::Database,
                row.server_id,
                row.environment_id,
                row.engine_database_id,
            );
        }
        Ok(owners)
    }

    fn add(
        &mut self,
        resource: CapabilityResource,
        server_id: Option<String>,
        environment_id: String,
        service_id: String,
    ) {
        self.services.insert(
            service_id.clone(),
            ContainerOwner { resource, server_id, environment_id, service_id },
        );
    }

    pub(crate) fn owner_of(&self, labels: &Labels) -> Option<&ContainerOwner> {
        let label = |key: &str| labels.get(key).map(String::as_str);
        let started_by_compose = labels.contains_key(COMPOSE_FOLDER);
        // why: docker compose build writes the project label into the image, so a container started by anything else can carry it.
        let id = if let Some(project) = label(COMPOSE_PROJECT).filter(|_| started_by_compose) {
            self.composes.only(project).filter(|_| deployed_by_oxploy(labels, project))
        } else if let Some(stack) = label(STACK) {
            self.composes.only(stack)
        } else if let Some(id) = label(DATABASE_ID).or_else(|| label(APPLICATION_ID)) {
            Some(id)
        } else if let Some(database) = label(LISTENER_OF) {
            self.databases.only(database)
        } else {
            label(APP_NAME)
                .or_else(|| label(PLACEMENT))
                .and_then(|name| self.applications.only(name))
        };
        self.services.get(id?)
    }

    pub(crate) fn servers_named_like(&self, container: &str) -> Vec<&str> {
        let mut servers: Vec<&str> = [&self.applications, &self.composes, &self.databases]
            .into_iter()
            .flat_map(|named| &named.0)
            .filter(|(name, _)| !name.is_empty() && container.contains(name.as_str()))
            .flat_map(|(_, ids)| ids)
            .filter_map(|id| self.services.get(id)?.server_id.as_deref())
            .collect();
        servers.sort_unstable();
        servers.dedup();
        servers
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    WholeHost,
    OwnServices,
}

pub async fn reach(
    state: &AppState,
    auth: &AuthUser,
    server_id: Option<&str>,
) -> Result<Reach, ApiError> {
    let refused = match tenancy::require_host(auth, &state.db, server_id).await {
        Ok(()) => return Ok(Reach::WholeHost),
        Err(ApiError::Forbidden(_)) => return Ok(Reach::OwnServices),
        Err(error) => error,
    };
    let Some(id) = tenancy::named_server(server_id) else { return Err(refused) };
    let Some(row) = server::Entity::find_by_id(id).one(&state.db).await? else {
        return Err(refused);
    };
    auth.require_org_match(&row.organization_id, "server")?;
    Ok(Reach::OwnServices)
}

async fn admit(
    state: &AppState,
    auth: &AuthUser,
    owner: &ContainerOwner,
    server_id: Option<&str>,
    action: Action,
) -> Result<(), ApiError> {
    let named = tenancy::named_server(server_id);
    if named != tenancy::named_server(owner.server_id.as_deref()) {
        match named {
            Some(id) => tenancy::require_server(auth, &state.db, id).await?,
            None if owner.resource == CapabilityResource::Compose => {
                tenancy::require_host(auth, &state.db, None).await?;
            }
            None => {}
        }
    }
    auth.require_env_and_service_access(
        &state.db,
        &owner.environment_id,
        &owner.service_id,
        action,
        "container",
    )
    .await
}

pub async fn visible(
    state: &AppState,
    auth: &AuthUser,
    server_id: Option<&str>,
    reach: Reach,
    containers: Vec<ContainerSummary>,
) -> Result<Vec<ContainerSummary>, ApiError> {
    if reach == Reach::WholeHost {
        return Ok(containers);
    }
    let owners = ContainerOwners::load(&state.db).await?;
    let mut admitted: HashMap<&str, bool> = HashMap::new();
    let mut own = Vec::new();
    for container in containers {
        let Some(owner) = container.labels.as_ref().and_then(|labels| owners.owner_of(labels))
        else {
            continue;
        };
        let known = admitted.get(owner.service_id.as_str()).copied();
        let mine = match known {
            Some(mine) => mine,
            None => match admit(state, auth, owner, server_id, Action::Read).await {
                Ok(()) => true,
                Err(ApiError::NotFound(_) | ApiError::Forbidden(_)) => false,
                Err(error) => return Err(error),
            },
        };
        admitted.insert(&owner.service_id, mine);
        if mine {
            own.push(container);
        }
    }
    Ok(own)
}

enum Holder {
    Service(ContainerOwner),
    Host,
    Missing,
}

async fn holder(
    state: &AppState,
    container_id: &str,
    server_id: Option<&str>,
) -> Result<Holder, ApiError> {
    let ctx = state.resolve_server(server_id).await?;
    let found = ctx.docker().inspect_container(container_id).await;
    ctx.close().await;
    let labels = match found {
        Ok(container) => container.config.and_then(|config| config.labels).unwrap_or_default(),
        Err(InfraError::Docker(bollard::errors::Error::DockerResponseServerError {
            status_code: 404,
            ..
        })) => return Ok(Holder::Missing),
        Err(error) => {
            return Err(ApiError::Upstream(format!(
                "container {container_id} could not be read: {error}"
            )));
        }
    };
    let owners = ContainerOwners::load(&state.db).await?;
    Ok(owners.owner_of(&labels).cloned().map_or(Holder::Host, Holder::Service))
}

async fn require(
    state: &AppState,
    auth: &AuthUser,
    container_id: &str,
    server_id: Option<&str>,
    capability: Option<Capability>,
    action: Action,
) -> Result<(), ApiError> {
    let reach = reach(state, auth, server_id).await?;
    let held = match (holder(state, container_id, server_id).await, reach) {
        (Ok(Holder::Missing), Reach::OwnServices) => {
            return Err(ApiError::NotFound(format!("container {container_id} not found")));
        }
        (Err(error), Reach::OwnServices) => return Err(error),
        (Ok(held), _) => held,
        (Err(_), Reach::WholeHost) => Holder::Host,
    };
    if let Some(capability) = capability {
        let resource = match &held {
            Holder::Service(owner) => owner.resource,
            Holder::Host | Holder::Missing => CapabilityResource::Server,
        };
        auth.require_capability(resource, capability)?;
    }
    match held {
        Holder::Service(owner) => admit(state, auth, &owner, server_id, action).await,
        Holder::Host | Holder::Missing => tenancy::require_host(auth, &state.db, server_id).await,
    }
}

pub async fn require_container_scope(
    state: &AppState,
    auth: &AuthUser,
    container_id: &str,
    server_id: Option<&str>,
    action: Action,
) -> Result<(), ApiError> {
    require(state, auth, container_id, server_id, None, action).await
}

pub async fn require_container_capability(
    state: &AppState,
    auth: &AuthUser,
    container_id: &str,
    server_id: Option<&str>,
    capability: Capability,
) -> Result<(), ApiError> {
    let action = if capability == Capability::Terminal { Action::Execute } else { Action::Read };
    require(state, auth, container_id, server_id, Some(capability), action).await
}

pub async fn server_of(
    state: &AppState,
    container_id: &str,
    named: Option<&str>,
) -> Option<String> {
    if let Some(id) = named.filter(|id| !id.is_empty()) {
        return Some(id.to_owned());
    }
    let ctx = crate::ws::resolve_container_server(state, container_id, None).await.ok()?;
    let id = ctx.server_id().unwrap_or(LOCAL).to_owned();
    ctx.close().await;
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn owners() -> ContainerOwners {
        let mut owners = ContainerOwners::default();
        for (resource, name, id) in [
            (CapabilityResource::Application, "oxploy", "mine"),
            (CapabilityResource::Application, "shop-web", "mine-too"),
            (CapabilityResource::Compose, "shop", "stack"),
            (CapabilityResource::Database, "orders", "database"),
        ] {
            match resource {
                CapabilityResource::Application => owners.applications.add(name, id),
                CapabilityResource::Compose => owners.composes.add(name, id),
                _ => owners.databases.add(name, id),
            }
            owners.add(resource, None, "env".to_owned(), id.to_owned());
        }
        owners
    }

    fn owner(labels: &[(&str, &str)]) -> Option<String> {
        let labels = labels.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        owners().owner_of(&labels).map(|owner| owner.service_id.clone())
    }

    #[test]
    fn a_container_belongs_to_the_service_its_labels_name() {
        let folder = "/etc/oxploy/compose/shop/code/deploy";
        assert_eq!(owner(&[(APP_NAME, "shop-web")]).as_deref(), Some("mine-too"));
        assert_eq!(owner(&[(DATABASE_ID, "database")]).as_deref(), Some("database"));
        assert_eq!(owner(&[(LISTENER_OF, "orders")]).as_deref(), Some("database"));
        assert_eq!(owner(&[(STACK, "shop")]).as_deref(), Some("stack"));
        assert_eq!(
            owner(&[(COMPOSE_PROJECT, "shop"), (COMPOSE_FOLDER, folder)]).as_deref(),
            Some("stack")
        );
    }

    #[test]
    fn a_name_alone_gives_no_container_away() {
        assert_eq!(owner(&[]), None);
        assert_eq!(owner(&[("com.oxploy.managed", "true")]), None);
        assert_eq!(
            owner(&[(COMPOSE_PROJECT, "shop"), (COMPOSE_FOLDER, "/srv/compose/shop")]),
            None
        );
        assert_eq!(owner(&[(COMPOSE_PROJECT, "shop-web")]), None);
        assert_eq!(
            owner(&[
                (COMPOSE_PROJECT, "oxploy"),
                (COMPOSE_FOLDER, "/etc/oxploy"),
                (APP_NAME, "oxploy")
            ]),
            None
        );
    }

    #[test]
    fn a_label_left_in_an_image_by_compose_takes_no_container_away() {
        let left = (COMPOSE_PROJECT, "elsewhere");
        assert_eq!(owner(&[left, (APP_NAME, "shop-web")]).as_deref(), Some("mine-too"));
        assert_eq!(owner(&[left, (STACK, "shop")]).as_deref(), Some("stack"));
        assert_eq!(owner(&[left, (DATABASE_ID, "database")]).as_deref(), Some("database"));
    }

    #[test]
    fn two_services_of_one_name_own_nothing_by_it() {
        let mut owners = owners();
        owners.applications.add("shop-web", "another");
        let labels = HashMap::from([(APP_NAME.to_owned(), "shop-web".to_owned())]);
        assert_eq!(owners.owner_of(&labels), None);
    }
}
