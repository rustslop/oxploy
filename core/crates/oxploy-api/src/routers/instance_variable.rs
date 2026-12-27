//! The variables of the whole instance (P15.S06, ENV-011).
//!
//! An instance variable is a name, a value and whether the value is a secret.
//! It belongs to no team: a deploy puts the value in place of `[[NAME]]` in
//! the environment of an application and in the files of a compose, of every
//! team (`oxploy_jobs::instance`).
//!
//! - `GET /settings/instance-variables` lists them.
//! - `POST /settings/instance-variables` adds one; the name must be new.
//! - `PATCH /settings/instance-variables/{id}` changes what the body sets.
//! - `DELETE /settings/instance-variables/{id}?confirm=true` removes one.
//!
//! Only an admin of the instance reads them and writes them. The value of a
//! secret is never answered, not to an admin: the answer has `********` in its
//! place. A change that names no new value keeps the stored one.
//!
//! A change reaches nothing until the resources that refer to the variable
//! are deployed again, and removing one fails the next deploy of a resource
//! that still refers to it: nothing is deployed by a write here.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use oxploy_domain::env::is_valid_env_name;
use oxploy_domain::permissions::SECRET_MASK;
use oxploy_infra::db::services::instance_variable::{
    self, InstanceVariableChange, InstanceVariableInput, InstanceVariableRecord,
};
use sea_orm::DbErr;
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// The body of `POST /settings/instance-variables`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateInstanceVariableRequest {
    /// Variable name.
    pub name: String,
    /// The value. It is not empty where a deploy refers to the variable: a
    /// reference to an empty variable stops the deploy.
    pub value: String,
    /// The value is a secret. Off unless `true`.
    #[serde(default)]
    pub secret: bool,
}

/// The body of `PATCH /settings/instance-variables/{id}`: each field that is
/// set replaces the stored one.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
#[derive(utoipa::ToSchema)]
pub struct UpdateInstanceVariableRequest {
    /// A new name, which no other instance variable may have.
    pub name: Option<String>,
    /// A new value.
    pub value: Option<String>,
    /// Whether the value is a secret.
    pub secret: Option<bool>,
}

/// The query of `DELETE /settings/instance-variables/{id}`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields, default)]
pub struct DeleteQuery {
    /// Must be `true`: the variable is forgotten.
    pub confirm: Option<bool>,
}

/// One instance variable of an answer.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct InstanceVariableResponse {
    /// The variable.
    pub id: String,
    /// Variable name.
    pub name: String,
    /// The value, or `********` for a secret.
    pub value: String,
    /// The value is a secret.
    pub secret: bool,
}

/// The key of the data of the panel.
fn key(state: &AppState) -> Option<&[u8]> {
    state.encryption_key.as_deref().map(Vec::as_slice)
}

/// A variable as an answer has it.
fn response(record: &InstanceVariableRecord) -> InstanceVariableResponse {
    let masked = record.is_secret && !record.value.is_empty();
    InstanceVariableResponse {
        id: record.id.clone(),
        name: record.name.clone(),
        value: if masked { SECRET_MASK.to_owned() } else { record.value.clone() },
        secret: record.is_secret,
    }
}

/// A stored value that cannot be opened or sealed says so; any other error of
/// the database is given back as it is.
fn unreadable(error: DbErr) -> ApiError {
    match error {
        DbErr::Custom(reason) => {
            ApiError::Internal(format!("an instance variable cannot be stored or opened: {reason}"))
        }
        other => other.into(),
    }
}

/// The variables as they are now.
async fn current(state: &AppState) -> Result<Vec<InstanceVariableRecord>, ApiError> {
    instance_variable::all(&state.db, key(state)).await.map_err(unreadable)
}

/// Refuse a name that is not a variable name, or that another instance
/// variable has.
async fn unique(state: &AppState, name: &str, own: Option<&str>) -> Result<String, ApiError> {
    let name = name.trim();
    if !is_valid_env_name(name) {
        return Err(super::field_validation_error(
            "name",
            format!("not a variable name: {name:?}"),
        ));
    }
    let taken = instance_variable::named(&state.db, key(state), name).await.map_err(unreadable)?;
    if taken.is_some_and(|other| Some(other.id.as_str()) != own) {
        return Err(ApiError::Conflict(format!(
            "an instance variable named {name} already exists"
        )));
    }
    Ok(name.to_owned())
}

/// `GET /settings/instance-variables`.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/instance-variables",
    operation_id = "instance_variable_list",
    tag = "instance_variable",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin_read()?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let variables = current(&state).await?.iter().map(response).collect::<Vec<_>>();
    Ok(Json(serde_json::json!({ "variables": variables })))
}

/// `POST /settings/instance-variables`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/instance-variables",
    operation_id = "instance_variable_create",
    tag = "instance_variable",
    request_body = CreateInstanceVariableRequest,
    responses((status = CREATED, body = InstanceVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateInstanceVariableRequest>,
) -> Result<(StatusCode, Json<InstanceVariableResponse>), ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let name = unique(&state, &body.name, None).await?;
    if body.secret && state.encryption_key.is_none() {
        return Err(ApiError::BadRequest(
            "OXPLOY_DATA_KEY is not set, so a secret cannot be stored sealed".to_owned(),
        ));
    }
    let input = InstanceVariableInput { name, value: body.value, is_secret: body.secret };
    let record =
        instance_variable::add(&state.db, key(&state), &input).await.map_err(unreadable)?;
    Ok((StatusCode::CREATED, Json(response(&record))))
}

/// `PATCH /settings/instance-variables/{id}`.
#[instrument(skip_all, fields(variable_id = %id))]
#[utoipa::path(
    patch,
    path = "/settings/instance-variables/{id}",
    operation_id = "instance_variable_update",
    tag = "instance_variable",
    params(("id" = String, Path)),
    request_body = UpdateInstanceVariableRequest,
    responses((status = OK, body = InstanceVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateInstanceVariableRequest>,
) -> Result<Json<InstanceVariableResponse>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let existing = instance_variable::by_id(&state.db, key(&state), &id)
        .await
        .map_err(unreadable)?
        .ok_or_else(|| ApiError::NotFound(format!("instance variable {id} not found")))?;
    let name = match &body.name {
        Some(name) => Some(unique(&state, name, Some(id.as_str())).await?),
        None => None,
    };
    let secret = body.secret.unwrap_or(existing.is_secret);
    // A new value is sealed, and so is a stored one whose variable becomes
    // a secret: neither can be where there is no key.
    if secret && state.encryption_key.is_none() && (body.value.is_some() || body.secret.is_some()) {
        return Err(ApiError::BadRequest(
            "OXPLOY_DATA_KEY is not set, so a secret cannot be stored sealed".to_owned(),
        ));
    }
    let value = body.value.filter(|value| value != SECRET_MASK);
    let change = InstanceVariableChange { name, value, is_secret: body.secret };
    let record = instance_variable::change(&state.db, key(&state), &id, &change)
        .await
        .map_err(unreadable)?;
    Ok(Json(response(&record)))
}

/// `DELETE /settings/instance-variables/{id}`.
#[instrument(skip_all, fields(variable_id = %id))]
#[utoipa::path(
    delete,
    path = "/settings/instance-variables/{id}",
    operation_id = "instance_variable_delete",
    tag = "instance_variable",
    params(("id" = String, Path), DeleteQuery),
    responses((status = OK)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DeleteQuery>,
) -> Result<StatusCode, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    if query.confirm != Some(true) {
        return Err(ApiError::BadRequest(
            "confirm must be true: a deploy of a resource that still refers to the variable fails \
             after it is forgotten"
                .to_owned(),
        ));
    }
    if instance_variable::remove(&state.db, &id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::NotFound(format!("instance variable {id} not found")))
    }
}
