//! Traefik ACME certificate and snapshot management endpoints (P09.S07:
//! DOM-010, DOM-011, DOM-012).
//!
//! - `GET /servers/{id}/proxy/acme/certificates` — list issued certificates
//!   parsed from `acme.json` with X.509 expiry metadata (never includes keys).
//! - `DELETE /servers/{id}/proxy/acme/certificates/{cert_id}` — delete one
//!   certificate after snapshotting `acme.json`, atomically rewriting it with
//!   mode `0600`, and restarting Traefik.
//! - `POST /servers/{id}/proxy/acme/certificates/delete` — delete one or more
//!   certificates in a single snapshot + atomic rewrite + Traefik restart.
//! - `GET /servers/{id}/proxy/acme/snapshots` — list `acme.json` snapshots
//!   (works even when `acme.json` is missing or corrupted).
//! - `POST /servers/{id}/proxy/acme/snapshots` — create a manual snapshot of
//!   `acme.json`.
//! - `POST /servers/{id}/proxy/acme/snapshots/{name}/restore` — restore a
//!   snapshot over `acme.json` (snapshotting current bytes first), rewrite
//!   atomically with mode `0600`, and restart Traefik.
//! - `DELETE /servers/{id}/proxy/acme/snapshots/{name}` — delete one snapshot.
//! - `POST /settings/certificates/check-expiry` — run the 14-day certificate
//!   expiry alert check immediately.

#![allow(missing_docs)]

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_jobs::acme::{self, AcmeOpError, CertificateExpiryReport};
use oxploy_proxy::ProxyType;
use oxploy_traefik::acme::{AcmeCertificate, AcmeError, AcmeSnapshot};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::proxy_ops::server_ref;
use crate::routers::proxy_sync;
use crate::state::AppState;

fn refuse_non_traefik(proxy_type: ProxyType) -> ApiError {
    ApiError::Validation {
        fields: HashMap::from([(
            "proxy_type".to_owned(),
            vec![format!(
                "this server routes through {proxy_type}: ACME store management applies only to Traefik"
            )],
        )]),
    }
}

fn map_acme_error(err: AcmeOpError) -> ApiError {
    match err {
        AcmeOpError::Acme(e) => match e {
            AcmeError::FileNotFound
            | AcmeError::CertificateNotFound { .. }
            | AcmeError::SnapshotNotFound { .. } => ApiError::NotFound(e.to_string()),
            AcmeError::EmptyDeleteList
            | AcmeError::InvalidSnapshotName { .. }
            | AcmeError::InvalidPath(_) => ApiError::BadRequest(e.to_string()),
            AcmeError::TooLarge { .. } => ApiError::PayloadTooLarge(e.to_string()),
            AcmeError::InvalidUtf8 | AcmeError::InvalidJson { .. } | AcmeError::NotAnObject => {
                ApiError::Validation {
                    fields: HashMap::from([(
                        "acme_json".to_owned(),
                        vec![format!("{e}; restore from an available snapshot")],
                    )]),
                }
            }
            AcmeError::Io(io_err) => ApiError::Internal(format!("acme.json I/O failed: {io_err}")),
            other => ApiError::Internal(other.to_string()),
        },
        AcmeOpError::Infra(e) => ApiError::Upstream(e.to_string()),
        AcmeOpError::Database(e) => ApiError::from(e),
        other => ApiError::Internal(other.to_string()),
    }
}

/// Request body requiring explicit confirmation for destructive ACME actions.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ConfirmAcmeActionRequest {
    /// Must be `true` to perform the destructive operation.
    pub confirm: bool,
}

/// Request body for batch-deleting issued ACME certificates in one rewrite.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct DeleteAcmeCertificatesRequest {
    /// One or more certificate IDs returned by `GET /servers/{id}/proxy/acme/certificates`.
    pub certificate_ids: Vec<String>,
    /// Must be `true`: deleting certificates rewrites `acme.json` and restarts Traefik.
    pub confirm: bool,
}

/// Response for `GET /servers/{id}/proxy/acme/certificates`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ListAcmeCertificatesResponse {
    pub server_id: Option<String>,
    pub acme_file_exists: bool,
    pub certificates: Vec<AcmeCertificate>,
}

/// Response for certificate deletion endpoints.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DeleteAcmeCertificatesResponse {
    pub server_id: Option<String>,
    pub deleted: Vec<AcmeCertificate>,
    pub snapshot: Option<AcmeSnapshot>,
    pub proxy_reloaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Response for `GET /servers/{id}/proxy/acme/snapshots`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ListAcmeSnapshotsResponse {
    pub server_id: Option<String>,
    pub snapshots: Vec<AcmeSnapshot>,
}

/// Response for `POST /servers/{id}/proxy/acme/snapshots`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CreateAcmeSnapshotResponse {
    pub server_id: Option<String>,
    pub snapshot: AcmeSnapshot,
}

/// Response for `POST /servers/{id}/proxy/acme/snapshots/{name}/restore`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct RestoreAcmeSnapshotResponse {
    pub server_id: Option<String>,
    pub restored_snapshot: String,
    pub pre_restore_snapshot: Option<AcmeSnapshot>,
    pub certificates_count: usize,
    pub proxy_reloaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Response for `DELETE /servers/{id}/proxy/acme/snapshots/{name}`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DeleteAcmeSnapshotResponse {
    pub ok: bool,
    pub deleted: String,
}

async fn resolve_traefik_server(state: &AppState, id: &str) -> Result<Option<String>, ApiError> {
    let server_id = server_ref(state, id).await?;
    let proxy_type = proxy_sync::server_proxy_type(&state.db, server_id.as_deref()).await?;
    if proxy_type != ProxyType::Traefik {
        return Err(refuse_non_traefik(proxy_type));
    }
    Ok(server_id)
}

/// `GET /servers/{id}/proxy/acme/certificates`: list issued ACME certificates
/// and expiry metadata parsed from `acme.json` (DOM-010).
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/proxy/acme/certificates",
    operation_id = "acme_list_acme_certificates",
    tag = "acme",
    params(("id" = String, Path)),
    responses((status = OK, body = ListAcmeCertificatesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_acme_certificates(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ListAcmeCertificatesResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Certificate)?;
    let server_id = resolve_traefik_server(&state, &id).await?;
    let ctx = state.resolve_server(server_id.as_deref()).await?;
    let listed =
        acme::list_certificates(&state.db, &ctx, server_id.as_deref(), &state.config.data_dir)
            .await;
    ctx.close().await;
    let listed = listed.map_err(map_acme_error)?;
    Ok(Json(ListAcmeCertificatesResponse {
        server_id,
        acme_file_exists: listed.acme_file_exists,
        certificates: listed.certificates,
    }))
}

/// `DELETE /servers/{id}/proxy/acme/certificates/{cert_id}`: snapshot `acme.json`,
/// delete one certificate, atomically rewrite `acme.json`, and reload Traefik (DOM-010).
#[instrument(skip_all, fields(server_id = %id, cert_id = %cert_id))]
#[utoipa::path(
    delete,
    path = "/servers/{id}/proxy/acme/certificates/{cert_id}",
    operation_id = "acme_delete_acme_certificate",
    tag = "acme",
    params(("id" = String, Path), ("cert_id" = String, Path)),
    request_body = ConfirmAcmeActionRequest,
    responses((status = OK, body = DeleteAcmeCertificatesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_acme_certificate(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, cert_id)): Path<(String, String)>,
    Json(body): Json<ConfirmAcmeActionRequest>,
) -> Result<Json<DeleteAcmeCertificatesResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Certificate)?;
    if !body.confirm {
        return Err(ApiError::BadRequest(
            "confirm must be true: deleting an ACME certificate rewrites acme.json and restarts Traefik".to_owned(),
        ));
    }
    let server_id = resolve_traefik_server(&state, &id).await?;
    let ctx = state.resolve_server(server_id.as_deref()).await?;
    let result = acme::delete_certificates(
        &ctx,
        server_id.as_deref(),
        &state.config.data_dir,
        std::slice::from_ref(&cert_id),
    )
    .await;
    ctx.close().await;
    let result = result.map_err(map_acme_error)?;
    Ok(Json(DeleteAcmeCertificatesResponse {
        server_id,
        deleted: result.deleted,
        snapshot: result.snapshot,
        proxy_reloaded: result.proxy_reloaded,
        warning: result.warning,
    }))
}

/// `POST /servers/{id}/proxy/acme/certificates/delete`: delete one or more
/// issued ACME certificates in one snapshot + atomic rewrite + Traefik reload (DOM-010).
#[instrument(skip_all, fields(server_id = %id, count = body.certificate_ids.len()))]
#[utoipa::path(
    post,
    path = "/servers/{id}/proxy/acme/certificates/delete",
    operation_id = "acme_delete_acme_certificates",
    tag = "acme",
    params(("id" = String, Path)),
    request_body = DeleteAcmeCertificatesRequest,
    responses((status = OK, body = DeleteAcmeCertificatesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_acme_certificates(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<DeleteAcmeCertificatesRequest>,
) -> Result<Json<DeleteAcmeCertificatesResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Certificate)?;
    if !body.confirm {
        return Err(ApiError::BadRequest(
            "confirm must be true: deleting ACME certificates rewrites acme.json and restarts Traefik".to_owned(),
        ));
    }
    if body.certificate_ids.is_empty() {
        return Err(ApiError::BadRequest(
            "at least one certificate_id must be provided".to_owned(),
        ));
    }
    let server_id = resolve_traefik_server(&state, &id).await?;
    let ctx = state.resolve_server(server_id.as_deref()).await?;
    let result = acme::delete_certificates(
        &ctx,
        server_id.as_deref(),
        &state.config.data_dir,
        &body.certificate_ids,
    )
    .await;
    ctx.close().await;
    let result = result.map_err(map_acme_error)?;
    Ok(Json(DeleteAcmeCertificatesResponse {
        server_id,
        deleted: result.deleted,
        snapshot: result.snapshot,
        proxy_reloaded: result.proxy_reloaded,
        warning: result.warning,
    }))
}

/// `GET /servers/{id}/proxy/acme/snapshots`: list `acme.json` backup snapshots
/// newest-first (DOM-011).
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/proxy/acme/snapshots",
    operation_id = "acme_list_acme_snapshots",
    tag = "acme",
    params(("id" = String, Path)),
    responses((status = OK, body = ListAcmeSnapshotsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_acme_snapshots(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<ListAcmeSnapshotsResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Certificate)?;
    let server_id = resolve_traefik_server(&state, &id).await?;
    let ctx = state.resolve_server(server_id.as_deref()).await?;
    let snapshots = acme::list_snapshots(&ctx, &state.config.data_dir).await;
    ctx.close().await;
    let snapshots = snapshots.map_err(map_acme_error)?;
    Ok(Json(ListAcmeSnapshotsResponse { server_id, snapshots }))
}

/// `POST /servers/{id}/proxy/acme/snapshots`: create an explicit backup
/// snapshot of the current `acme.json` (DOM-011).
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/proxy/acme/snapshots",
    operation_id = "acme_create_acme_snapshot",
    tag = "acme",
    params(("id" = String, Path)),
    responses((status = CREATED, body = CreateAcmeSnapshotResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_acme_snapshot(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<CreateAcmeSnapshotResponse>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::Certificate)?;
    let server_id = resolve_traefik_server(&state, &id).await?;
    let ctx = state.resolve_server(server_id.as_deref()).await?;
    let snapshot = acme::create_snapshot(&ctx, server_id.as_deref(), &state.config.data_dir).await;
    ctx.close().await;
    let snapshot = snapshot.map_err(map_acme_error)?;
    Ok((StatusCode::CREATED, Json(CreateAcmeSnapshotResponse { server_id, snapshot })))
}

/// `POST /servers/{id}/proxy/acme/snapshots/{name}/restore`: restore a named
/// snapshot over `acme.json`, snapshotting the current file first and
/// restarting Traefik (DOM-011).
#[instrument(skip_all, fields(server_id = %id, snapshot = %name))]
#[utoipa::path(
    post,
    path = "/servers/{id}/proxy/acme/snapshots/{name}/restore",
    operation_id = "acme_restore_acme_snapshot",
    tag = "acme",
    params(("id" = String, Path), ("name" = String, Path)),
    request_body = ConfirmAcmeActionRequest,
    responses((status = OK, body = RestoreAcmeSnapshotResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn restore_acme_snapshot(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, name)): Path<(String, String)>,
    Json(body): Json<ConfirmAcmeActionRequest>,
) -> Result<Json<RestoreAcmeSnapshotResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Certificate)?;
    if !body.confirm {
        return Err(ApiError::BadRequest(
            "confirm must be true: restoring a snapshot replaces acme.json and restarts Traefik"
                .to_owned(),
        ));
    }
    let server_id = resolve_traefik_server(&state, &id).await?;
    let ctx = state.resolve_server(server_id.as_deref()).await?;
    let result =
        acme::restore_snapshot(&ctx, server_id.as_deref(), &state.config.data_dir, &name).await;
    ctx.close().await;
    let result = result.map_err(map_acme_error)?;
    Ok(Json(RestoreAcmeSnapshotResponse {
        server_id,
        restored_snapshot: result.restored_snapshot,
        pre_restore_snapshot: result.pre_restore_snapshot,
        certificates_count: result.certificates_count,
        proxy_reloaded: result.proxy_reloaded,
        warning: result.warning,
    }))
}

/// `DELETE /servers/{id}/proxy/acme/snapshots/{name}`: delete a named
/// `acme.json` snapshot (DOM-011).
#[instrument(skip_all, fields(server_id = %id, snapshot = %name))]
#[utoipa::path(
    delete,
    path = "/servers/{id}/proxy/acme/snapshots/{name}",
    operation_id = "acme_delete_acme_snapshot",
    tag = "acme",
    params(("id" = String, Path), ("name" = String, Path)),
    request_body = ConfirmAcmeActionRequest,
    responses((status = OK, body = DeleteAcmeSnapshotResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_acme_snapshot(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, name)): Path<(String, String)>,
    Json(body): Json<ConfirmAcmeActionRequest>,
) -> Result<Json<DeleteAcmeSnapshotResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Certificate)?;
    if !body.confirm {
        return Err(ApiError::BadRequest(
            "confirm must be true: deleting a snapshot cannot be undone".to_owned(),
        ));
    }
    let server_id = resolve_traefik_server(&state, &id).await?;
    let ctx = state.resolve_server(server_id.as_deref()).await?;
    let res =
        acme::delete_snapshot(&ctx, server_id.as_deref(), &state.config.data_dir, &name).await;
    ctx.close().await;
    res.map_err(map_acme_error)?;
    Ok(Json(DeleteAcmeSnapshotResponse { ok: true, deleted: name }))
}

/// `POST /settings/certificates/check-expiry`: run the 14-day certificate
/// expiry alert pass immediately across all servers and stored certificates (DOM-012).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/certificates/check-expiry",
    operation_id = "acme_check_certificate_expiry",
    tag = "acme",
    responses((status = OK, body = CertificateExpiryReport)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn check_certificate_expiry(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<CertificateExpiryReport>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let report = acme::check_certificate_expiry(&state.db, &state.config.data_dir).await;
    Ok(Json(report))
}
