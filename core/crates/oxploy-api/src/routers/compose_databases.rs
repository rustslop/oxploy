//! The database services of a compose, and the backup one request schedules
//! for one of them (P06.S05, TPL-008).
//!
//! A compose file declares its databases by the images of its services. `GET
//! /compose/{id}/databases` finds them in the file a deploy would deploy,
//! records them with the credentials their environment names, and lists them
//! with the scheduled backup each has. `POST
//! /compose/{id}/databases/{service}/backup` schedules that backup: a `backup`
//! row like the one a managed database has, which its schedule runs on the
//! server of the compose.

#![allow(missing_docs)]

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use garde::Validate;
use oxploy_domain::compose::service_database::{
    ServiceDatabase, ServiceDatabaseEngine, detect_service_databases,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::backup;
use oxploy_infra::db::entities::compose;
use oxploy_infra::db::entities::compose_service_database;
use oxploy_infra::db::entities::enums::{BackupType, DatabaseType};
use oxploy_infra::db::services::core::{
    find_compose_by_id, find_service_databases_by_compose, upsert_service_database,
};
use oxploy_infra::db::services::infra::find_destination_by_id;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, TransactionTrait};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// The schedule a backup gets when the request names none: every day at
/// midnight, in the timezone of the instance, as the scheduler reads a cron.
const DEFAULT_SCHEDULE: &str = "0 0 * * *";

/// A database service of a compose.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ServiceDatabaseResponse {
    /// The id of the recorded database, which its scheduled backup names.
    pub id: String,
    /// The key of the service in the compose file, as written.
    pub service: String,
    /// The engine that dumps it: `postgres`, `mysql`, `mariadb` or `mongo`.
    pub engine: String,
    /// The image as the file names it.
    pub image: String,
    /// The database a dump reads, when the file or its image names one.
    pub database: Option<String>,
    /// The user a dump runs as, when the file or its image names one.
    pub user: Option<String>,
    /// Whether the password the file names for that user could be read. The
    /// password itself is not in the answer.
    pub password_known: bool,
    /// The scheduled backup of the database, when it has one.
    pub backup_id: Option<String>,
}

/// The body of `POST /compose/{id}/databases/{service}/backup`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ScheduleServiceDatabaseBackupRequest {
    /// The S3 destination the backups go to.
    #[garde(length(min = 1, max = 255))]
    pub destination_id: String,
    /// A cron expression. Blank or absent is every day at midnight.
    #[garde(length(max = 255))]
    pub schedule: Option<String>,
    /// How many backups to keep. Absent keeps every one.
    #[garde(skip)]
    pub keep_latest_count: Option<i32>,
    /// The database to dump, when the compose file names none for the service.
    #[garde(length(max = 255))]
    pub database: Option<String>,
}

/// What `POST /compose/{id}/databases/{service}/backup` answers.
#[derive(Debug, Serialize)]
pub struct ScheduledServiceBackupResponse {
    /// The backup that is scheduled: the one this request made, or the one
    /// the database had already.
    pub backup: super::backup::BackupResponse,
    /// Whether this request made the backup. It answers `201` when it did and
    /// `200` when one was scheduled already.
    pub created: bool,
    /// The database the backup dumps.
    pub database: ServiceDatabaseResponse,
}

/// The database services of the file a deploy of `compose` would deploy, with
/// the variables their environment refers to read from the stored environment
/// of the compose, which is where a template deploy keeps the credentials it
/// generated.
///
/// A file that does not parse is a `422` on `compose_file`: what it declares
/// cannot be read.
async fn detect(
    state: &AppState,
    compose: &compose::Model,
) -> Result<Vec<ServiceDatabase>, ApiError> {
    let source = super::compose::deployable_compose(state, compose).await?;
    let spec = oxploy_domain::compose::parse_compose(&source).map_err(|e| {
        super::field_validation_error(
            "compose_file",
            format!("the compose file cannot be read for the databases it declares: {e}"),
        )
    })?;
    let mut variables = HashMap::new();
    for (key, value) in
        oxploy_domain::env::parse_stored_env(compose.env.as_deref().unwrap_or_default())
    {
        variables.insert(key, super::compose::plain_env_value(state, &value)?);
    }
    Ok(detect_service_databases(&spec, &|name| variables.get(name).cloned()))
}

/// Record every database in `detected` for the compose, inside `tx`, with the
/// password of each stored as the platform stores a secret, and answer the
/// rows of the compose as they stand then, by service name.
async fn record(
    tx: &sea_orm::DatabaseTransaction,
    state: &AppState,
    compose_id: &str,
    detected: &[ServiceDatabase],
) -> Result<HashMap<String, compose_service_database::Model>, ApiError> {
    for database in detected {
        let password = match database.password.as_deref() {
            Some(password) => {
                Some(crate::crypto::encrypt_value(state.encryption_key.as_deref(), password)?)
            }
            None => None,
        };
        upsert_service_database(tx, compose_id, database, password).await?;
    }
    let rows = find_service_databases_by_compose(tx, compose_id).await?;
    Ok(rows.into_iter().map(|row| (row.service_name.clone(), row)).collect())
}

/// The id of the first backup scheduled for each recorded database of `ids`.
async fn scheduled_backup_ids(
    state: &AppState,
    ids: &[String],
) -> Result<HashMap<String, String>, ApiError> {
    let mut by_database = HashMap::new();
    if ids.is_empty() {
        return Ok(by_database);
    }
    let rows = backup::Entity::find()
        .filter(backup::Column::ServiceDatabaseId.is_in(ids.iter().cloned()))
        .order_by_asc(backup::Column::BackupId)
        .all(&state.db)
        .await?;
    for row in rows {
        if let Some(id) = row.service_database_id {
            by_database.entry(id).or_insert(row.backup_id);
        }
    }
    Ok(by_database)
}

/// What the routes answer for the detected `database`, as its row `row` stands.
fn response(
    database: &ServiceDatabase,
    row: &compose_service_database::Model,
    backup_id: Option<String>,
) -> ServiceDatabaseResponse {
    ServiceDatabaseResponse {
        id: row.service_database_id.clone(),
        service: database.service.clone(),
        engine: row.engine.clone(),
        image: row.image.clone(),
        database: row.database_name.clone(),
        user: row.database_user.clone(),
        password_known: row.database_password.is_some(),
        backup_id,
    }
}

/// The `backup` row's type of the engine that dumps a database service.
fn database_type(engine: ServiceDatabaseEngine) -> DatabaseType {
    match engine {
        ServiceDatabaseEngine::Postgres => DatabaseType::Postgres,
        ServiceDatabaseEngine::Mysql => DatabaseType::Mysql,
        ServiceDatabaseEngine::Mariadb => DatabaseType::Mariadb,
        ServiceDatabaseEngine::Mongo => DatabaseType::Mongo,
    }
}

/// The `404` for a service that runs no database image: it names the services
/// of the compose that do.
fn not_a_database(
    compose: &compose::Model,
    service: &str,
    detected: &[ServiceDatabase],
) -> ApiError {
    let hint = if detected.is_empty() {
        "the compose file declares no database service".to_owned()
    } else {
        let services = detected
            .iter()
            .map(|database| database.service.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        format!("its database services are {services}")
    };
    ApiError::NotFound(format!(
        "service {service} of compose {} is no database: {hint}",
        compose.app_name
    ))
}

/// List the database services of a compose (TPL-008), recording them.
#[instrument(skip_all, fields(compose_id = %id))]
#[utoipa::path(
    get,
    path = "/compose/{id}/databases",
    operation_id = "compose_databases_list_service_databases",
    tag = "compose_databases",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<ServiceDatabaseResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_service_databases(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<ServiceDatabaseResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let compose = find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let detected = detect(&state, &compose).await?;
    let tx = state.db.begin().await?;
    let rows = record(&tx, &state, &compose.compose_id, &detected).await?;
    tx.commit().await?;
    let backups = scheduled_backup_ids(
        &state,
        &rows.values().map(|row| row.service_database_id.clone()).collect::<Vec<_>>(),
    )
    .await?;
    let listed = detected
        .iter()
        .filter_map(|database| {
            let row = rows.get(&database.service)?;
            let backup_id = backups.get(&row.service_database_id).cloned();
            Some(response(database, row, backup_id))
        })
        .collect();
    Ok(Json(listed))
}

/// Schedule the backup of one database service of a compose (TPL-008).
///
/// POST /compose/{id}/databases/{service}/backup
///
/// The database is read from the file a deploy would deploy and recorded,
/// and a `backup` row is made for it: of its engine, linked to the compose
/// and to the recorded database, enabled, on the schedule given or the daily
/// default. Its cron is registered, so the scheduler runs it as it runs the
/// backup of a managed database, with the credentials the record holds. A
/// database that has a scheduled backup already answers that one, and makes
/// no second.
#[instrument(skip_all, fields(compose_id = %id, service = %service))]
#[utoipa::path(
    post,
    path = "/compose/{id}/databases/{service}/backup",
    operation_id = "compose_databases_schedule_service_database_backup",
    tag = "compose_databases",
    params(("id" = String, Path), ("service" = String, Path)),
    request_body = ScheduleServiceDatabaseBackupRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn schedule_service_database_backup(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, service)): Path<(String, String)>,
    Json(body): Json<ScheduleServiceDatabaseBackupRequest>,
) -> Result<(StatusCode, Json<ScheduledServiceBackupResponse>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::Backup)?;
    body.validate()?;
    super::compose::validate_service_name(&service)?;
    let compose = find_compose_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;

    let detected = detect(&state, &compose).await?;
    let database_service = detected
        .iter()
        .find(|database| database.service == service)
        .ok_or_else(|| not_a_database(&compose, &service, &detected))?;
    let database = body
        .database
        .as_deref()
        .map(str::trim)
        .filter(|database| !database.is_empty())
        .map(str::to_owned)
        .or_else(|| database_service.database.clone())
        .ok_or_else(|| {
            super::field_validation_error(
                "database",
                format!(
                    "the compose file names no database for the service {service}, which runs the \
                     {} image: pass database to name the one its backup dumps",
                    database_service.engine.slug()
                ),
            )
        })?;
    let schedule = body
        .schedule
        .clone()
        .filter(|schedule| !schedule.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_SCHEDULE.to_owned());
    if let Err(message) = oxploy_jobs::scheduler::validate_cron_expression(&schedule) {
        return Err(ApiError::BadRequest(message));
    }
    let destination =
        find_destination_by_id(&state.db, &body.destination_id).await?.ok_or_else(|| {
            ApiError::NotFound(format!("destination {} not found", body.destination_id))
        })?;

    let tx = state.db.begin().await?;
    let password = match database_service.password.as_deref() {
        Some(password) => {
            Some(crate::crypto::encrypt_value(state.encryption_key.as_deref(), password)?)
        }
        None => None,
    };
    let recorded =
        upsert_service_database(&tx, &compose.compose_id, database_service, password).await?;
    let existing = backup::Entity::find()
        .filter(backup::Column::ServiceDatabaseId.eq(recorded.service_database_id.as_str()))
        .order_by_asc(backup::Column::BackupId)
        .one(&tx)
        .await?;
    let made = existing.is_none();
    let backup = if let Some(backup) = existing {
        backup
    } else {
        use sea_orm::ActiveModelTrait;
        backup::ActiveModel {
            backup_id: sea_orm::Set(ulid::Ulid::new().to_string()),
            app_name: sea_orm::Set(format!("{}-{service}", compose.app_name)),
            schedule: sea_orm::Set(schedule),
            enabled: sea_orm::Set(Some(true)),
            database: sea_orm::Set(database),
            prefix: sea_orm::Set(String::new()),
            service_name: sea_orm::Set(Some(service.clone())),
            destination_id: sea_orm::Set(destination.destination_id.clone()),
            keep_latest_count: sea_orm::Set(body.keep_latest_count),
            backup_type: sea_orm::Set(BackupType::Database),
            database_type: sea_orm::Set(database_type(database_service.engine)),
            compose_id: sea_orm::Set(Some(compose.compose_id.clone())),
            service_database_id: sea_orm::Set(Some(recorded.service_database_id.clone())),
            postgres_id: sea_orm::Set(None),
            mariadb_id: sea_orm::Set(None),
            mysql_id: sea_orm::Set(None),
            mongo_id: sea_orm::Set(None),
            libsql_id: sea_orm::Set(None),
            engine_database_id: sea_orm::Set(None),
            user_id: sea_orm::Set(None),
            metadata: sea_orm::Set(None),
            include_encryption_key: sea_orm::Set(false),
            wal_archiving: sea_orm::Set(false),
            replica_destination_id: sea_orm::Set(None),
            compression_cpu_percentage: sea_orm::Set(None),
            created_at: sea_orm::NotSet,
            last_success_at: sea_orm::Set(None),
            missing_alert_sent_at: sea_orm::Set(None),
        }
        .insert(&tx)
        .await?
    };
    tx.commit().await?;
    if made {
        super::backup::notify_scheduler_backup_upsert(&state, &backup).await;
    }

    let backup_id = made.then(|| backup.backup_id.clone());
    Ok((
        if made { StatusCode::CREATED } else { StatusCode::OK },
        Json(ScheduledServiceBackupResponse {
            backup: super::backup::BackupResponse::from(backup),
            created: made,
            database: response(database_service, &recorded, backup_id),
        }),
    ))
}
