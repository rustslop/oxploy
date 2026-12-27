use crate::error::ApiError;
use crate::extractors::AuthUser;
use oxploy_domain::permissions::Action;
use oxploy_infra::db::entities::{
    application, compose, deployment, organization, registry, server,
};
use oxploy_infra::db::entities::{environment, project};
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter};

fn absent(label: &str) -> ApiError {
    ApiError::NotFound(format!("{label} not found"))
}

pub fn sees_org(auth: &AuthUser, organization_id: Option<&str>) -> bool {
    match (auth.organization_id(), organization_id) {
        (Some(caller), Some(owner)) => caller == owner,
        (None, _) | (Some(_), None) => auth.is_platform_admin(),
    }
}

pub fn require_org(
    auth: &AuthUser,
    organization_id: Option<&str>,
    label: &str,
) -> Result<(), ApiError> {
    if sees_org(auth, organization_id) { Ok(()) } else { Err(absent(label)) }
}

pub async fn target_org(
    auth: &AuthUser,
    db: &DatabaseConnection,
    requested: Option<&str>,
) -> Result<String, ApiError> {
    match requested.map(str::trim).filter(|id| !id.is_empty() && *id != "default") {
        Some(id) => {
            if !auth.is_platform_admin() {
                require_org(auth, Some(id), "organization")?;
            }
            Ok(id.to_owned())
        }
        None => Ok(auth.resolve_organization_id(db).await),
    }
}

pub fn is_unrestricted(auth: &AuthUser) -> bool {
    auth.auth_context().resource_access.as_ref().is_none_or(|a| {
        a.projects_unrestricted && a.environments_unrestricted && a.services_unrestricted
    })
}

pub async fn is_operator(auth: &AuthUser, db: &DatabaseConnection) -> Result<bool, ApiError> {
    if auth.is_platform_admin() {
        return Ok(true);
    }
    Ok(is_unrestricted(auth) && organization::Entity::find().count(db).await? <= 1)
}

pub async fn require_instance_admin(
    auth: &AuthUser,
    db: &DatabaseConnection,
) -> Result<(), ApiError> {
    auth.require_admin()?;
    require_operator(auth, db).await
}

pub async fn require_operator(auth: &AuthUser, db: &DatabaseConnection) -> Result<(), ApiError> {
    if is_operator(auth, db).await? {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "this reaches every organization on the instance: a platform admin is required".to_owned(),
    ))
}

pub async fn require_project(
    auth: &AuthUser,
    db: &DatabaseConnection,
    project_id: &str,
) -> Result<project::Model, ApiError> {
    let row = project::Entity::find_by_id(project_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| absent("project"))?;
    auth.require_org_match(&row.organization_id, "project")?;
    if !auth.can_access_project(project_id) {
        return Err(absent("project"));
    }
    Ok(row)
}

pub async fn require_target_environment(
    auth: &AuthUser,
    db: &DatabaseConnection,
    environment_id: &str,
    action: Action,
) -> Result<(), ApiError> {
    let row = environment::Entity::find_by_id(environment_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| absent("environment"))?;
    require_project(auth, db, &row.project_id).await?;
    auth.require_environment_access(environment_id, action)
}

pub async fn require_application(
    auth: &AuthUser,
    db: &DatabaseConnection,
    application_id: &str,
    action: Action,
) -> Result<(), ApiError> {
    let row = application::Entity::find_by_id(application_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| absent("application"))?;
    auth.require_env_and_service_access(
        db,
        &row.environment_id,
        application_id,
        action,
        "application",
    )
    .await
}

pub async fn require_compose(
    auth: &AuthUser,
    db: &DatabaseConnection,
    compose_id: &str,
    action: Action,
) -> Result<(), ApiError> {
    let row = compose::Entity::find_by_id(compose_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| absent("compose"))?;
    auth.require_env_and_service_access(db, &row.environment_id, compose_id, action, "compose")
        .await
}

pub async fn require_server(
    auth: &AuthUser,
    db: &DatabaseConnection,
    server_id: &str,
) -> Result<(), ApiError> {
    let row = server::Entity::find_by_id(server_id.to_owned())
        .one(db)
        .await?
        .ok_or_else(|| absent("server"))?;
    auth.require_org_match(&row.organization_id, "server")?;
    if !auth.can_access_server(server_id) {
        return Err(absent("server"));
    }
    Ok(())
}

pub fn named_server(server_id: Option<&str>) -> Option<&str> {
    server_id.map(str::trim).filter(|id| !id.is_empty() && *id != "local")
}

pub async fn require_named_server(
    auth: &AuthUser,
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> Result<(), ApiError> {
    if let Some(id) = named_server(server_id)
        && server::Entity::find_by_id(id).one(db).await?.is_some()
    {
        require_server(auth, db, id).await?;
    }
    Ok(())
}

pub async fn require_registry(
    auth: &AuthUser,
    db: &DatabaseConnection,
    registry_id: Option<&str>,
) -> Result<(), ApiError> {
    if let Some(id) = registry_id.filter(|id| !id.is_empty())
        && let Some(row) = registry::Entity::find_by_id(id).one(db).await?
    {
        require_org(auth, Some(&row.organization_id), "registry")?;
    }
    Ok(())
}

pub async fn require_host(
    auth: &AuthUser,
    db: &DatabaseConnection,
    server_id: Option<&str>,
) -> Result<(), ApiError> {
    let Some(server_id) = named_server(server_id) else {
        return require_operator(auth, db).await;
    };
    require_server(auth, db, server_id).await?;
    if auth.is_platform_admin() || is_unrestricted(auth) {
        return Ok(());
    }
    Err(ApiError::Forbidden(
        "this reaches every service on the server, past your project scope".to_owned(),
    ))
}

pub async fn require_deployment(
    auth: &AuthUser,
    db: &DatabaseConnection,
    row: &deployment::Model,
    action: Action,
) -> Result<(), ApiError> {
    if let Some(id) = row.application_id.as_deref() {
        require_application(auth, db, id, action).await
    } else if let Some(id) = row.compose_id.as_deref() {
        require_compose(auth, db, id, action).await
    } else if let Some(id) = named_server(row.server_id.as_deref()) {
        require_server(auth, db, id).await
    } else {
        require_operator(auth, db).await
    }
}

pub async fn visible_users(
    auth: &AuthUser,
    db: &DatabaseConnection,
) -> Result<Option<std::collections::BTreeSet<String>>, ApiError> {
    use oxploy_infra::db::entities::member;
    if auth.is_platform_admin() {
        return Ok(None);
    }
    let mut ids = std::collections::BTreeSet::from([auth.user_id()]);
    if let Some(organization_id) = auth.organization_id() {
        let members = member::Entity::find()
            .filter(member::Column::OrganizationId.eq(organization_id))
            .all(db)
            .await?;
        ids.extend(members.into_iter().map(|member| member.user_id));
    }
    Ok(Some(ids))
}
