//! Deployment management endpoints.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::pagination::PaginatedResponse;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
};
use oxploy_domain::groups::{Capability, CapabilityResource};
use oxploy_domain::permissions::{Action, ResourceType};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// One server's part of a deployment to several servers (RUN-025).
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct DeploymentPartResponse {
    /// The part's own deployment, whose log and status are this server's.
    pub deployment_id: String,
    pub server_id: Option<String>,
    /// The server's name, or its id, or `the local server`.
    pub server_name: String,
    pub status: Option<String>,
    pub log_path: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DeploymentResponse {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub status: Option<String>,
    pub log_path: String,
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
    pub server_id: Option<String>,
    pub is_preview: Option<bool>,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub error_message: Option<String>,
    /// Rollback snapshot recorded for this deployment when `rollback_active` is enabled (APP-008).
    pub rollback_id: Option<String>,
    /// The deployment this one is one server's part of (RUN-025), for a part.
    pub parent_deployment_id: Option<String>,
    /// The parts, one per server, of a deployment to several servers (RUN-025).
    /// Empty for any other deployment, and where no read was made for them.
    pub servers: Vec<DeploymentPartResponse>,
}

impl From<oxploy_infra::db::entities::deployment::Model> for DeploymentResponse {
    fn from(m: oxploy_infra::db::entities::deployment::Model) -> Self {
        Self {
            id: m.deployment_id,
            title: m.title,
            description: m.description,
            status: m.status.map(|s| format!("{s:?}").to_lowercase()),
            log_path: m.log_path,
            application_id: m.application_id,
            compose_id: m.compose_id,
            server_id: m.server_id,
            is_preview: m.is_preview_deployment,
            created_at: m.created_at,
            started_at: m.started_at,
            finished_at: m.finished_at,
            error_message: m.error_message,
            rollback_id: m.rollback_id,
            parent_deployment_id: m.parent_deployment_id,
            servers: Vec::new(),
        }
    }
}

/// How the server `server_id` is named in an answer: by its name, or by its
/// id when it has no row, and `the local server` when it is the one Oxploy
/// itself runs on.
async fn server_name(
    db: &sea_orm::DatabaseConnection,
    server_id: Option<&str>,
) -> Result<String, ApiError> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    let Some(id) = server_id else {
        return Ok("the local server".to_owned());
    };
    let named = oxploy_infra::db::entities::server::Entity::find()
        .filter(oxploy_infra::db::entities::server::Column::ServerId.eq(id))
        .one(db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load server {id}: {e}")))?
        .map(|server| server.name);
    Ok(named.unwrap_or_else(|| id.to_owned()))
}

/// `ids` with the parts, one per server, of each deployment among them
/// (RUN-025): the jobs of a deployment to several servers name its parts.
pub(crate) async fn deployment_ids_with_parts(
    db: &sea_orm::DatabaseConnection,
    ids: &[String],
) -> Result<Vec<String>, ApiError> {
    let mut all = ids.to_vec();
    for id in ids {
        for part in oxploy_infra::db::services::core::find_deployment_parts(db, id).await? {
            all.push(part.deployment_id);
        }
    }
    Ok(all)
}

/// The responses with the parts of each deployment to several servers.
pub(crate) async fn with_parts(
    db: &sea_orm::DatabaseConnection,
    mut responses: Vec<DeploymentResponse>,
) -> Result<Vec<DeploymentResponse>, ApiError> {
    for response in &mut responses {
        let parts =
            oxploy_infra::db::services::core::find_deployment_parts(db, &response.id).await?;
        let mut servers = Vec::with_capacity(parts.len());
        for part in parts {
            servers.push(DeploymentPartResponse {
                deployment_id: part.deployment_id,
                server_name: server_name(db, part.server_id.as_deref()).await?,
                status: part.status.map(|s| format!("{s:?}").to_lowercase()),
                server_id: part.server_id,
                log_path: part.log_path,
                started_at: part.started_at,
                finished_at: part.finished_at,
                error_message: part.error_message,
            });
        }
        response.servers = servers;
    }
    Ok(responses)
}

async fn visible_only(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    rows: Vec<oxploy_infra::db::entities::deployment::Model>,
) -> Result<Vec<oxploy_infra::db::entities::deployment::Model>, ApiError> {
    let visible = super::ownership::Visible::load(auth, db).await?;
    if visible.unrestricted() {
        return Ok(rows);
    }
    let owners = super::ownership::DeploymentOwners::load(db, &rows).await?;
    Ok(rows.into_iter().filter(|row| owners.owner(row).visible(auth, &visible)).collect())
}

async fn visible_jobs(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    jobs: Vec<QueueJobResponse>,
) -> Result<Vec<QueueJobResponse>, ApiError> {
    use super::ownership::{DeploymentOwners, Owner};
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    let visible = super::ownership::Visible::load(auth, db).await?;
    if visible.unrestricted() {
        return Ok(jobs);
    }
    let ids: Vec<&str> = jobs.iter().filter_map(|job| job.deployment_id.as_deref()).collect();
    let rows = oxploy_infra::db::entities::deployment::Entity::find()
        .filter(oxploy_infra::db::entities::deployment::Column::DeploymentId.is_in(ids))
        .all(db)
        .await?;
    let owners = DeploymentOwners::load(db, &rows).await?;
    let by_id: std::collections::HashMap<&str, Owner> =
        rows.iter().map(|row| (row.deployment_id.as_str(), owners.owner(row))).collect();
    Ok(jobs
        .into_iter()
        .filter(|job| {
            job.application_id
                .as_ref()
                .or(job.compose_id.as_ref())
                .map(|id| Owner::Service(id.clone()))
                .or_else(|| job.deployment_id.as_deref().and_then(|id| by_id.get(id).cloned()))
                .or_else(|| job.server_id.clone().map(Owner::Server))
                .unwrap_or(Owner::Platform)
                .visible(auth, &visible)
        })
        .collect())
}

#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ListDeploymentsQuery {
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
    pub server_id: Option<String>,
    pub status: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

/// List deployments, optionally filtered by application or compose, with pagination.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/deployments",
    operation_id = "deployment_list_deployments",
    tag = "deployment",
    params(ListDeploymentsQuery),
    responses((status = OK, body = PaginatedResponse<DeploymentResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_deployments(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListDeploymentsQuery>,
) -> Result<Json<PaginatedResponse<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let deps = oxploy_infra::db::services::core::find_all_deployments(&state.db).await?;
    let deps = visible_only(&auth, &state.db, deps).await?;
    let filtered: Vec<_> = deps
        .into_iter()
        .filter(|d| {
            if let Some(ref app_id) = query.application_id
                && d.application_id.as_ref() != Some(app_id)
            {
                return false;
            }
            if let Some(ref comp_id) = query.compose_id
                && d.compose_id.as_ref() != Some(comp_id)
            {
                return false;
            }
            if let Some(ref srv_id) = query.server_id
                && d.server_id.as_ref() != Some(srv_id)
            {
                return false;
            }
            if let Some(ref status) = query.status {
                let matches = d
                    .status
                    .as_ref()
                    .is_some_and(|s| format!("{s:?}").to_lowercase() == status.to_lowercase());
                if !matches {
                    return false;
                }
            }
            true
        })
        .map(DeploymentResponse::from)
        .collect();
    let total = filtered.len();
    let params = crate::pagination::PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };
    let filtered = with_parts(&state.db, filtered).await?;
    Ok(Json(PaginatedResponse::from_slice(filtered, &params, total)))
}

/// Get a deployment by ID.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/deployments/{id}",
    operation_id = "deployment_get_deployment",
    tag = "deployment",
    params(("id" = String, Path)),
    responses((status = OK, body = DeploymentResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeploymentResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    auth.require_capability(CapabilityResource::Deployment, Capability::Logs)?;
    let dep = super::ownership::deployment(&auth, &state.db, &id, Action::Read).await?;
    let mut responses = with_parts(&state.db, vec![DeploymentResponse::from(dep)]).await?;
    match responses.pop() {
        Some(response) => Ok(Json(response)),
        None => Err(ApiError::Internal("the deployment could not be read back".to_owned())),
    }
}

/// List deployments for a specific application.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/deployments/application/{id}",
    operation_id = "deployment_list_by_application",
    tag = "deployment",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<DeploymentResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_by_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    super::ownership::application(&auth, &state.db, &id, Action::Read).await?;
    let deps =
        oxploy_infra::db::services::core::find_deployments_by_application(&state.db, &id).await?;
    let responses =
        with_parts(&state.db, deps.into_iter().map(DeploymentResponse::from).collect()).await?;
    Ok(Json(responses))
}

/// List deployments for a specific compose.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/deployments/compose/{id}",
    operation_id = "deployment_list_by_compose",
    tag = "deployment",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<DeploymentResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_by_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    super::ownership::compose(&auth, &state.db, &id, Action::Read).await?;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let deps = oxploy_infra::db::entities::deployment::Entity::find()
        .filter(oxploy_infra::db::entities::deployment::Column::ComposeId.eq(id))
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list deployments: {e}")))?;
    Ok(Json(deps.into_iter().map(DeploymentResponse::from).collect()))
}

/// List deployments for a specific server.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/deployments/server/{id}",
    operation_id = "deployment_list_by_server",
    tag = "deployment",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<DeploymentResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_by_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Vec<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    super::ownership::server(&auth, &state.db, &id).await?;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
    let deps = oxploy_infra::db::entities::deployment::Entity::find()
        .filter(oxploy_infra::db::entities::deployment::Column::ServerId.eq(id))
        .all(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to list deployments: {e}")))?;
    let deps = visible_only(&auth, &state.db, deps).await?;
    Ok(Json(deps.into_iter().map(DeploymentResponse::from).collect()))
}

/// List all deployments across services (centralized view).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/deployments/centralized",
    operation_id = "deployment_list_centralized",
    tag = "deployment",
    params(crate::pagination::PaginationParams),
    responses((status = OK, body = PaginatedResponse<DeploymentResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_centralized(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(params): Query<crate::pagination::PaginationParams>,
) -> Result<Json<PaginatedResponse<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let visible = super::ownership::Visible::load(&auth, &state.db).await?;
    let (rows, total) = if visible.unrestricted() {
        let result = oxploy_infra::db::services::infra::paginate::<
            oxploy_infra::db::entities::deployment::Entity,
        >(&state.db, params.page as u64, params.limit())
        .await?;
        (result.data, result.total as usize)
    } else {
        let all = oxploy_infra::db::services::core::find_all_deployments(&state.db).await?;
        let mine = visible_only(&auth, &state.db, all).await?;
        let total = mine.len();
        let offset = params.page.saturating_sub(1).saturating_mul(params.limit() as usize);
        (mine.into_iter().skip(offset).take(params.limit() as usize).collect(), total)
    };
    let items: Vec<DeploymentResponse> =
        with_parts(&state.db, rows.into_iter().map(DeploymentResponse::from).collect()).await?;
    Ok(Json(PaginatedResponse::new(items, &params, total)))
}

/// A query on the deployment queue listing.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct QueueQuery {
    /// Only jobs that run on this server.
    pub server_id: Option<String>,
    /// Only jobs whose payload names this application.
    pub application_id: Option<String>,
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

/// One job of the deployment queue, as [`queue_list`] lists it: what it is
/// about and how far it got. Its payload is left out, because a payload can
/// hold secrets.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct QueueJobResponse {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub server_id: Option<String>,
    pub application_id: Option<String>,
    pub compose_id: Option<String>,
    pub deployment_id: Option<String>,
    pub attempt: i32,
    pub created_at: String,
    pub run_after: String,
    pub started_at: Option<String>,
    pub error: Option<String>,
}

fn stamp(at: time::OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}

impl From<oxploy_infra::db::entities::job::Model> for QueueJobResponse {
    fn from(m: oxploy_infra::db::entities::job::Model) -> Self {
        let named = |key: &str| {
            m.payload
                .get(key)
                .and_then(serde_json::Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        };
        Self {
            id: m.id,
            kind: m.kind.to_string(),
            status: m.status.to_string(),
            server_id: m.server_id,
            application_id: named("application_id"),
            compose_id: named("compose_id"),
            deployment_id: named("deployment_id"),
            attempt: m.attempt,
            created_at: stamp(m.created_at),
            run_after: stamp(m.run_after),
            started_at: m.started_at.map(stamp),
            error: m.error,
        }
    }
}

/// The deployment queue of one scope: the kinds that deploy, in the states a
/// job is in while it waits or runs. The fields of `scope` narrow it.
pub(crate) fn deployment_queue(
    scope: oxploy_jobs::queue::JobFilter<'_>,
) -> oxploy_jobs::queue::JobFilter<'_> {
    oxploy_jobs::queue::JobFilter {
        statuses: &oxploy_jobs::queue::IN_QUEUE,
        kinds: &oxploy_jobs::queue::DEPLOYMENT_KINDS,
        ..scope
    }
}

/// What [`clear_all_but_latest`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cleared {
    /// Queued jobs cancelled, each for a deployment that was then deleted.
    pub cancelled: usize,
    /// Deployment rows deleted.
    pub deleted: u64,
}

/// Delete every deployment in `all` but the first, which the caller lists
/// newest first: what `clear-deployments` does.
///
/// A deployment about to be deleted whose job is still queued has that job
/// cancelled first, so nothing deploys behind a deleted record. A deployment
/// whose job a worker holds is kept, job untouched: its job still writes to
/// that row. All of it is one transaction.
pub(crate) async fn clear_all_but_latest(
    db: &sea_orm::DatabaseConnection,
    all: Vec<oxploy_infra::db::entities::deployment::Model>,
) -> Result<Cleared, ApiError> {
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, TransactionTrait};

    let Some((_, old)) = all.split_first() else {
        return Ok(Cleared { cancelled: 0, deleted: 0 });
    };
    let own: Vec<String> = old.iter().map(|d| d.deployment_id.clone()).collect();
    // With the parts of each, whose jobs name the parts (RUN-025).
    let ids = deployment_ids_with_parts(db, &own).await?;
    let scope = deployment_queue(oxploy_jobs::queue::JobFilter {
        deployment_ids: Some(&ids),
        ..Default::default()
    });

    let tx = db.begin().await?;
    let cancelled = oxploy_jobs::queue::cancel_queued(&tx, scope).await?.len();
    let live = oxploy_jobs::queue::list_jobs(&tx, scope).await?;
    let kept: Vec<&str> = live
        .iter()
        .filter_map(|job| job.payload.get("deployment_id"))
        .filter_map(serde_json::Value::as_str)
        .collect();

    let mut deleted = 0u64;
    for deployment in old {
        if kept.contains(&deployment.deployment_id.as_str()) {
            continue;
        }
        // The parts go with the deployment they are parts of (RUN-025).
        oxploy_infra::db::entities::deployment::Entity::delete_many()
            .filter(
                oxploy_infra::db::entities::deployment::Column::ParentDeploymentId
                    .eq(deployment.deployment_id.clone()),
            )
            .exec(&tx)
            .await?;
        oxploy_infra::db::entities::deployment::Entity::delete_by_id(
            deployment.deployment_id.clone(),
        )
        .exec(&tx)
        .await?;
        deleted += 1;
    }
    tx.commit().await?;
    Ok(Cleared { cancelled, deleted })
}

/// What [`remove_record`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Removed {
    /// Queued jobs cancelled for the deployment that was then deleted.
    pub cancelled: usize,
}

/// Remove one deployment record: what `DELETE /deployments/{id}` does
/// (JOB-020).
///
/// A job that names the deployment and is still queued is cancelled first, so
/// nothing deploys behind a deleted record. A deployment whose job a worker
/// holds is left as it is, job untouched: its job still writes to that row,
/// and the caller gets a 409. Any other deployment is deleted at once. All of
/// it is one transaction. A queued job that a worker claims while this runs is
/// not cancelled; the read after the cancels sees it held, and the request
/// ends the same way.
pub(crate) async fn remove_record(
    db: &sea_orm::DatabaseConnection,
    id: &str,
) -> Result<Removed, ApiError> {
    use oxploy_infra::db::entities::deployment;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, TransactionTrait};

    let own = [id.to_owned()];
    // With the parts of the deployment, whose jobs name the parts (RUN-025).
    let ids = deployment_ids_with_parts(db, &own).await?;
    let scope = deployment_queue(oxploy_jobs::queue::JobFilter {
        deployment_ids: Some(&ids),
        ..Default::default()
    });

    let tx = db.begin().await?;
    if deployment::Entity::find_by_id(id.to_owned()).one(&tx).await?.is_none() {
        tx.rollback().await?;
        return Err(ApiError::NotFound(format!("deployment {id} not found")));
    }

    let cancelled = oxploy_jobs::queue::cancel_queued(&tx, scope).await?.len();
    if let Some(held) = oxploy_jobs::queue::list_jobs(&tx, scope).await?.first() {
        tx.rollback().await?;
        return Err(ApiError::Conflict(format!(
            "deployment {id} cannot be deleted while its job is {} ({}): a worker still writes \
             to this record; wait for it to end or cancel it",
            held.status, held.id
        )));
    }

    // The parts go with the deployment they are parts of (RUN-025).
    deployment::Entity::delete_many()
        .filter(deployment::Column::ParentDeploymentId.eq(id.to_owned()))
        .exec(&tx)
        .await?;
    let res = deployment::Entity::delete_by_id(id.to_owned()).exec(&tx).await?;
    if res.rows_affected == 0 {
        // Another request removed it first.
        tx.rollback().await?;
        return Err(ApiError::NotFound(format!("deployment {id} not found")));
    }
    tx.commit().await?;
    Ok(Removed { cancelled })
}

/// List the deployment queue: the jobs waiting for a worker and the ones a
/// worker is running, oldest first, filtered by server and application.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/deployments/queue",
    operation_id = "deployment_queue_list",
    tag = "deployment",
    params(QueueQuery),
    responses((status = OK, body = PaginatedResponse<QueueJobResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn queue_list(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<QueueQuery>,
) -> Result<Json<PaginatedResponse<QueueJobResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let queue = deployment_queue(oxploy_jobs::queue::JobFilter {
        server_id: query.server_id.as_deref(),
        application_id: query.application_id.as_deref(),
        ..Default::default()
    });
    let jobs = oxploy_jobs::queue::list_jobs(&state.db, queue).await?;
    let items: Vec<QueueJobResponse> = jobs.into_iter().map(QueueJobResponse::from).collect();
    let items = visible_jobs(&auth, &state.db, items).await?;
    let total = items.len();
    let params = crate::pagination::PaginationParams {
        page: query.page.unwrap_or(1).max(1),
        per_page: query.per_page.unwrap_or(50).clamp(1, 200),
    };
    Ok(Json(PaginatedResponse::from_slice(items, &params, total)))
}

/// List deployments filtered by deployment type.
///
/// The `type` path parameter accepts: `application`, `compose`, or `preview`.
/// Anything else is a 400, not an empty list.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/deployments/type/{type}",
    operation_id = "deployment_list_by_type",
    tag = "deployment",
    params(("type" = String, Path)),
    responses((status = OK, body = Vec<DeploymentResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_by_type(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(deployment_type): Path<String>,
) -> Result<Json<Vec<DeploymentResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    if !matches!(deployment_type.as_str(), "application" | "compose" | "preview") {
        return Err(ApiError::BadRequest(format!(
            "unknown deployment type {deployment_type}; use application, compose or preview"
        )));
    }
    let deps = oxploy_infra::db::services::core::find_all_deployments(&state.db).await?;
    let deps = visible_only(&auth, &state.db, deps).await?;

    let filtered: Vec<DeploymentResponse> = deps
        .into_iter()
        .filter(|d| match deployment_type.as_str() {
            "application" => d.application_id.is_some() && d.compose_id.is_none(),
            "compose" => d.compose_id.is_some(),
            _ => d.is_preview_deployment.is_some_and(|v| v),
        })
        .map(DeploymentResponse::from)
        .collect();

    Ok(Json(with_parts(&state.db, filtered).await?))
}

/// Cancel one deployment through the queue (JOB-006).
///
/// A queued deployment's job is cancelled, so it never runs. A running one's
/// job is asked to stop, and its worker kills what it started while it is
/// still preparing. The deployment row follows its job. The application's
/// running service is not touched. A deployment whose job has left the
/// queue is a 409, not a success: there is nothing left to cancel.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/deployments/{id}/kill",
    operation_id = "deployment_kill_process",
    tag = "deployment",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn kill_process(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Deployment)?;
    let dep = super::ownership::deployment(&auth, &state.db, &id, Action::Execute).await?;

    // With the parts of a deployment to several servers, whose jobs name the
    // parts (RUN-025): cancelling the deployment cancels it on every server.
    let own = [id.clone()];
    let ids = deployment_ids_with_parts(&state.db, &own).await?;
    let scope = deployment_queue(oxploy_jobs::queue::JobFilter {
        deployment_ids: Some(&ids),
        ..Default::default()
    });
    let outcome = oxploy_jobs::queue::request_cancel(&state.db, scope).await?;
    if outcome.cancelled.is_empty() && outcome.stopping.is_empty() {
        let status =
            dep.status.map_or_else(|| "unknown".to_owned(), |s| format!("{s:?}").to_lowercase());
        return Err(ApiError::Conflict(format!(
            "deployment {id} is not queued or running (status: {status}); there is nothing to cancel"
        )));
    }

    Ok(Json(serde_json::json!({
        "ok": true,
        "cancelled": outcome.cancelled.len(),
        "stopping": outcome.stopping.len()
    })))
}

/// Remove a deployment record (JOB-020).
///
/// A deployment that is still queued never runs behind a deleted record: its
/// job is cancelled first, and `cancelled` says how many were. A deployment
/// whose job a worker holds is a 409, and nothing is deleted. Any other
/// deployment is deleted at once.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/deployments/{id}",
    operation_id = "deployment_remove_deployment",
    tag = "deployment",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_deployment(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Deployment)?;
    super::ownership::deployment(&auth, &state.db, &id, Action::Delete).await?;
    let removed = remove_record(&state.db, &id).await?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "cancelled": removed.cancelled
    })))
}

/// Read deployment log file.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/deployments/{id}/logs",
    operation_id = "deployment_read_logs",
    tag = "deployment",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Deployment)?;
    let dep = super::ownership::deployment(&auth, &state.db, &id, Action::Read).await?;

    let logs = tokio::fs::read_to_string(&dep.log_path).await.unwrap_or_else(|_| String::new());

    // A deployment to several servers (RUN-025) has one log per server under
    // the log that says what became of each. They follow it, each under a
    // line naming its server and its status, so that a server that failed is
    // read next to the others.
    let parts = oxploy_infra::db::services::core::find_deployment_parts(&state.db, &id).await?;
    let mut logs = logs;
    for part in parts {
        let status =
            part.status.map_or_else(|| "unknown".to_owned(), |s| format!("{s:?}").to_lowercase());
        let name = server_name(&state.db, part.server_id.as_deref()).await?;
        let part_logs = tokio::fs::read_to_string(&part.log_path).await.unwrap_or_default();
        let reason = part.error_message.as_deref().map_or_default(|reason| format!(": {reason}"));
        let _ = std::fmt::Write::write_fmt(
            &mut logs,
            format_args!("\n\n===== {name} ({status}){reason} =====\n{part_logs}"),
        );
    }

    Ok(Json(serde_json::json!({
        "logs": logs,
        "logPath": dep.log_path
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deployment_response_from_model() {
        let model = oxploy_infra::db::entities::deployment::Model {
            deployment_id: "dep-123".to_string(),
            title: "test deploy".to_string(),
            description: Some("a test".to_string()),
            status: Some(oxploy_infra::db::entities::enums::DeploymentStatus::Running),
            log_path: "/var/log/deploy.log".to_string(),
            pid: Some("12345".to_string()),
            application_id: Some("app-1".to_string()),
            compose_id: None,
            server_id: None,
            is_preview_deployment: Some(false),
            preview_deployment_id: None,
            created_at: "2024-01-01T00:00:00Z".to_string(),
            started_at: Some("2024-01-01T00:00:01Z".to_string()),
            finished_at: None,
            error_message: None,
            schedule_id: None,
            backup_id: None,
            rollback_id: None,
            volume_backup_id: None,
            build_server_id: None,
            parent_deployment_id: None,
        };
        let resp = DeploymentResponse::from(model);
        assert_eq!(resp.id, "dep-123");
        assert_eq!(resp.title, "test deploy");
        assert!(resp.application_id.is_some());
        assert!(resp.compose_id.is_none());
    }

    #[test]
    fn test_deployment_response_fields() {
        let model = oxploy_infra::db::entities::deployment::Model {
            deployment_id: "dep-456".to_string(),
            title: "compose deploy".to_string(),
            description: None,
            status: Some(oxploy_infra::db::entities::enums::DeploymentStatus::Done),
            log_path: "/var/log/compose.log".to_string(),
            pid: None,
            application_id: None,
            compose_id: Some("compose-1".to_string()),
            server_id: Some("server-1".to_string()),
            is_preview_deployment: None,
            preview_deployment_id: None,
            created_at: "2024-06-01T00:00:00Z".to_string(),
            started_at: None,
            finished_at: Some("2024-06-01T00:01:00Z".to_string()),
            error_message: None,
            schedule_id: None,
            backup_id: None,
            rollback_id: None,
            volume_backup_id: None,
            build_server_id: None,
            parent_deployment_id: None,
        };
        let resp = DeploymentResponse::from(model);
        assert_eq!(resp.id, "dep-456");
        assert!(resp.application_id.is_none());
        assert_eq!(resp.compose_id, Some("compose-1".to_string()));
        assert_eq!(resp.server_id, Some("server-1".to_string()));
    }

    #[test]
    fn test_list_deployments_query_deserialize_with_status() {
        let raw = r#"{"status":"running","application_id":"app-1","page":1}"#;
        let req: ListDeploymentsQuery = serde_json::from_str(raw).unwrap();
        assert_eq!(req.status, Some("running".to_string()));
        assert_eq!(req.application_id, Some("app-1".to_string()));
    }

    #[test]
    fn test_list_deployments_query_deserialize_with_server_id() {
        let raw = r#"{"server_id":"srv-1","status":"done"}"#;
        let req: ListDeploymentsQuery = serde_json::from_str(raw).unwrap();
        assert_eq!(req.server_id, Some("srv-1".to_string()));
        assert_eq!(req.status, Some("done".to_string()));
    }

    #[test]
    fn test_list_deployments_query_deserialize_empty() {
        let raw = r#"{}"#;
        let req: ListDeploymentsQuery = serde_json::from_str(raw).unwrap();
        assert!(req.application_id.is_none());
        assert!(req.compose_id.is_none());
        assert!(req.server_id.is_none());
        assert!(req.status.is_none());
        assert!(req.page.is_none());
        assert!(req.per_page.is_none());
    }

    #[test]
    fn test_deployment_status_format_matches_filter() {
        let status = oxploy_infra::db::entities::enums::DeploymentStatus::Running;
        let formatted = format!("{status:?}").to_lowercase();
        assert_eq!(formatted, "running");

        let status = oxploy_infra::db::entities::enums::DeploymentStatus::Cancelled;
        let formatted = format!("{status:?}").to_lowercase();
        assert_eq!(formatted, "cancelled");
    }
}
