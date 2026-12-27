//! Overview aggregates and views (admin Overview page feed).
//!
//! Maps to: dokploy/apps/dokploy/server/api/routers/overview.ts
//!
//! `GET /overview` counts services (applications, composes, databases,
//! backups, domains, servers) plus the running/queued deployment split —
//! the numbers the stat cards of the admin Overview page consume.
//!
//! Beside it are the three views upstream has instead of counts (OBS-020):
//! `GET /overview/services`, every service with where it is;
//! `GET /overview/backups`, the latest runs of backups; and
//! `GET /overview/domains`, every domain with what serves it. Each takes
//! `organization_id` to list only what belongs to the projects of one
//! organization, and lists everything without it.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::ownership;
use crate::state::AppState;
use crate::tenancy;
use axum::{
    Json,
    extract::{Query, State},
};
use oxploy_domain::permissions::{Action, ResourceType};
use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QuerySelect};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use time::format_description::well_known::Rfc3339;
use tracing::instrument;

/// Response body for `GET /overview`.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct OverviewResponse {
    pub applications: u64,
    pub composes: u64,
    pub deployments_running: u64,
    pub deployments_queued: u64,
    pub deployments_total: u64,
    pub backups: u64,
    pub domains: u64,
    pub servers: u64,
    /// Total managed database services across all six engines. The Overview
    /// SERVICES stat is applications + composes + databases — the same set
    /// the page's services table lists (run-2 finding 23).
    pub databases: u64,
}

/// Aggregate counts for the Overview page.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/overview",
    operation_id = "overview_overview",
    tag = "overview",
    responses((status = OK, body = OverviewResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn overview(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<OverviewResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)?;

    use oxploy_infra::db::entities::enums::DeploymentStatus;
    use oxploy_infra::db::entities::{application, backup, compose, deployment, domain, server};

    let db = &state.db;

    let visible = Visibility::load(&auth, db).await?;
    if !visible.is_everything() {
        return Ok(Json(scoped_totals(db, &visible).await?));
    }

    let applications = application::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count applications: {e}")))?;
    let composes = compose::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count composes: {e}")))?;
    let backups = backup::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count backups: {e}")))?;
    let domains = domain::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count domains: {e}")))?;
    let servers = server::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count servers: {e}")))?;

    // Every engine: the six that keep a table each, and the shared table of the four added
    // on the engine path (P07.S02).
    let databases = {
        use oxploy_infra::db::entities::{
            engine_database, libsql, mariadb, mongo, mysql, postgres, redis,
        };
        let mut total = 0_u64;
        for count in [
            postgres::Entity::find().count(db).await,
            mysql::Entity::find().count(db).await,
            mariadb::Entity::find().count(db).await,
            mongo::Entity::find().count(db).await,
            redis::Entity::find().count(db).await,
            libsql::Entity::find().count(db).await,
            engine_database::Entity::find().count(db).await,
        ] {
            total +=
                count.map_err(|e| ApiError::Internal(format!("failed to count databases: {e}")))?;
        }
        total
    };

    let deployments_running = deployment::Entity::find()
        .filter(deployment::Column::Status.eq(DeploymentStatus::Running))
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count running deployments: {e}")))?;
    let deployments_total = deployment::Entity::find()
        .count(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to count deployments: {e}")))?;

    // Queued = created-but-not-yet-finished rows that are not running.
    // The deployment table has only running/done/error/cancelled states, so
    // queued rows surface as anything still pending (not running, not
    // terminal) — conservative fallback: total - running - terminal counts.
    let done = deployment::Entity::find()
        .filter(deployment::Column::Status.eq(DeploymentStatus::Done))
        .count(db)
        .await
        .unwrap_or(0);
    let errored = deployment::Entity::find()
        .filter(deployment::Column::Status.eq(DeploymentStatus::Error))
        .count(db)
        .await
        .unwrap_or(0);
    let cancelled = deployment::Entity::find()
        .filter(deployment::Column::Status.eq(DeploymentStatus::Cancelled))
        .count(db)
        .await
        .unwrap_or(0);
    let deployments_queued =
        deployments_total.saturating_sub(deployments_running + done + errored + cancelled);

    Ok(Json(OverviewResponse {
        applications,
        composes,
        deployments_running,
        deployments_queued,
        deployments_total,
        backups,
        domains,
        servers,
        databases,
    }))
}

/// What a view of the overview is about: everything, or the projects of one
/// organization.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct OverviewQuery {
    /// Only what belongs to the projects of this organization.
    pub organization_id: Option<String>,
}

/// An enum as the API names it: its variant, in lower case.
fn lower<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}").to_lowercase()
}

/// An RFC 3339 time, or nothing where the value cannot be written that way.
fn rfc3339(time: time::OffsetDateTime) -> String {
    time.format(&Rfc3339).unwrap_or_default()
}

/// The places a service is in: its project (by id: the name and the
/// organization), its environment (by id: the name and the project) and its
/// server (by id: the name).
struct Places {
    projects: HashMap<String, (String, String)>,
    environments: HashMap<String, (String, String)>,
    servers: HashMap<String, String>,
}

impl Places {
    async fn load(db: &sea_orm::DatabaseConnection) -> Result<Self, ApiError> {
        use oxploy_infra::db::entities::{environment, project, server};

        let projects = project::Entity::find()
            .select_only()
            .columns([
                project::Column::ProjectId,
                project::Column::Name,
                project::Column::OrganizationId,
            ])
            .into_tuple::<(String, String, String)>()
            .all(db)
            .await?
            .into_iter()
            .map(|(id, name, organization_id)| (id, (name, organization_id)))
            .collect();
        let environments = environment::Entity::find()
            .select_only()
            .columns([
                environment::Column::EnvironmentId,
                environment::Column::Name,
                environment::Column::ProjectId,
            ])
            .into_tuple::<(String, String, String)>()
            .all(db)
            .await?
            .into_iter()
            .map(|(id, name, project_id)| (id, (name, project_id)))
            .collect();
        let servers = server::Entity::find()
            .select_only()
            .columns([server::Column::ServerId, server::Column::Name])
            .into_tuple::<(String, String)>()
            .all(db)
            .await?
            .into_iter()
            .collect();
        Ok(Self { projects, environments, servers })
    }

    /// Where a service is, by the id of its environment: the environment's
    /// name, the project's id and name, and the organization's id. `None`
    /// where the environment or its project is gone, which the inner join of
    /// upstream leaves out too.
    fn at(&self, environment_id: &str) -> Option<(&str, &str, &str, &str)> {
        let (environment_name, project_id) = self.environments.get(environment_id)?;
        let (project_name, organization_id) = self.projects.get(project_id)?;
        Some((environment_name, project_id, project_name, organization_id))
    }

    /// Whether the caller asked for this organization, or for none in
    /// particular.
    fn wanted(query: &OverviewQuery, organization_id: &str) -> bool {
        query.organization_id.as_deref().is_none_or(|org| org == organization_id)
    }
}

/// One service of the panel, as `GET /overview/services` lists it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct OverviewService {
    pub id: String,
    /// `application`, `compose`, `postgres`, `mysql`, `mariadb`, `mongo`,
    /// `redis` or `libsql`; a database added on the engine path is named by
    /// the slug of its engine.
    pub service_type: String,
    pub name: String,
    pub app_name: String,
    pub status: String,
    pub created_at: String,
    pub server_id: Option<String>,
    pub server_name: Option<String>,
    pub project_id: String,
    pub project_name: String,
    pub environment_id: String,
    pub environment_name: String,
    /// When it was last deployed, where it is an application or a compose
    /// that was.
    pub last_deploy_at: Option<String>,
}

/// A service before the places it is in are named.
struct ServiceRow {
    id: String,
    service_type: String,
    name: String,
    app_name: String,
    status: String,
    created_at: String,
    server_id: Option<String>,
    environment_id: String,
}

struct Visibility<'a> {
    auth: &'a AuthUser,
    environments: Option<std::collections::HashSet<String>>,
}

impl<'a> Visibility<'a> {
    async fn load(auth: &'a AuthUser, db: &sea_orm::DatabaseConnection) -> Result<Self, ApiError> {
        Ok(Self { auth, environments: auth.allowed_environment_ids(db).await? })
    }

    fn is_everything(&self) -> bool {
        self.environments.is_none() && tenancy::is_unrestricted(self.auth)
    }

    fn sees(&self, environment_id: &str, service_id: &str) -> bool {
        self.environments.as_ref().is_none_or(|ids| ids.contains(environment_id))
            && self.auth.can_access_service(service_id)
    }
}

async fn scoped_totals(
    db: &sea_orm::DatabaseConnection,
    visible: &Visibility<'_>,
) -> Result<OverviewResponse, ApiError> {
    use oxploy_infra::db::entities::enums::DeploymentStatus;
    use oxploy_infra::db::entities::{backup, deployment, domain, server};

    let services: HashMap<String, String> = service_rows(db)
        .await?
        .into_iter()
        .filter(|row| visible.sees(&row.environment_id, &row.id))
        .map(|row| (row.id, row.service_type))
        .collect();
    let of_kind = |kind: &str| services.values().filter(|k| *k == kind).count() as u64;
    let applications = of_kind("application");
    let composes = of_kind("compose");
    let databases = services.len() as u64 - applications - composes;
    let holds = |ids: &[Option<&String>]| ids.iter().flatten().any(|id| services.contains_key(*id));

    let mut deployments_running = 0;
    let mut deployments_queued = 0;
    let mut deployments_total = 0;
    let reached = ownership::Visible::load(visible.auth, db).await?;
    let deployments = deployment::Entity::find().all(db).await?;
    let owners = ownership::DeploymentOwners::load(db, &deployments).await?;
    for row in deployments {
        if !owners.owner(&row).visible(visible.auth, &reached) {
            continue;
        }
        deployments_total += 1;
        match row.status {
            Some(DeploymentStatus::Running) => deployments_running += 1,
            Some(
                DeploymentStatus::Done | DeploymentStatus::Error | DeploymentStatus::Cancelled,
            ) => {}
            _ => deployments_queued += 1,
        }
    }
    let domains = domain::Entity::find()
        .all(db)
        .await?
        .iter()
        .filter(|row| holds(&[row.application_id.as_ref(), row.compose_id.as_ref()]))
        .count() as u64;
    let backups = backup::Entity::find()
        .all(db)
        .await?
        .iter()
        .filter(|row| ownership::backup_owner(row).visible(visible.auth, &reached))
        .count() as u64;
    let servers = server::Entity::find()
        .all(db)
        .await?
        .iter()
        .filter(|row| {
            tenancy::sees_org(visible.auth, Some(&row.organization_id))
                && visible.auth.can_access_server(&row.server_id)
        })
        .count() as u64;

    Ok(OverviewResponse {
        applications,
        composes,
        deployments_running,
        deployments_queued,
        deployments_total,
        backups,
        domains,
        servers,
        databases,
    })
}

/// Every service of every kind the panel runs.
async fn service_rows(db: &sea_orm::DatabaseConnection) -> Result<Vec<ServiceRow>, ApiError> {
    use oxploy_infra::db::entities::{
        application, compose, engine_database, libsql, mariadb, mongo, mysql, postgres, redis,
    };

    let mut rows = Vec::new();

    macro_rules! services {
        ($entity:ident, $id:ident, $status:ident, $service_type:expr) => {
            for row in $entity::Entity::find().all(db).await? {
                let service_type: String = $service_type.to_owned();
                rows.push(ServiceRow {
                    id: row.$id,
                    service_type,
                    name: row.name,
                    app_name: row.app_name,
                    status: lower(&row.$status),
                    created_at: row.created_at,
                    server_id: row.server_id,
                    environment_id: row.environment_id,
                });
            }
        };
    }

    services!(application, application_id, application_status, "application");
    services!(compose, compose_id, compose_status, "compose");
    services!(postgres, postgres_id, application_status, "postgres");
    services!(mysql, mysql_id, application_status, "mysql");
    services!(mariadb, mariadb_id, application_status, "mariadb");
    services!(mongo, mongo_id, application_status, "mongo");
    services!(redis, redis_id, application_status, "redis");
    services!(libsql, libsql_id, application_status, "libsql");
    // A database added on the engine path is named by the slug of its engine.
    for row in engine_database::Entity::find().all(db).await? {
        rows.push(ServiceRow {
            id: row.engine_database_id,
            service_type: row.engine,
            name: row.name,
            app_name: row.app_name,
            status: lower(&row.application_status),
            created_at: row.created_at,
            server_id: row.server_id,
            environment_id: row.environment_id,
        });
    }
    Ok(rows)
}

/// For each application and each compose that was deployed, when it was
/// last: the latest `created_at` of its deployments, compared as written,
/// which orders the times the table writes alike.
async fn last_deploys(
    db: &sea_orm::DatabaseConnection,
) -> Result<HashMap<String, String>, ApiError> {
    use oxploy_infra::db::entities::deployment;

    let mut last: HashMap<String, String> = HashMap::new();
    let rows = deployment::Entity::find()
        .select_only()
        .columns([
            deployment::Column::ApplicationId,
            deployment::Column::ComposeId,
            deployment::Column::CreatedAt,
        ])
        .into_tuple::<(Option<String>, Option<String>, String)>()
        .all(db)
        .await?;
    for (application_id, compose_id, created_at) in rows {
        let owner = application_id.or(compose_id);
        if let Some(owner) = owner {
            let later = last.get(&owner).is_none_or(|kept| kept.as_str() < created_at.as_str());
            if later {
                last.insert(owner, created_at);
            }
        }
    }
    Ok(last)
}

/// `GET /overview/services`: every service with its project, its
/// environment and its server.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/overview/services",
    operation_id = "overview_services",
    tag = "overview",
    params(OverviewQuery),
    responses((status = OK, body = Vec<OverviewService>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn services(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<OverviewQuery>,
) -> Result<Json<Vec<OverviewService>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Settings)
        .or_else(|_| auth.require_permission(Action::Read, ResourceType::Application))?;
    let db = &state.db;
    let places = Places::load(db).await?;
    let last = last_deploys(db).await?;
    let visible = Visibility::load(&auth, db).await?;

    let mut services = Vec::new();
    for row in service_rows(db).await? {
        let Some((environment_name, project_id, project_name, organization_id)) =
            places.at(&row.environment_id)
        else {
            continue;
        };
        if !Places::wanted(&query, organization_id) || !visible.sees(&row.environment_id, &row.id) {
            continue;
        }
        let last_deploy_at = if matches!(row.service_type.as_str(), "application" | "compose") {
            last.get(&row.id).cloned()
        } else {
            None
        };
        services.push(OverviewService {
            id: row.id,
            service_type: row.service_type,
            name: row.name,
            app_name: row.app_name,
            status: row.status,
            created_at: row.created_at,
            server_name: row.server_id.as_deref().and_then(|id| places.servers.get(id).cloned()),
            server_id: row.server_id,
            project_id: project_id.to_owned(),
            project_name: project_name.to_owned(),
            environment_id: row.environment_id,
            environment_name: environment_name.to_owned(),
            last_deploy_at,
        });
    }
    Ok(Json(services))
}

/// One domain with what serves it, as `GET /overview/domains` lists it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct OverviewDomain {
    pub id: String,
    pub host: String,
    pub path: Option<String>,
    pub port: Option<i32>,
    pub https: bool,
    pub certificate_type: String,
    pub created_at: String,
    pub enabled: bool,
    pub domain_type: Option<String>,
    /// What serves it: `application` or `compose`. The domain of a preview
    /// is served by the application of that preview.
    pub service_type: &'static str,
    pub service_id: String,
    pub service_name: String,
    pub project_id: String,
    pub project_name: String,
    pub environment_id: String,
    pub environment_name: String,
}

/// `GET /overview/domains`: every domain with the service that serves it. A
/// domain nothing serves is left out.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/overview/domains",
    operation_id = "overview_domains",
    tag = "overview",
    params(OverviewQuery),
    responses((status = OK, body = Vec<OverviewDomain>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn domains(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<OverviewQuery>,
) -> Result<Json<Vec<OverviewDomain>>, ApiError> {
    use oxploy_infra::db::entities::{application, compose, domain, preview_deployment};

    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let db = &state.db;
    let places = Places::load(db).await?;
    let visible = Visibility::load(&auth, db).await?;

    let applications = application::Entity::find()
        .select_only()
        .columns([
            application::Column::ApplicationId,
            application::Column::Name,
            application::Column::EnvironmentId,
        ])
        .into_tuple::<(String, String, String)>()
        .all(db)
        .await?
        .into_iter()
        .map(|(id, name, environment_id)| (id, (name, environment_id)))
        .collect::<HashMap<_, _>>();
    let composes = compose::Entity::find()
        .select_only()
        .columns([
            compose::Column::ComposeId,
            compose::Column::Name,
            compose::Column::EnvironmentId,
        ])
        .into_tuple::<(String, String, String)>()
        .all(db)
        .await?
        .into_iter()
        .map(|(id, name, environment_id)| (id, (name, environment_id)))
        .collect::<HashMap<_, _>>();
    let previews = preview_deployment::Entity::find()
        .select_only()
        .columns([
            preview_deployment::Column::PreviewDeploymentId,
            preview_deployment::Column::ApplicationId,
        ])
        .into_tuple::<(String, String)>()
        .all(db)
        .await?
        .into_iter()
        .collect::<HashMap<_, _>>();

    let mut domains = Vec::new();
    for domain in domain::Entity::find().all(db).await? {
        // What serves the domain: its application, its compose, or the
        // application of its preview.
        let served_by = if let Some(id) = domain.application_id.as_deref() {
            Some(("application", id.to_owned()))
        } else if let Some(id) = domain.compose_id.as_deref() {
            Some(("compose", id.to_owned()))
        } else {
            domain
                .preview_deployment_id
                .as_deref()
                .and_then(|id| previews.get(id))
                .map(|application_id| ("application", application_id.clone()))
        };
        let Some((service_type, service_id)) = served_by else {
            continue;
        };
        let owner = if service_type == "application" {
            applications.get(&service_id)
        } else {
            composes.get(&service_id)
        };
        let Some((service_name, environment_id)) = owner else {
            continue;
        };
        let Some((environment_name, project_id, project_name, organization_id)) =
            places.at(environment_id)
        else {
            continue;
        };
        if !Places::wanted(&query, organization_id) || !visible.sees(environment_id, &service_id) {
            continue;
        }
        domains.push(OverviewDomain {
            id: domain.domain_id,
            host: domain.host,
            path: domain.path,
            port: domain.port,
            https: domain.https,
            certificate_type: lower(&domain.certificate_type),
            created_at: domain.created_at,
            enabled: domain.enabled,
            domain_type: domain.domain_type.as_ref().map(lower),
            service_type,
            service_id,
            service_name: service_name.clone(),
            project_id: project_id.to_owned(),
            project_name: project_name.to_owned(),
            environment_id: environment_id.to_owned(),
            environment_name: environment_name.to_owned(),
        });
    }
    Ok(Json(domains))
}

/// One run of a backup, as `GET /overview/backups` lists it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct OverviewBackup {
    /// `backup`: a database or a compose; `volume_backup`: the volumes of a
    /// service.
    pub kind: &'static str,
    /// The job that ran a `backup`; the deployment that ran a `volume_backup`.
    pub id: String,
    pub status: String,
    pub created_at: String,
    pub destination_name: String,
    /// The kind of service backed up, where its row names one.
    pub service_type: Option<String>,
    /// The service backed up, as its row names it.
    pub service_name: String,
    pub service_id: Option<String>,
    pub size_bytes: Option<i64>,
    pub duration_ms: Option<i64>,
}

/// How many runs of each kind the view lists at most.
const BACKUP_RUNS: u64 = 500;

/// `GET /overview/backups`: the latest runs of the backups, newest first,
/// then the latest runs of the volume backups, newest first.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/overview/backups",
    operation_id = "overview_backups",
    tag = "overview",
    params(OverviewQuery),
    responses((status = OK, body = Vec<OverviewBackup>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn backups(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<OverviewQuery>,
) -> Result<Json<Vec<OverviewBackup>>, ApiError> {
    use oxploy_infra::db::entities::{
        backup, backup_execution, deployment, destination, volume_backup,
    };
    use sea_orm::QueryOrder;

    auth.require_permission(Action::Read, ResourceType::Settings)?;
    let db = &state.db;

    // Every destination by id: its name and its organization.
    let visible = Visibility::load(&auth, db).await?;
    let reached = ownership::Visible::load(&auth, db).await?;
    let sees = |owner: ownership::Owner| visible.is_everything() || owner.visible(&auth, &reached);

    let destinations = destination::Entity::find()
        .select_only()
        .columns([
            destination::Column::DestinationId,
            destination::Column::Name,
            destination::Column::OrganizationId,
        ])
        .into_tuple::<(String, String, String)>()
        .all(db)
        .await?
        .into_iter()
        .map(|(id, name, organization_id)| (id, (name, organization_id)))
        .collect::<HashMap<_, _>>();
    // The name of the destination of a row, and whether the caller wants it.
    let destination_of = |destination_id: &str| -> Option<(String, bool)> {
        destinations
            .get(destination_id)
            .map(|(name, organization_id)| (name.clone(), Places::wanted(&query, organization_id)))
    };

    // The runs of backups: what the `backup` jobs did.
    let executions = backup_execution::Entity::find()
        .order_by_desc(backup_execution::Column::CreatedAt)
        .limit(BACKUP_RUNS)
        .all(db)
        .await?;
    let backups = if executions.is_empty() {
        HashMap::new()
    } else {
        backup::Entity::find()
            .filter(
                backup::Column::BackupId.is_in(executions.iter().map(|run| run.backup_id.as_str())),
            )
            .all(db)
            .await?
            .into_iter()
            .map(|backup| (backup.backup_id.clone(), backup))
            .collect::<HashMap<_, _>>()
    };

    let mut runs = Vec::new();
    for run in executions {
        let Some(backup) = backups.get(&run.backup_id) else {
            continue;
        };
        let Some((destination_name, wanted)) = destination_of(&backup.destination_id) else {
            continue;
        };
        if !wanted {
            continue;
        }
        // The service backed up: the one owner the row names.
        let (service_type, service_id) = [
            ("compose", backup.compose_id.as_deref()),
            ("postgres", backup.postgres_id.as_deref()),
            ("mariadb", backup.mariadb_id.as_deref()),
            ("mysql", backup.mysql_id.as_deref()),
            ("mongo", backup.mongo_id.as_deref()),
            ("libsql", backup.libsql_id.as_deref()),
        ]
        .into_iter()
        .find_map(|(kind, id)| id.map(|id| (kind, id.to_owned())))
        .unzip();
        if !sees(ownership::backup_owner(backup)) {
            continue;
        }
        runs.push(OverviewBackup {
            kind: "backup",
            id: run.job_id,
            status: run.status.as_str().to_owned(),
            created_at: rfc3339(run.created_at),
            destination_name,
            service_type: service_type.map(str::to_owned),
            service_name: backup.app_name.clone(),
            service_id,
            size_bytes: run.size_bytes,
            duration_ms: Some(run.duration_ms),
        });
    }

    // The runs of volume backups: the deployments that ran one.
    let deployments = deployment::Entity::find()
        .filter(deployment::Column::VolumeBackupId.is_not_null())
        .order_by_desc(deployment::Column::CreatedAt)
        .limit(BACKUP_RUNS)
        .all(db)
        .await?;
    let volumes = if deployments.is_empty() {
        HashMap::new()
    } else {
        volume_backup::Entity::find()
            .filter(volume_backup::Column::VolumeBackupId.is_in(
                deployments.iter().filter_map(|deployment| deployment.volume_backup_id.as_deref()),
            ))
            .all(db)
            .await?
            .into_iter()
            .map(|volume| (volume.volume_backup_id.clone(), volume))
            .collect::<HashMap<_, _>>()
    };
    for deployment in deployments {
        let Some(volume) = deployment.volume_backup_id.as_deref().and_then(|id| volumes.get(id))
        else {
            continue;
        };
        let Some((destination_name, wanted)) = destination_of(&volume.destination_id) else {
            continue;
        };
        if !wanted {
            continue;
        }
        let (service_type, service_id) = [
            ("application", volume.application_id.as_deref()),
            ("postgres", volume.postgres_id.as_deref()),
            ("mariadb", volume.mariadb_id.as_deref()),
            ("mysql", volume.mysql_id.as_deref()),
            ("mongo", volume.mongo_id.as_deref()),
            ("redis", volume.redis_id.as_deref()),
            ("libsql", volume.libsql_id.as_deref()),
            ("compose", volume.compose_id.as_deref()),
        ]
        .into_iter()
        .find_map(|(kind, id)| id.map(|id| (kind, id.to_owned())))
        .unzip();
        if !sees(ownership::volume_backup_owner(volume)) {
            continue;
        }
        runs.push(OverviewBackup {
            kind: "volume_backup",
            id: deployment.deployment_id,
            status: deployment.status.map_or_else(String::new, |status| lower(&status)),
            created_at: deployment.created_at,
            destination_name,
            service_type: service_type.map(str::to_owned),
            service_name: volume.app_name.clone(),
            service_id,
            size_bytes: None,
            duration_ms: None,
        });
    }
    Ok(Json(runs))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_response_serializes() {
        let resp = OverviewResponse {
            applications: 3,
            composes: 2,
            deployments_running: 1,
            deployments_queued: 4,
            deployments_total: 10,
            backups: 5,
            domains: 7,
            servers: 2,
            databases: 3,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["applications"], 3);
        assert_eq!(json["databases"], 3);
        assert_eq!(json["deployments_running"], 1);
        assert_eq!(json["deployments_queued"], 4);
        assert_eq!(json["deployments_total"], 10);
    }

    #[test]
    fn queued_math_never_underflows() {
        let total = 5_u64;
        let running = 2_u64;
        let terminal = 10_u64; // impossible, but saturates
        assert_eq!(total.saturating_sub(running + terminal), 0);
    }
}
