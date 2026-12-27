use std::collections::{BTreeMap, HashSet};
use std::str::FromStr;

use oxploy_auth::AuthContext;
use oxploy_domain::id::{ApplicationId, EnvironmentId, ProjectId};
use oxploy_domain::permissions::{AccessTier, ResourceAccess};
use oxploy_infra::db::entities::{api_key, environment, project};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, Statement};

use crate::error::ApiError;

#[derive(Debug, Clone, Default)]
pub struct KeyLimit {
    pub full_projects: HashSet<String>,
    pub full_environments: HashSet<String>,
    pub visible_projects: HashSet<String>,
    pub visible_environments: HashSet<String>,
    pub services: HashSet<String>,
    pub service_environments: BTreeMap<String, String>,
}

pub const SERVICES: &str = r#"
    SELECT "applicationId" AS id, "environmentId" AS env FROM application
    UNION ALL SELECT "composeId", "environmentId" FROM compose
    UNION ALL SELECT "postgresId", "environmentId" FROM postgres
    UNION ALL SELECT "mysqlId", "environmentId" FROM mysql
    UNION ALL SELECT "mariadbId", "environmentId" FROM mariadb
    UNION ALL SELECT "mongoId", "environmentId" FROM mongo
    UNION ALL SELECT "redisId", "environmentId" FROM redis
    UNION ALL SELECT "libsqlId", "environmentId" FROM libsql
    UNION ALL SELECT "engineDatabaseId", "environmentId" FROM engine_database
    UNION ALL SELECT d."serviceDatabaseId", c."environmentId" FROM compose_service_database d
        JOIN compose c ON c."composeId" = d."composeId"
"#;

pub async fn all_services(db: &DatabaseConnection) -> Result<Vec<(String, String)>, ApiError> {
    let statement = Statement::from_string(DatabaseBackend::Postgres, SERVICES);
    let rows = db.query_all(statement).await?;
    rows.into_iter()
        .map(|row| Ok((row.try_get("", "id")?, row.try_get("", "env")?)))
        .collect::<Result<_, sea_orm::DbErr>>()
        .map_err(Into::into)
}

fn listed(value: Option<&serde_json::Value>) -> HashSet<String> {
    value
        .and_then(|value| serde_json::from_value::<Vec<String>>(value.clone()).ok())
        .unwrap_or_default()
        .into_iter()
        .collect()
}

pub async fn apply(
    db: &DatabaseConnection,
    key: &api_key::Model,
    ctx: &mut AuthContext,
) -> Result<Option<KeyLimit>, ApiError> {
    if key.limit_projects.is_none() && key.limit_services.is_none() {
        return Ok(None);
    }
    let projects = listed(key.limit_projects.as_ref());
    let services = listed(key.limit_services.as_ref());
    let owner = ctx.resource_access.take();
    let organization = ctx.organization_id.as_ref().map(ToString::to_string);

    let reachable: HashSet<String> = project::Entity::find()
        .all(db)
        .await?
        .into_iter()
        .filter(|p| organization.as_ref().is_none_or(|org| *org == p.organization_id))
        .map(|p| p.project_id)
        .filter(|id| owner.as_ref().is_none_or(|owner| owner.allows_project(id)))
        .collect();
    let environments: BTreeMap<String, String> = environment::Entity::find()
        .all(db)
        .await?
        .into_iter()
        .filter(|e| reachable.contains(&e.project_id))
        .filter(|e| owner.as_ref().is_none_or(|o| o.allows_environment(&e.environment_id)))
        .map(|e| (e.environment_id, e.project_id))
        .collect();

    let mut limit = KeyLimit {
        full_projects: reachable.intersection(&projects).cloned().collect(),
        ..KeyLimit::default()
    };
    limit.full_environments = environments
        .iter()
        .filter(|(_, project)| limit.full_projects.contains(*project))
        .map(|(env, _)| env.clone())
        .collect();
    for (id, env) in all_services(db).await? {
        let wanted = limit.full_environments.contains(&id)
            || limit.full_environments.contains(&env)
            || services.contains(&id);
        if wanted
            && environments.contains_key(&env)
            && owner.as_ref().is_none_or(|owner| owner.allows_service(&id))
        {
            limit.services.insert(id.clone());
            limit.service_environments.insert(id, env);
        }
    }
    limit.visible_environments = limit.full_environments.clone();
    limit.visible_environments.extend(limit.service_environments.values().cloned());
    limit.visible_projects = limit.full_projects.clone();
    limit
        .visible_projects
        .extend(limit.visible_environments.iter().filter_map(|env| environments.get(env).cloned()));

    let tiers: BTreeMap<String, AccessTier> = owner.as_ref().map_or_else(BTreeMap::new, |owner| {
        owner
            .environment_access_tiers
            .iter()
            .filter(|(env, _)| limit.visible_environments.contains(*env))
            .map(|(env, tier)| (env.clone(), *tier))
            .collect()
    });
    ctx.resource_access = Some(ResourceAccess {
        accessed_projects: parsed(&limit.visible_projects, ProjectId::from_str),
        accessed_environments: parsed(&limit.visible_environments, EnvironmentId::from_str),
        accessed_services: parsed(&limit.services, ApplicationId::from_str),
        accessed_servers: owner.as_ref().and_then(|o| o.accessed_servers.clone()),
        accessed_git_providers: owner.as_ref().and_then(|o| o.accessed_git_providers.clone()),
        environment_access_tiers: tiers,
        projects_unrestricted: false,
        environments_unrestricted: false,
        services_unrestricted: false,
    });
    ctx.is_platform_admin = false;
    Ok(Some(limit))
}

fn parsed<T, E>(ids: &HashSet<String>, parse: fn(&str) -> Result<T, E>) -> Vec<T> {
    ids.iter().filter_map(|id| parse(id).ok()).collect()
}
