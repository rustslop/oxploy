//! The internal CA of a server (DNS-009, P09.S10).
//!
//! A CA is made for a server on demand, with its key stored encrypted, and
//! signs the certificates Oxploy gives to the services of that server which
//! speak TLS (the databases of P07.S03). It can be read and downloaded, as a
//! client takes it to check those certificates, and rotated: a new CA then
//! replaces it and issues every certificate the previous one signed again.
//! The local host has none: it has no row in `server` to keep one in.

use std::collections::HashMap;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{server, server_certificate};
use oxploy_infra::db::services::core::find_server_by_id;
use oxploy_infra::server::ca::{self, CaError};
use oxploy_infra::server::is_local_server_id;
use sea_orm::entity::prelude::TimeDateTimeWithTimeZone;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// A certificate the CA of a server issued.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct IssuedCertificate {
    /// The row of the certificate.
    pub id: String,
    /// The kind of resource it is for, as the part of Oxploy that asked names
    /// it: `database`.
    pub resource_kind: String,
    /// The id of that resource.
    pub resource_id: String,
    /// Its common name.
    pub common_name: String,
    /// The names it answers to, its common name first.
    pub subject_alternative_names: Vec<String>,
    /// When it stops being valid, as RFC 3339.
    pub valid_until: String,
    /// When it was issued, as RFC 3339.
    pub issued_at: String,
}

impl IssuedCertificate {
    pub(crate) fn of(row: server_certificate::Model) -> Result<Self, ApiError> {
        let names = ca::names_of(&row).map_err(|e| {
            ApiError::Internal(format!(
                "the names of the certificate {} cannot be read: {e}",
                row.id
            ))
        })?;
        Ok(Self {
            id: row.id,
            resource_kind: row.resource_kind.unwrap_or_default(),
            resource_id: row.resource_id.unwrap_or_default(),
            common_name: row.common_name,
            subject_alternative_names: names,
            valid_until: rfc3339(row.valid_until),
            issued_at: rfc3339(row.created_at),
        })
    }
}

/// The CA of a server.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CaResponse {
    /// The server.
    pub server_id: String,
    /// The row of the CA.
    pub id: String,
    /// Its common name.
    pub common_name: String,
    /// The certificate, in PEM: what a client trusts to check the
    /// certificates the CA issued.
    pub certificate: String,
    /// When it stops being valid, as RFC 3339.
    pub valid_until: String,
    /// When it was made, as RFC 3339.
    pub issued_at: String,
    /// The certificates it issued.
    pub issued: Vec<IssuedCertificate>,
    /// What a request did.
    pub message: Option<String>,
}

impl CaResponse {
    fn of(
        server_id: &str,
        ca: server_certificate::Model,
        issued: Vec<server_certificate::Model>,
    ) -> Result<Self, ApiError> {
        let issued =
            issued.into_iter().map(IssuedCertificate::of).collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            server_id: server_id.to_owned(),
            id: ca.id,
            common_name: ca.common_name,
            certificate: ca.certificate,
            valid_until: rfc3339(ca.valid_until),
            issued_at: rfc3339(ca.created_at),
            issued,
            message: None,
        })
    }
}

/// An instant as RFC 3339; empty where the value is no date RFC 3339 writes.
pub(crate) fn rfc3339(at: TimeDateTimeWithTimeZone) -> String {
    at.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}

/// Request body of `POST /servers/{id}/ca/rotate`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RotateCaRequest {
    /// Must be `true`: the CA is replaced by a new one with a key of its own,
    /// every certificate it signed is issued again, and the old CA cannot be
    /// brought back.
    pub confirm: bool,
}

/// The `422` of one field.
fn refused(field: &str, reason: String) -> ApiError {
    ApiError::Validation { fields: HashMap::from([(field.to_owned(), vec![reason])]) }
}

/// The server of a request about its CA.
///
/// The local host has none: its CA would have no row in `server` to hang on.
async fn server_of(state: &AppState, id: &str) -> Result<server::Model, ApiError> {
    if is_local_server_id(Some(id)) {
        return Err(refused(
            "server_id",
            "the internal CA is for a remote server: the local host has no server row to keep \
             one in"
                .to_owned(),
        ));
    }
    find_server_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))
}

/// The CA of the server, or `404` where it has none.
async fn ca_of(
    state: &AppState,
    server: &server::Model,
) -> Result<server_certificate::Model, ApiError> {
    ca::find_ca(&state.db, &server.server_id).await?.ok_or_else(|| {
        ApiError::NotFound(format!(
            "server {} has no CA certificate; POST /servers/{}/ca/generate makes one",
            server.server_id, server.server_id
        ))
    })
}

/// The data key, under which the key of a CA is stored.
///
/// Without `OXPLOY_DATA_KEY` there is nothing to encrypt with, and a CA key
/// in the clear would let anyone who reads the database issue certificates
/// the clients trust, so the answer is `503` and nothing is stored, as for
/// the token of a Cloudflare Tunnel (DNS-008).
pub(crate) fn data_key(state: &AppState) -> Result<&[u8], ApiError> {
    state.encryption_key.as_deref().map(Vec::as_slice).ok_or_else(|| {
        ApiError::Unavailable(
            "OXPLOY_DATA_KEY is not configured or invalid: the key of the internal CA is not \
             stored unencrypted. Set it to a 32-byte hex AES-256 key (see docs/configuration.md) \
             and restart the server."
                .to_owned(),
        )
    })
}

impl From<CaError> for ApiError {
    fn from(err: CaError) -> Self {
        match err {
            CaError::Database(e) => Self::from(e),
            CaError::Infra(e) => Self::from(*e),
            CaError::NoCa => Self::Conflict(
                "this server has no CA certificate to rotate; POST /servers/{id}/ca/generate \
                 makes one"
                    .to_owned(),
            ),
        }
    }
}

/// The name of the file the CA is downloaded as: `oxploy-ca`, the id of the
/// server in the characters a file name takes, and `.crt`.
pub(crate) fn file_name(server_id: &str) -> String {
    let id: String = server_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    if id.is_empty() { "oxploy-ca.crt".to_owned() } else { format!("oxploy-ca-{id}.crt") }
}

/// `GET /servers/{id}/ca`: the CA of the server, its certificate in PEM, and
/// the certificates it issued.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/ca",
    operation_id = "server_ca_status",
    tag = "server_ca",
    params(("id" = String, Path)),
    responses((status = OK, body = CaResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn status(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CaResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let ca = ca_of(&state, &server).await?;
    let issued = ca::issued(&state.db, &server.server_id).await?;
    Ok(Json(CaResponse::of(&server.server_id, ca, issued)?))
}

/// `GET /servers/{id}/ca/download`: the certificate of the CA as a file, for
/// a client to trust.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    get,
    path = "/servers/{id}/ca/download",
    operation_id = "server_ca_download",
    tag = "server_ca",
    params(("id" = String, Path)),
    responses((status = OK)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn download(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    let certificate = ca_of(&state, &server).await?.certificate;

    let mut headers = axum::http::HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/x-pem-file"));
    let attachment = format!("attachment; filename=\"{}\"", file_name(&server.server_id));
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&attachment).map_err(|e| ApiError::Internal(e.to_string()))?,
    );
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    Ok((StatusCode::OK, headers, Body::from(certificate)).into_response())
}

/// `POST /servers/{id}/ca/generate`: make the CA of the server.
///
/// Where the server has one already, nothing is made and the answer is `409`:
/// `POST /servers/{id}/ca/rotate` is what replaces it.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/ca/generate",
    operation_id = "server_ca_generate",
    tag = "server_ca",
    params(("id" = String, Path)),
    responses((status = OK, body = CaResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn generate(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<CaResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let server = server_of(&state, &id).await?;
    if ca::find_ca(&state.db, &server.server_id).await?.is_some() {
        return Err(ApiError::Conflict(format!(
            "server {} has a CA certificate already; POST /servers/{}/ca/rotate replaces it",
            server.server_id, server.server_id
        )));
    }
    let key = data_key(&state)?;
    let ca = ca::ensure(&state.db, &server.server_id, Some(key)).await?;
    let issued = ca::issued(&state.db, &server.server_id).await?;
    let mut response = CaResponse::of(&server.server_id, ca, issued)?;
    response.message = Some("The CA certificate of the server was made".to_owned());
    Ok(Json(response))
}

/// `POST /servers/{id}/ca/rotate`: replace the CA of the server by a new one,
/// and issue every certificate the previous one signed again.
///
/// Each new certificate takes the place of the one it replaces, and a service
/// reads its own in its turn; a client has to take the new CA to go on
/// checking them.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/ca/rotate",
    operation_id = "server_ca_rotate",
    tag = "server_ca",
    params(("id" = String, Path)),
    request_body = RotateCaRequest,
    responses((status = OK, body = CaResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn rotate(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RotateCaRequest>,
) -> Result<Json<CaResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    if !body.confirm {
        return Err(ApiError::BadRequest(
            "confirm must be true: rotating the CA replaces it by a new one, issues every \
             certificate it signed again, and the old CA cannot be brought back"
                .into(),
        ));
    }
    let server = server_of(&state, &id).await?;
    let key = data_key(&state)?;
    let rotation = ca::rotate(&state.db, &server.server_id, Some(key)).await?;
    let reissued = rotation.reissued.len();
    let mut response = CaResponse::of(&server.server_id, rotation.ca, rotation.reissued)?;
    response.message = Some(format!(
        "The CA certificate was replaced and {reissued} certificate(s) it had signed were issued \
         again"
    ));
    Ok(Json(response))
}
