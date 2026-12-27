//! Which organization may route a host name.

use oxploy_domain::managed_dns::normalize_host;
use oxploy_infra::db::entities::{
    application, compose, domain, environment, forward_auth_settings, organization, project,
    status_page, web_server_settings,
};
use sea_orm::sea_query::{Expr, Func};
use sea_orm::{ColumnTrait, ConnectionTrait, DbErr, EntityTrait, PaginatorTrait, QueryFilter};

/// Why an organization may not route a host name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum HostTaken {
    /// The panel or an auth service answers there.
    #[error("this host name belongs to the panel of this instance")]
    Panel,
    /// A domain or a status page of another organization has it.
    #[error("this host name is already used by another organization on this instance")]
    OtherOrganization,
}

/// The organization of the project `environment_id` is in.
///
/// # Errors
///
/// A [`DbErr`] when the rows cannot be read.
pub async fn organization_of_environment<C: ConnectionTrait>(
    db: &C,
    environment_id: &str,
) -> Result<Option<String>, DbErr> {
    let Some(environment) =
        environment::Entity::find_by_id(environment_id.to_owned()).one(db).await?
    else {
        return Ok(None);
    };
    organization_of_project(db, &environment.project_id).await
}

async fn organization_of_project<C: ConnectionTrait>(
    db: &C,
    project_id: &str,
) -> Result<Option<String>, DbErr> {
    let project = project::Entity::find_by_id(project_id.to_owned()).one(db).await?;
    Ok(project.map(|project| project.organization_id))
}

/// The organization of the application or the compose that a domain routes to.
///
/// # Errors
///
/// A [`DbErr`] when the rows cannot be read.
pub async fn organization_of_target<C: ConnectionTrait>(
    db: &C,
    application_id: Option<&str>,
    compose_id: Option<&str>,
) -> Result<Option<String>, DbErr> {
    let environment_id = if let Some(id) = application_id {
        application::Entity::find_by_id(id.to_owned()).one(db).await?.map(|row| row.environment_id)
    } else if let Some(id) = compose_id {
        compose::Entity::find_by_id(id.to_owned()).one(db).await?.map(|row| row.environment_id)
    } else {
        None
    };
    match environment_id {
        Some(id) => organization_of_environment(db, &id).await,
        None => Ok(None),
    }
}

/// Why `organization_id` may not route `host`, or `None` when it may. An
/// instance with one organization has nobody to protect a name from.
///
/// # Errors
///
/// A [`DbErr`] when the rows cannot be read.
pub async fn host_taken<C: ConnectionTrait>(
    db: &C,
    host: &str,
    organization_id: &str,
) -> Result<Option<HostTaken>, DbErr> {
    let host = normalize_host(host);
    if host.is_empty() || organization::Entity::find().count(db).await? < 2 {
        return Ok(None);
    }
    let settings = web_server_settings::Entity::find_by_id("default".to_owned()).one(db).await?;
    let panel = crate::proxy_routes::panel_serving_of(settings.as_ref()).addresses;
    let auth = forward_auth_settings::Entity::find().all(db).await?;
    let reserved = panel.into_iter().chain(auth.into_iter().map(|row| row.auth_domain));
    if reserved.into_iter().any(|name| normalize_host(&name) == host) {
        return Ok(Some(HostTaken::Panel));
    }
    let same_name =
        Expr::expr(Func::lower(Expr::col((domain::Entity, domain::Column::Host)))).eq(host.clone());
    for row in domain::Entity::find().filter(same_name).all(db).await? {
        let owner =
            organization_of_target(db, row.application_id.as_deref(), row.compose_id.as_deref())
                .await?;
        if owner.is_some_and(|owner| owner != organization_id) {
            return Ok(Some(HostTaken::OtherOrganization));
        }
    }
    let pages = status_page::Entity::find().filter(status_page::Column::Domain.eq(host));
    for page in pages.all(db).await? {
        let owner = organization_of_project(db, &page.project_id).await?;
        if owner.is_some_and(|owner| owner != organization_id) {
            return Ok(Some(HostTaken::OtherOrganization));
        }
    }
    Ok(None)
}
