use std::collections::{HashMap, HashSet};
use std::path::Path;

use oxploy_domain::permissions::Action;
use oxploy_infra::databases::{DatabaseRecord, Engine, find_database};
use oxploy_infra::db::entities::enums::ScheduleType;
use oxploy_infra::db::entities::{
    application, backup, compose, compose_service_database, deployment, destination, environment,
    mount, project, schedule, server, volume_backup,
};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

use crate::error::ApiError;
use crate::extractors::AuthUser;

fn not_found(label: &str) -> ApiError {
    ApiError::NotFound(format!("{label} not found"))
}

pub async fn project(
    auth: &AuthUser,
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<project::Model, ApiError> {
    let label = format!("project {project_id}");
    let row = project::Entity::find_by_id(project_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| not_found(&label))?;
    auth.require_org_match(&row.organization_id, &label)?;
    if !auth.can_access_project(&row.project_id) {
        return Err(not_found(&label));
    }
    Ok(row)
}

pub async fn environment(
    auth: &AuthUser,
    db: &DatabaseConnection,
    environment_id: &str,
    action: Action,
) -> Result<environment::Model, ApiError> {
    let label = format!("environment {environment_id}");
    let row = environment::Entity::find_by_id(environment_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| not_found(&label))?;
    project(auth, db, &row.project_id).await.map_err(|_| not_found(&label))?;
    auth.require_environment_access(&row.environment_id, action)?;
    Ok(row)
}

pub async fn service(
    auth: &AuthUser,
    db: &DatabaseConnection,
    environment_id: &str,
    service_id: &str,
    action: Action,
    label: &str,
) -> Result<(), ApiError> {
    auth.require_env_and_service_access(db, environment_id, service_id, action, label).await
}

pub async fn application(
    auth: &AuthUser,
    db: &DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<application::Model, ApiError> {
    let label = format!("application {id}");
    let row = application::Entity::find_by_id(id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| not_found(&label))?;
    service(auth, db, &row.environment_id, &row.application_id, action, &label).await?;
    Ok(row)
}

pub async fn compose(
    auth: &AuthUser,
    db: &DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<compose::Model, ApiError> {
    let label = format!("compose {id}");
    let row = compose::Entity::find_by_id(id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| not_found(&label))?;
    service(auth, db, &row.environment_id, &row.compose_id, action, &label).await?;
    Ok(row)
}

pub async fn database(
    auth: &AuthUser,
    db: &DatabaseConnection,
    engine: Engine,
    id: &str,
    action: Action,
) -> Result<DatabaseRecord, ApiError> {
    let label = format!("{} {id}", engine.slug());
    let row = find_database(db, engine, id).await?.ok_or_else(|| not_found(&label))?;
    service(auth, db, &row.environment_id, &row.id, action, &label).await?;
    Ok(row)
}

pub async fn any_service(
    auth: &AuthUser,
    db: &DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<(), ApiError> {
    if application::Entity::find_by_id(id.to_owned()).one(db).await?.is_some() {
        return application(auth, db, id, action).await.map(drop);
    }
    if compose::Entity::find_by_id(id.to_owned()).one(db).await?.is_some() {
        return compose(auth, db, id, action).await.map(drop);
    }
    for engine in Engine::ALL {
        if find_database(db, engine, id).await?.is_some() {
            return database(auth, db, engine, id, action).await.map(drop);
        }
    }
    Err(not_found(&format!("service {id}")))
}

pub async fn service_database(
    auth: &AuthUser,
    db: &DatabaseConnection,
    service_database_id: &str,
    action: Action,
) -> Result<(), ApiError> {
    let label = format!("service database {service_database_id}");
    let row = compose_service_database::Entity::find_by_id(service_database_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| not_found(&label))?;
    compose(auth, db, &row.compose_id, action).await.map(drop).map_err(|error| match error {
        ApiError::NotFound(_) => not_found(&label),
        other => other,
    })
}

pub async fn server(
    auth: &AuthUser,
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<server::Model, ApiError> {
    let label = format!("server {server_id}");
    let row = server::Entity::find_by_id(server_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| not_found(&label))?;
    auth.require_org_match(&row.organization_id, &label)?;
    if !auth.can_access_server(&row.server_id) {
        return Err(not_found(&label));
    }
    Ok(row)
}

pub async fn destination(
    auth: &AuthUser,
    db: &DatabaseConnection,
    destination_id: &str,
) -> Result<destination::Model, ApiError> {
    let label = format!("destination {destination_id}");
    let row = destination::Entity::find_by_id(destination_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| not_found(&label))?;
    auth.require_org_match(&row.organization_id, &label)?;
    Ok(row)
}

pub struct Visible {
    services: Option<HashSet<String>>,
    servers: Option<HashSet<String>>,
}

impl Visible {
    pub async fn load(auth: &AuthUser, db: &DatabaseConnection) -> Result<Self, ApiError> {
        let restricted =
            auth.organization_id().is_some() || auth.auth_context().resource_access.is_some();
        if !restricted {
            return Ok(Self { services: None, servers: None });
        }
        let environments = auth.allowed_environment_ids(db).await?;
        let mut services = super::resources::service_ids(db, environments.as_ref()).await?;
        services.retain(|id| auth.can_access_service(id));
        let services: HashSet<String> = match compose_service_database::Entity::find()
            .filter(compose_service_database::Column::ComposeId.is_in(services.iter().cloned()))
            .all(db)
            .await
        {
            Ok(rows) => services
                .into_iter()
                .chain(rows.into_iter().map(|r| r.service_database_id))
                .collect(),
            Err(error) => return Err(error.into()),
        };
        let mut query = server::Entity::find();
        if let Some(org) = auth.organization_id() {
            query = query.filter(server::Column::OrganizationId.eq(org));
        }
        let servers = query
            .all(db)
            .await?
            .into_iter()
            .map(|s| s.server_id)
            .filter(|id| auth.key_limit().is_none() && auth.can_access_server(id))
            .collect();
        Ok(Self { services: Some(services), servers: Some(servers) })
    }

    pub fn service(&self, id: &str) -> bool {
        self.services.as_ref().is_none_or(|ids| ids.contains(id))
    }

    pub fn server(&self, id: &str) -> bool {
        self.servers.as_ref().is_none_or(|ids| ids.contains(id))
    }

    pub fn unrestricted(&self) -> bool {
        self.services.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    Service(String),
    ServiceDatabase(String),
    Server(String),
    Platform,
}

pub fn instance_wide(auth: &AuthUser) -> bool {
    auth.key_limit().is_none()
        && (auth.is_platform_admin()
            || (auth.organization_id().is_none() && auth.auth_context().resource_access.is_none()))
}

impl Owner {
    pub async fn require(
        &self,
        auth: &AuthUser,
        db: &DatabaseConnection,
        action: Action,
        label: &str,
    ) -> Result<(), ApiError> {
        let outcome = match self {
            Self::Service(id) => any_service(auth, db, id, action).await,
            Self::ServiceDatabase(id) => service_database(auth, db, id, action).await,
            Self::Server(id) => server(auth, db, id).await.map(drop),
            Self::Platform if instance_wide(auth) => Ok(()),
            Self::Platform => Err(not_found(label)),
        };
        outcome.map_err(|error| match error {
            ApiError::NotFound(_) => not_found(label),
            other => other,
        })
    }

    pub fn visible(&self, auth: &AuthUser, visible: &Visible) -> bool {
        match self {
            Self::Service(id) | Self::ServiceDatabase(id) => visible.service(id),
            Self::Server(id) => visible.server(id),
            Self::Platform => instance_wide(auth),
        }
    }
}

fn first_service(ids: &[&Option<String>]) -> Option<Owner> {
    ids.iter().find_map(|id| id.as_deref()).map(|id| Owner::Service(id.to_owned()))
}

pub fn backup_owner(row: &backup::Model) -> Owner {
    if let Some(id) = &row.service_database_id {
        return Owner::ServiceDatabase(id.clone());
    }
    first_service(&[
        &row.postgres_id,
        &row.mysql_id,
        &row.mariadb_id,
        &row.mongo_id,
        &row.libsql_id,
        &row.engine_database_id,
        &row.compose_id,
    ])
    .unwrap_or(Owner::Platform)
}

pub fn volume_backup_owner(row: &volume_backup::Model) -> Owner {
    first_service(&[
        &row.application_id,
        &row.compose_id,
        &row.postgres_id,
        &row.mysql_id,
        &row.mariadb_id,
        &row.mongo_id,
        &row.redis_id,
        &row.libsql_id,
    ])
    .unwrap_or(Owner::Platform)
}

pub fn schedule_owner(row: &schedule::Model) -> Owner {
    if row.schedule_type == ScheduleType::LocalServer {
        return Owner::Platform;
    }
    first_service(&[&row.application_id, &row.compose_id])
        .or_else(|| row.server_id.clone().map(Owner::Server))
        .unwrap_or(Owner::Platform)
}

pub fn mount_owner(row: &mount::Model) -> Owner {
    first_service(&[
        &row.application_id,
        &row.compose_id,
        &row.postgres_id,
        &row.mysql_id,
        &row.mariadb_id,
        &row.mongo_id,
        &row.redis_id,
        &row.libsql_id,
        &row.engine_database_id,
    ])
    .unwrap_or(Owner::Platform)
}

pub struct DeploymentOwners {
    backups: HashMap<String, Owner>,
    volume_backups: HashMap<String, Owner>,
    schedules: HashMap<String, Owner>,
    parents: HashMap<String, deployment::Model>,
}

impl DeploymentOwners {
    pub async fn load(
        db: &DatabaseConnection,
        rows: &[deployment::Model],
    ) -> Result<Self, ApiError> {
        let parent_ids: Vec<String> =
            rows.iter().filter_map(|row| row.parent_deployment_id.clone()).collect();
        let parents = if parent_ids.is_empty() {
            HashMap::new()
        } else {
            deployment::Entity::find()
                .filter(deployment::Column::DeploymentId.is_in(parent_ids))
                .all(db)
                .await?
                .into_iter()
                .map(|row| (row.deployment_id.clone(), row))
                .collect()
        };
        Ok(Self {
            backups: backup::Entity::find()
                .all(db)
                .await?
                .into_iter()
                .map(|row| (row.backup_id.clone(), backup_owner(&row)))
                .collect(),
            volume_backups: volume_backup::Entity::find()
                .all(db)
                .await?
                .into_iter()
                .map(|row| (row.volume_backup_id.clone(), volume_backup_owner(&row)))
                .collect(),
            schedules: schedule::Entity::find()
                .all(db)
                .await?
                .into_iter()
                .map(|row| (row.schedule_id.clone(), schedule_owner(&row)))
                .collect(),
            parents,
        })
    }

    pub fn owner(&self, row: &deployment::Model) -> Owner {
        let row =
            row.parent_deployment_id.as_ref().and_then(|id| self.parents.get(id)).unwrap_or(row);
        if let Some(owner) = first_service(&[&row.application_id, &row.compose_id]) {
            return owner;
        }
        let named = row
            .volume_backup_id
            .as_ref()
            .and_then(|id| self.volume_backups.get(id))
            .or_else(|| row.backup_id.as_ref().and_then(|id| self.backups.get(id)))
            .or_else(|| row.schedule_id.as_ref().and_then(|id| self.schedules.get(id)));
        if let Some(owner) = named {
            return owner.clone();
        }
        if let Some(owner) = self.owner_of_log(&row.log_path) {
            return owner;
        }
        row.server_id.clone().map_or(Owner::Platform, Owner::Server)
    }

    fn owner_of_log(&self, log_path: &str) -> Option<Owner> {
        let path = Path::new(log_path);
        let stem = path.file_stem()?.to_str()?;
        let folder = path.parent()?.file_name()?.to_str()?;
        match folder {
            "backups" | "restores" => {
                return self.backups.get(stem).or_else(|| self.volume_backups.get(stem)).cloned();
            }
            "logs" => {
                return stem
                    .strip_prefix("schedule-")
                    .and_then(|id| self.schedules.get(id))
                    .cloned();
            }
            _ => {}
        }
        Engine::ALL.iter().find_map(|engine| {
            let rest = folder.strip_prefix(engine.slug())?.strip_prefix('-')?;
            let id = rest.strip_prefix("import-").unwrap_or(rest);
            Some(Owner::Service(id.to_owned()))
        })
    }
}

pub async fn deployment(
    auth: &AuthUser,
    db: &DatabaseConnection,
    id: &str,
    action: Action,
) -> Result<deployment::Model, ApiError> {
    let label = format!("deployment {id}");
    let row = deployment::Entity::find_by_id(id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| not_found(&label))?;
    let owners = DeploymentOwners::load(db, std::slice::from_ref(&row)).await?;
    owners.owner(&row).require(auth, db, action, &label).await?;
    Ok(row)
}
