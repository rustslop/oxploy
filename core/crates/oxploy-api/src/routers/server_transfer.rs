//! Moving a server from one Oxploy instance to another (SRV-022, P11.S09).
//!
//! The instance that manages a server gives it away with
//! `POST /servers/{id}/transfer`, which answers `202` with the job that does
//! it (`oxploy_jobs::server_transfer`); `GET /servers/{id}/transfer` says
//! where it stands and `GET /servers/{id}/transfer/jobs/{job_id}/logs` is its
//! log.
//!
//! The instance that takes a server is asked three things by the other one,
//! with the API key of an administrator of this instance:
//! `GET /servers/import/check`, which says whether it can take the server and
//! gives the key it made for it and the one-time key of the bundle;
//! `POST /servers/import`, which takes the bundle; and
//! `GET /servers/import/{export_id}`, which says where that stands.
//!
//! Containers on the server are not touched: they keep running throughout.
//! How it goes is in `oxploy_infra::server::transfer`.

#![allow(missing_docs)]

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::enums::JobKind;
use oxploy_infra::db::entities::job;
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::server::is_local_server_id;
use oxploy_infra::server::transfer::{self, Envelope, TRANSFERRED, TRANSFERRING, TransferError};
use oxploy_jobs::queue::find_job;
use oxploy_jobs::server_patching::JobLog;
use oxploy_jobs::server_transfer::{self, ServerTransferJob};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use serde::Deserialize;
use tracing::instrument;

/// What starts a transfer: the instance that takes the server, and the API
/// key of an administrator of it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct StartTransferRequest {
    /// The address of the other instance. It must be `https`; plain `http`
    /// is taken for a private address alone.
    pub target_url: String,
    /// An API key of an administrator of the other instance.
    pub target_token: String,
    /// The address of this instance, as the other one should know it.
    pub instance_url: Option<String>,
    /// Must be `true`: this instance stops managing the server.
    pub confirm: bool,
}

/// Where a server stands between two instances, as `GET /servers/{id}/transfer`
/// answers it.
#[derive(Debug, serde::Serialize)]
pub struct TransferResponse {
    /// `transferring`, `transferred`, `claimed` or `failed`; `None` where the
    /// server never moved.
    pub status: Option<String>,
    /// The instance the server goes to, or came from.
    pub other_instance_url: Option<String>,
    /// The export the target was given.
    pub export_id: Option<String>,
    /// Why a transfer did not end well.
    pub error: Option<String>,
    /// When the transfer began, in seconds since the epoch.
    pub started_at: Option<i64>,
    /// When it ended, in seconds since the epoch.
    pub finished_at: Option<i64>,
    /// The job that ran it, where there is one.
    pub job_id: Option<String>,
    /// Where that job stands.
    pub job_status: Option<String>,
    /// What that job wrote.
    pub logs: String,
}

/// The query of `GET /servers/import/check`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ImportCheckQuery {
    /// The server the other instance gives away.
    pub server_id: String,
}

fn validation(field: &str, why: impl Into<String>) -> ApiError {
    ApiError::Validation {
        fields: std::collections::HashMap::from([(field.to_owned(), vec![why.into()])]),
    }
}

fn internal(error: impl std::fmt::Display) -> ApiError {
    ApiError::Internal(error.to_string())
}

fn transfer_error(error: TransferError) -> ApiError {
    match error {
        TransferError::Refused(why) => validation("bundle", why),
        TransferError::Failed(why) | TransferError::Unanswered(why) => ApiError::Upstream(why),
        other => internal(other),
    }
}

/// The organization whoever asks belongs to, which is where a server is
/// taken into.
fn organization_of(auth: &AuthUser) -> Result<String, ApiError> {
    auth.auth_context().organization_id.as_ref().map(ToString::to_string).ok_or_else(|| {
        ApiError::Forbidden(
            "the API key or the account asking belongs to no organization of this instance"
                .to_owned(),
        )
    })
}

/// The latest job of a kind on a server, if there is one.
#[instrument(skip_all)]
async fn latest_job(
    state: &AppState,
    kind: JobKind,
    server_id: &str,
) -> Result<Option<job::Model>, ApiError> {
    job::Entity::find()
        .filter(job::Column::Kind.eq(kind))
        .filter(job::Column::ServerId.eq(server_id))
        .order_by_desc(job::Column::CreatedAt)
        .one(&state.db)
        .await
        .map_err(internal)
}

fn logs_of(state: &AppState, server_id: &str, job: &job::Model) -> String {
    let Ok(log) = JobLog::new(&state.config.data_dir, Some(server_id), &job.id) else {
        return String::new();
    };
    std::fs::read_to_string(log.path()).unwrap_or_default()
}

/// `POST /servers/{id}/transfer`: give the server to another instance.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/transfer",
    operation_id = "server_transfer_start_transfer",
    tag = "server_transfer",
    params(("id" = String, Path)),
    request_body = StartTransferRequest,
    responses((status = ACCEPTED, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn start_transfer(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<StartTransferRequest>,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    auth.require_sensitive_access()?;
    crate::tenancy::require_host(&auth, &state.db, Some(&id)).await?;
    if is_local_server_id(Some(id.as_str())) {
        return Err(validation(
            "id",
            "the local host, on which this instance runs, cannot be transferred",
        ));
    }
    find_server_by_id(&state.db, &id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    if !body.confirm {
        return Err(validation("confirm", "must be true: this instance stops managing the server"));
    }
    if let Some(current) = transfer::transfer_of(&state.db, &id).await.map_err(internal)? {
        let refused = match current.status.as_str() {
            TRANSFERRING => "a transfer of this server is running already",
            TRANSFERRED => "this server was transferred to another instance already",
            _ => "",
        };
        if !refused.is_empty() {
            return Err(ApiError::Conflict(refused.to_owned()));
        }
    }
    if super::proxy_ops::proxy_job_in_flight(&state.db, JobKind::ServerTransfer, Some(&id)).await? {
        return Err(ApiError::Conflict(
            "a transfer of this server is queued already: wait for it to end".to_owned(),
        ));
    }
    // The address is checked, and the token with it, before anything is
    // queued: a wrong one is refused here and not by the job.
    transfer::Target::new(&body.target_url, &body.target_token).map_err(transfer_error)?;
    let instance_url = match body.instance_url.as_deref().map(str::trim) {
        None | Some("") => String::new(),
        Some(url) => transfer::instance_url(url).map_err(transfer_error)?,
    };
    let job = ServerTransferJob::new(
        &id,
        body.target_url.trim(),
        &instance_url,
        &state.config.data_dir,
        &body.target_token,
    )
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    let job_id = server_transfer::enqueue(&state.db, &job, super::actor_of(&auth))
        .await
        .map_err(ApiError::from)?;
    Ok((StatusCode::ACCEPTED, Json(serde_json::json!({ "job_id": job_id }))))
}

/// `GET /servers/{id}/transfer`: where the server stands between instances.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/transfer",
    operation_id = "server_transfer_get_transfer",
    tag = "server_transfer",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_transfer(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TransferResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    find_server_by_id(&state.db, &id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    let current = transfer::transfer_of(&state.db, &id).await.map_err(internal)?;
    let job = latest_job(&state, JobKind::ServerTransfer, &id).await?;
    let logs = job.as_ref().map_or_default(|job| logs_of(&state, &id, job));
    Ok(Json(TransferResponse {
        status: current.as_ref().map(|row| row.status.clone()),
        other_instance_url: current.as_ref().and_then(|row| row.other_instance_url.clone()),
        export_id: current.as_ref().and_then(|row| row.export_id.clone()),
        error: current.as_ref().and_then(|row| row.error.clone()),
        started_at: current.as_ref().and_then(|row| row.started_at),
        finished_at: current.as_ref().and_then(|row| row.finished_at),
        job_id: job.as_ref().map(|job| job.id.clone()),
        job_status: job.as_ref().map(|job| job.status.to_string()),
        logs,
    }))
}

/// `GET /servers/{id}/transfer/jobs/{job_id}/logs`: the log of the job that
/// gives the server away.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/{id}/transfer/jobs/{job_id}/logs",
    operation_id = "server_transfer_read_logs",
    tag = "server_transfer",
    params(("id" = String, Path), ("job_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, job_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    find_server_by_id(&state.db, &id)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    let job = find_job(&state.db, &job_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("job {job_id} not found")))?;
    if job.kind != JobKind::ServerTransfer || job.server_id.as_deref() != Some(id.as_str()) {
        return Err(ApiError::NotFound(format!(
            "job {job_id} is not one that transferred this server"
        )));
    }
    Ok(Json(serde_json::json!({
        "logs": logs_of(&state, &id, &job),
        "status": job.status.to_string(),
    })))
}

/// `GET /servers/import/check`: whether this instance can take the server,
/// and what the other one needs to send the bundle.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/import/check",
    operation_id = "server_transfer_import_check",
    tag = "server_transfer",
    params(ImportCheckQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_check(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ImportCheckQuery>,
) -> Result<Json<transfer::ImportCheck>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let organization = organization_of(&auth)?;
    let check = transfer::import_check(&state.db, query.server_id.trim(), &organization)
        .await
        .map_err(|refusal| match refusal {
            TransferError::Refused(why) => ApiError::Conflict(why),
            other => internal(other),
        })?;
    Ok(Json(check))
}

/// `POST /servers/import`: take the bundle of a server another instance
/// gives away.
///
/// It answers `200` once the server is written down and was reached with the
/// key made for it. Nothing of the server's containers is touched.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/servers/import",
    operation_id = "server_transfer_import",
    tag = "server_transfer",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(envelope): Json<Envelope>,
) -> Result<Json<transfer::ImportOutcome>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let organization = organization_of(&auth)?;
    let outcome =
        transfer::import_bundle(&state.db, &envelope, &organization, &state.config.data_dir)
            .await
            .map_err(transfer_error)?;
    Ok(Json(outcome))
}

/// `GET /servers/import/{export_id}`: where an import this instance was
/// asked to take stands, for the instance that asked.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/servers/import/{export_id}",
    operation_id = "server_transfer_import_status",
    tag = "server_transfer",
    params(("export_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_status(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(export_id): Path<String>,
) -> Result<Json<transfer::ImportStatus>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let row = oxploy_infra::db::entities::server_import::Entity::find_by_id(export_id.clone())
        .one(&state.db)
        .await
        .map_err(internal)?
        .ok_or_else(|| ApiError::NotFound(format!("export {export_id} not found")))?;
    crate::tenancy::require_org(&auth, Some(&row.organization_id), "export")?;
    Ok(Json(transfer::ImportStatus { status: row.status, error: row.error }))
}
