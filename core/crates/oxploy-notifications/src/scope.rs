use oxploy_infra::db::entities::{notification, organization, project, server, user};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, EntityTrait,
    PaginatorTrait, QueryFilter, QuerySelect, Statement,
};

use crate::error::NotificationError;
use crate::types::{NotificationEvent, NotificationMessage};

pub async fn restrict(
    db: &DatabaseConnection,
    event: NotificationEvent,
    message: &NotificationMessage,
    channels: &mut Vec<notification::Model>,
) -> Result<(), NotificationError> {
    if channels.is_empty() {
        return Ok(());
    }
    let project = match (&message.project_id, &message.service_id) {
        (Some(project), _) => Some(project.clone()),
        (None, Some(service)) => project_of(db, service).await?,
        (None, None) => None,
    };
    if let Some(organizations) = &message.organization_ids {
        channels.retain(|channel| organizations.contains(&channel.organization_id));
    } else if organization::Entity::find().count(db).await.map_err(|e| database(&e))? > 1 {
        let organizations =
            concerned(db, message, project.as_deref()).await.map_err(|e| database(&e))?;
        channels.retain(|channel| organizations.contains(&channel.organization_id));
    }
    let needs_project = event.is_project_event() || message.service_id.is_some();
    channels.retain(|channel| {
        let Some(chosen) = &channel.project_ids else { return true };
        project.as_ref().map_or(!needs_project, |project| {
            chosen.as_array().is_some_and(|ids| ids.iter().any(|id| id.as_str() == Some(project)))
        })
    });
    if channels.is_empty() {
        tracing::info!(
            event = event.as_str(),
            "no subscribed channel may take this notification: nothing sent"
        );
    }
    Ok(())
}

async fn concerned(
    db: &DatabaseConnection,
    message: &NotificationMessage,
    project_id: Option<&str>,
) -> Result<Vec<String>, DbErr> {
    if let Some(id) = project_id
        && let Some(found) = project::Entity::find_by_id(id).one(db).await?
    {
        return Ok(vec![found.organization_id]);
    }
    if let Some(id) = &message.server_id
        && let Some(found) = server::Entity::find_by_id(id).one(db).await?
    {
        return Ok(vec![found.organization_id]);
    }
    if let Some(owner) = &message.owner_organization_id {
        return Ok(vec![owner.clone()]);
    }
    let admins = user::Entity::find()
        .select_only()
        .column(user::Column::Id)
        .filter(user::Column::Role.eq("admin"))
        .into_tuple::<String>()
        .all(db)
        .await?;
    organization::Entity::find()
        .select_only()
        .column(organization::Column::Id)
        .filter(organization::Column::OwnerId.is_in(admins))
        .into_tuple::<String>()
        .all(db)
        .await
}

fn database(error: &DbErr) -> NotificationError {
    NotificationError::database(error.to_string())
}

async fn project_of(
    db: &DatabaseConnection,
    service_id: &str,
) -> Result<Option<String>, NotificationError> {
    let statement = Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        r#"SELECT e.project_id AS project_id FROM environment e JOIN (
            SELECT "environmentId" FROM application WHERE "applicationId" = $1 OR app_name = $1
            UNION ALL SELECT "environmentId" FROM compose WHERE "composeId" = $1 OR app_name = $1
            UNION ALL SELECT "environmentId" FROM postgres WHERE "postgresId" = $1 OR app_name = $1
            UNION ALL SELECT "environmentId" FROM mysql WHERE "mysqlId" = $1 OR app_name = $1
            UNION ALL SELECT "environmentId" FROM mariadb WHERE "mariadbId" = $1 OR app_name = $1
            UNION ALL SELECT "environmentId" FROM mongo WHERE "mongoId" = $1 OR app_name = $1
            UNION ALL SELECT "environmentId" FROM redis WHERE "redisId" = $1 OR app_name = $1
            UNION ALL SELECT "environmentId" FROM libsql WHERE "libsqlId" = $1 OR app_name = $1
            UNION ALL SELECT "environmentId" FROM engine_database
                WHERE "engineDatabaseId" = $1 OR app_name = $1
            UNION ALL SELECT c."environmentId" FROM compose_service_database d
                JOIN compose c ON c."composeId" = d."composeId" WHERE d."serviceDatabaseId" = $1
        ) s ON s."environmentId" = e."environmentId" LIMIT 1"#,
        [service_id.into()],
    );
    let row = db.query_one(statement).await.map_err(|e| database(&e))?;
    Ok(row.and_then(|row| row.try_get("", "project_id").ok()))
}
