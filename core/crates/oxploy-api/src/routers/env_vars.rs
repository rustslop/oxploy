//! Environment variables one by one, for an application and for a compose
//! (P15.S02, ENV-005 to ENV-009), and shared by a team or by a server
//! (P15.S01, ENV-004).
//!
//! A variable is a record of the `env_var` table: a name, a value sealed with
//! the data key, and the flags a deploy reads (built with the application,
//! given to its container, kept as written), its place in the list, and
//! whether it belongs to the preview overlay of an application.
//!
//! - `GET /{resource}/{id}/env-vars` lists them: in the order they were given,
//!   or by name with `?order=alpha`.
//! - `POST /{resource}/{id}/env-vars` adds one; the name must be new.
//! - `PATCH /{resource}/{id}/env-vars/{var_id}` changes what the body sets.
//! - `DELETE /{resource}/{id}/env-vars/{var_id}?confirm=true` removes one.
//! - `POST /{resource}/{id}/env-vars/bulk` changes, adds and sorts many at
//!   once.
//! - `POST /{resource}/{id}/env-vars/import` replaces them with a pasted
//!   `.env` text.
//! - `GET /{resource}/{id}/env-vars/export` answers them as `.env` text.
//!
//! Every write stores the records and writes the `env` blob of the resource
//! back from them, in one transaction, so that what a deploy reads and what
//! the older `environment` route answers agree. Reading follows that route: a
//! caller whose token cannot read sensitive values gets every value masked.
//!
//! A team and a server have the same routes under `/organizations/{id}` and
//! `/servers/{id}`, with no preview overlay. Their variables have no blob: a
//! deploy merges them under the variables of the project, of the environment
//! and of the application. The answer of a write to one of them, and of its
//! list, names the applications that take a changed key from it
//! (`affected`), and marks each of them for a redeploy. Nothing is deployed
//! by a write: the deploy of an application that then succeeds clears its
//! mark.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use oxploy_domain::env::is_valid_env_name;
use oxploy_domain::permissions::{Action, ResourceType, SECRET_MASK};
use oxploy_infra::db::entities::{application, compose};
use oxploy_infra::db::services::core::{
    find_application_by_id, find_compose_by_id, find_organization_by_id, find_server_by_id,
    update_application, update_compose,
};
use oxploy_infra::db::services::env_var::{
    self, APPLICATION, AffectedApplication, COMPOSE, EnvVarInput, EnvVarRecord, ORGANIZATION,
    SERVER, SharedScope,
};
use sea_orm::{EntityTrait, Set, TransactionTrait};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// The resources that have per-variable records.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Resource {
    /// `/applications/{id}`.
    Application,
    /// `/compose/{id}`.
    Compose,
    /// `/organizations/{id}`: the variables of a team.
    Organization,
    /// `/servers/{id}`: the variables of a server.
    Server,
}

impl Resource {
    pub(crate) fn kind(self) -> &'static str {
        match self {
            Self::Application => APPLICATION,
            Self::Compose => COMPOSE,
            Self::Organization => ORGANIZATION,
            Self::Server => SERVER,
        }
    }

    fn resource_type(self) -> ResourceType {
        match self {
            Self::Application => ResourceType::Application,
            Self::Compose => ResourceType::Compose,
            Self::Organization => ResourceType::Organization,
            Self::Server => ResourceType::Server,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Compose => "compose",
            Self::Organization => "organization",
            Self::Server => "server",
        }
    }

    /// Only an application has a preview overlay.
    fn allows_preview(self, preview: bool) -> Result<(), ApiError> {
        if self == Self::Application || !preview {
            return Ok(());
        }
        let what = match self {
            Self::Compose => "a compose has no preview overlay",
            _ => "a shared variable has no preview overlay",
        };
        Err(ApiError::BadRequest(format!("{what}: preview must be false")))
    }

    /// The scope of the variables a team or a server shares; `None` for the
    /// variables of one application or compose.
    fn shared(self) -> Option<SharedScope> {
        match self {
            Self::Organization => Some(SharedScope::Team),
            Self::Server => Some(SharedScope::Server),
            _ => None,
        }
    }
}

/// The order of a list: the one it was given, or by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// The order of the list, as it was saved.
    #[default]
    Saved,
    /// By name.
    Alpha,
}

/// The scope a route works on: the production variables of the resource, or
/// the preview overlay of an application.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ScopeQuery {
    /// The preview overlay of an application, instead of its production
    /// variables.
    pub preview: bool,
}

/// The query of the list and the export routes.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields, default)]
pub struct ListQuery {
    /// The preview overlay of an application, instead of its production
    /// variables.
    pub preview: bool,
    /// The order of the answer: `saved`, the one it was given, or `alpha`,
    /// by name.
    #[param(value_type = String)]
    pub order: Order,
}

/// The body of `POST /{resource}/{id}/env-vars`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateVariableRequest {
    /// Variable name.
    pub key: String,
    /// The value.
    pub value: String,
    /// The build of the application gets the variable. On unless `false`.
    #[serde(default = "default_true")]
    pub build_time: bool,
    /// The container of the application gets the variable. On unless `false`.
    #[serde(default = "default_true")]
    pub runtime: bool,
    /// A deploy leaves the value as it is.
    #[serde(default)]
    pub literal: bool,
    /// The variable belongs to the preview overlay of an application.
    #[serde(default)]
    pub preview: bool,
    /// Where the variable stands in the list; the end when unset.
    #[serde(default)]
    pub sort_order: Option<i32>,
}

/// The body of `PATCH /{resource}/{id}/env-vars/{var_id}`: each field that is
/// set replaces the stored one.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
#[derive(utoipa::ToSchema)]
pub struct UpdateVariableRequest {
    /// Variable name.
    pub key: Option<String>,
    /// The value.
    pub value: Option<String>,
    /// The build of the application gets the variable.
    pub build_time: Option<bool>,
    /// The container of the application gets the variable.
    pub runtime: Option<bool>,
    /// A deploy leaves the value as it is.
    pub literal: Option<bool>,
    /// Where the variable stands in the list.
    pub sort_order: Option<i32>,
}

/// One variable of a bulk update: the record `id` names, or else the record
/// of `key`, or else a new one.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct BulkVariable {
    /// The record to change; unset to change the record of `key`, or to add
    /// one.
    pub id: Option<String>,
    /// Variable name.
    pub key: String,
    /// The value.
    pub value: String,
    /// The build of the application gets the variable.
    #[serde(default)]
    pub build_time: Option<bool>,
    /// The container of the application gets the variable.
    #[serde(default)]
    pub runtime: Option<bool>,
    /// A deploy leaves the value as it is.
    #[serde(default)]
    pub literal: Option<bool>,
    /// Where the variable stands in the list; its place does not change when
    /// unset.
    #[serde(default)]
    pub sort_order: Option<i32>,
}

/// The body of `POST /{resource}/{id}/env-vars/bulk`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct BulkRequest {
    /// The variables to change, add or sort.
    pub variables: Vec<BulkVariable>,
    /// The preview overlay of an application, instead of its production
    /// variables.
    #[serde(default)]
    pub preview: bool,
}

/// The body of `POST /{resource}/{id}/env-vars/import`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportRequest {
    /// The `.env` text, which stands for the whole set of variables.
    pub env: String,
    /// The preview overlay of an application, instead of its production
    /// variables.
    #[serde(default)]
    pub preview: bool,
}

/// The query of `DELETE /{resource}/{id}/env-vars/{var_id}`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields, default)]
pub struct DeleteQuery {
    /// Must be `true`: the variable is forgotten.
    pub confirm: Option<bool>,
    /// The preview overlay of an application, instead of its production
    /// variables.
    pub preview: bool,
}

/// One variable of an answer.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct VariableResponse {
    /// `null` for a line of the older blob that has no record yet.
    pub id: Option<String>,
    /// Variable name.
    pub key: String,
    /// The value, or `********` for a caller whose token cannot read it.
    pub value: String,
    /// The build of the application gets the variable.
    pub build_time: bool,
    /// The container of the application gets the variable.
    pub runtime: bool,
    /// The value has a line break.
    pub multiline: bool,
    /// A deploy leaves the value as it is.
    pub literal: bool,
    /// The variable belongs to the preview overlay of an application.
    pub preview: bool,
    /// Where the variable stands in the list.
    pub sort_order: i32,
}

/// The variables of a resource as a list answers them.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct VariableListResponse {
    /// The variables in the list.
    pub variables: Vec<VariableResponse>,
    /// Whether the list was read in preview mode.
    pub preview: bool,
    /// Whether secret values are masked.
    pub masked: bool,
    /// The applications a change to a shared variable reaches.
    pub affected: Vec<AffectedApplication>,
}

/// A written variable, with the applications a change of a shared variable
/// reaches.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct WrittenVariableResponse {
    /// The saved variable.
    #[serde(flatten)]
    pub variable: VariableResponse,
    /// The applications a change reaches, where it reaches any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub affected: Option<Vec<AffectedApplication>>,
}

/// The variables of a resource after a bulk or import write.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct BulkVariablesResponse {
    /// The variables as they stand after the write.
    pub variables: Vec<VariableResponse>,
    /// Whether the write was a preview.
    pub preview: bool,
    /// The applications the change reaches.
    pub affected: Vec<AffectedApplication>,
}

/// What forgetting one variable answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DeletedVariableResponse {
    /// Whether the variable was removed.
    pub ok: bool,
    /// The key that was removed.
    pub removed: String,
    /// The applications the removal reaches.
    pub affected: Vec<AffectedApplication>,
}

/// The variables of a resource as `.env` text.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ExportVariablesResponse {
    /// The variables as `.env` text.
    pub env: String,
    /// Whether the export is in preview mode.
    pub preview: bool,
    /// Whether secret values are masked.
    pub masked: bool,
}

fn default_true() -> bool {
    true
}

fn missing(resource: Resource, id: &str) -> ApiError {
    ApiError::NotFound(format!("{} {id} not found", resource.label()))
}

fn no_variable(resource: Resource, var_id: &str) -> ApiError {
    ApiError::NotFound(format!("variable {var_id} not found on this {}", resource.label()))
}

fn label(resource: Resource, id: &str) -> String {
    format!("{} {id}", resource.label())
}

fn bad_name(key: &str) -> ApiError {
    super::field_validation_error("key", format!("not a variable name: {key:?}"))
}

fn bad_text(error: oxploy_domain::env::EnvFormatError) -> ApiError {
    super::field_validation_error("env", error.to_string())
}

fn response(record: &EnvVarRecord, unmasked: bool, preview: bool) -> VariableResponse {
    let value = match (!unmasked, record.value.is_empty()) {
        (true, false) => SECRET_MASK.to_owned(),
        _ => record.value.clone(),
    };
    VariableResponse {
        id: record.id.clone(),
        key: record.key.clone(),
        value,
        build_time: record.is_build_time,
        runtime: record.is_runtime,
        multiline: record.is_multiline,
        literal: record.is_literal,
        preview,
        sort_order: record.sort_order,
    }
}

pub(crate) fn inputs(records: &[EnvVarRecord]) -> Vec<EnvVarInput> {
    records
        .iter()
        .map(|record| EnvVarInput {
            id: record.id.clone(),
            key: record.key.clone(),
            value: record.value.clone(),
            is_build_time: record.is_build_time,
            is_runtime: record.is_runtime,
            is_literal: record.is_literal,
        })
        .collect()
}

/// The environment of the resource, and the `env` blob it stores.
pub(crate) async fn load(
    state: &AppState,
    resource: Resource,
    id: &str,
) -> Result<(String, Option<String>), ApiError> {
    match resource {
        Resource::Application => {
            let app = find_application_by_id(&state.db, id)
                .await?
                .ok_or_else(|| missing(resource, id))?;
            Ok((app.environment_id, app.env))
        }
        Resource::Compose => {
            let row =
                find_compose_by_id(&state.db, id).await?.ok_or_else(|| missing(resource, id))?;
            Ok((row.environment_id, row.env))
        }
        // A shared scope has no blob, and [`shared_access`] checks its owner.
        Resource::Organization | Resource::Server => Ok((id.to_owned(), None)),
    }
}

/// The variables of the scope as they are now: the records over the lines of
/// the blob.
pub(crate) async fn current(
    state: &AppState,
    resource: Resource,
    id: &str,
    preview: bool,
    blob: Option<&str>,
) -> Result<Vec<EnvVarRecord>, ApiError> {
    let key = state.encryption_key.as_deref().map(Vec::as_slice);
    // The blob a scope reads its lines from is that scope's own: the
    // preview overlay reads `preview_env`, never the production `env`
    // the caller loaded. Reading the production blob for the preview
    // scope merged every production variable that has no preview row
    // into the overlay, and the next preview write stored them there.
    let preview_blob;
    let blob = if preview && matches!(resource, Resource::Application) {
        preview_blob = find_application_by_id(&state.db, id).await?.and_then(|app| app.preview_env);
        preview_blob.as_deref()
    } else {
        blob
    };
    let records = env_var::variables(&state.db, key, resource.kind(), id, preview, blob).await?;
    Ok(records)
}

/// Store `inputs` as the records of the scope, and the blob of the resource
/// as their `.env` text, in one transaction.
async fn store(
    state: &AppState,
    resource: Resource,
    id: &str,
    preview: bool,
    inputs: &[EnvVarInput],
) -> Result<Vec<EnvVarRecord>, ApiError> {
    let key = state.encryption_key.as_deref().map(Vec::as_slice);
    let tx = state.db.begin().await?;
    let records = env_var::replace_all(&tx, key, resource.kind(), id, preview, inputs).await?;
    match resource {
        Resource::Application => {
            let existing = application::Entity::find_by_id(id.to_owned())
                .one(&tx)
                .await?
                .ok_or_else(|| missing(resource, id))?;
            let text = env_var::sealed_export_text(key, &records)?;
            let mut active: application::ActiveModel = existing.into();
            if preview {
                active.preview_env = Set(Some(text));
            } else {
                active.env = Set(Some(text));
            }
            update_application(&tx, active).await?;
        }
        Resource::Compose => {
            let existing = compose::Entity::find_by_id(id.to_owned())
                .one(&tx)
                .await?
                .ok_or_else(|| missing(resource, id))?;
            let text = super::compose::sealed_env_text(state, existing.env.as_deref(), &records)?;
            let mut active: compose::ActiveModel = existing.into();
            active.env = Set(Some(text));
            update_compose(&tx, active).await?;
        }
        // A shared scope has no blob to write back.
        Resource::Organization | Resource::Server => {}
    }
    tx.commit().await?;
    Ok(records)
}

/// Store `inputs` as the whole set of a scope, and name what a change
/// reaches. For the variables of a team or of a server that is every
/// application that takes a key the write changed from the scope, and each
/// of them is marked for a redeploy; a write that changes nothing reaches
/// none. Nothing is deployed here.
pub(crate) async fn save(
    state: &AppState,
    resource: Resource,
    id: &str,
    preview: bool,
    before: &[EnvVarRecord],
    inputs: &[EnvVarInput],
) -> Result<(Vec<EnvVarRecord>, Vec<AffectedApplication>), ApiError> {
    let mut kept = inputs.to_vec();
    env_var::keep_masked(&mut kept, before);
    let inputs = kept.as_slice();
    let stored = store(state, resource, id, preview, inputs).await?;
    let Some(scope) = resource.shared() else {
        return Ok((stored, Vec::new()));
    };
    let changed = env_var::changed_keys(before, inputs);
    if changed.is_empty() {
        return Ok((stored, Vec::new()));
    }
    let affected = env_var::affected(&state.db, scope, id, &changed).await?;
    let application_ids =
        affected.iter().map(|application| application.application_id.clone()).collect::<Vec<_>>();
    env_var::mark_for_redeploy(&state.db, &application_ids).await?;
    let affected = affected
        .into_iter()
        .map(|mut application| {
            application.needs_redeploy = true;
            application
        })
        .collect();
    Ok((stored, affected))
}

/// The applications that take at least one variable of a shared scope, with
/// whether a change waits for their deploy.
async fn affected_of_all(
    state: &AppState,
    resource: Resource,
    id: &str,
    records: &[EnvVarRecord],
) -> Result<Vec<AffectedApplication>, ApiError> {
    let Some(scope) = resource.shared() else {
        return Ok(Vec::new());
    };
    let keys = records.iter().map(|record| record.key.clone()).collect::<Vec<_>>();
    env_var::affected(&state.db, scope, id, &keys).await.map_err(ApiError::from)
}

/// A written variable as the answer of a write, with the applications a
/// change of a shared variable reaches where the scope is shared.
fn written(
    record: &EnvVarRecord,
    resource: Resource,
    preview: bool,
    affected: &[AffectedApplication],
) -> WrittenVariableResponse {
    WrittenVariableResponse {
        variable: response(record, true, preview),
        affected: resource.shared().map(|_| affected.to_vec()),
    }
}

/// Check that the caller may change the variables of a team or of a server:
/// the owner is in the caller's organization, and the caller may update that
/// kind of resource. A server must also be in the caller's resource scope.
async fn shared_access(
    auth: &AuthUser,
    state: &AppState,
    resource: Resource,
    id: &str,
) -> Result<(), ApiError> {
    auth.require_permission(Action::Update, resource.resource_type())?;
    match resource {
        Resource::Organization => {
            let organization = find_organization_by_id(&state.db, id)
                .await?
                .ok_or_else(|| missing(resource, id))?;
            auth.require_org_match(&organization.id, resource.label())
        }
        Resource::Server => {
            let server =
                find_server_by_id(&state.db, id).await?.ok_or_else(|| missing(resource, id))?;
            auth.require_org_match(&server.organization_id, resource.label())?;
            if auth.can_access_server(&server.server_id) {
                Ok(())
            } else {
                Err(missing(resource, id))
            }
        }
        _ => Ok(()),
    }
}

/// Check that the caller may change the variables of the resource, and return
/// its environment and its blob.
pub(crate) async fn write_access(
    auth: &AuthUser,
    state: &AppState,
    resource: Resource,
    id: &str,
) -> Result<(String, Option<String>), ApiError> {
    auth.require_permission(Action::Update, resource.resource_type())?;
    if resource.shared().is_some() {
        shared_access(auth, state, resource, id).await?;
    }
    let (environment_id, blob) = load(state, resource, id).await?;
    if resource.shared().is_some() {
        return Ok((environment_id, blob));
    }
    auth.require_env_and_service_access(
        &state.db,
        &environment_id,
        id,
        Action::Update,
        &label(resource, id),
    )
    .await?;
    Ok((environment_id, blob))
}

/// Check that the caller may read the variables of the resource. Returns
/// whether it may read the values, with the blob.
pub(crate) async fn read_access(
    auth: &AuthUser,
    state: &AppState,
    resource: Resource,
    id: &str,
) -> Result<(bool, Option<String>), ApiError> {
    let unmasked = auth.require_env_read_access(resource.resource_type())?;
    let (environment_id, blob) = load(state, resource, id).await?;
    if resource.shared().is_some() {
        shared_access(auth, state, resource, id).await?;
        return Ok((unmasked, blob));
    }
    let action = if unmasked { Action::Update } else { Action::Read };
    auth.require_env_and_service_access(
        &state.db,
        &environment_id,
        id,
        action,
        &label(resource, id),
    )
    .await?;
    Ok((unmasked, blob))
}

/// The place in a list of `len` for an order that may be out of range.
fn place(order: i32, len: usize) -> usize {
    usize::try_from(order.max(0)).unwrap_or(len).min(len)
}

/// Refuse a name that another variable of the list has.
fn unique(
    list: &[EnvVarInput],
    name: &str,
    own: Option<usize>,
    resource: Resource,
) -> Result<(), ApiError> {
    if list.iter().enumerate().any(|(index, other)| Some(index) != own && other.key == name) {
        return Err(ApiError::Conflict(format!(
            "a variable named {name} already exists on this {}",
            resource.label()
        )));
    }
    Ok(())
}

/// Store a pasted `.env` text, which stands for the whole set of the
/// production variables of the resource. A key that has a record keeps the
/// flags the text cannot carry.
pub async fn import_lines(
    state: &AppState,
    resource: Resource,
    id: &str,
    text: &str,
) -> Result<Vec<EnvVarRecord>, ApiError> {
    let (_, blob) = load(state, resource, id).await?;
    let records = current(state, resource, id, false, blob.as_deref()).await?;
    let inputs = env_var::import_inputs(text, &records).map_err(bad_text)?;
    store(state, resource, id, false, &inputs).await
}

/// The production variables of the resource with every value masked, as
/// `KEY=VALUE` lines, for a caller whose token cannot read them.
///
/// A value with line breaks is masked as a whole: masking the blob line by
/// line would show every line of it but the first.
pub async fn masked_text(
    state: &AppState,
    resource: Resource,
    id: &str,
    blob: Option<&str>,
) -> Result<String, ApiError> {
    let records = current(state, resource, id, false, blob).await?;
    Ok(masked_lines(&records))
}

/// A list with every value masked, as `KEY=VALUE` lines.
fn masked_lines(records: &[EnvVarRecord]) -> String {
    records
        .iter()
        .map(|record| {
            if record.value.is_empty() {
                format!("{}=", record.key)
            } else {
                format!("{}={SECRET_MASK}", record.key)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `GET /{resource}/{id}/env-vars`.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id))]
pub async fn list(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListQuery>,
) -> Result<Json<VariableListResponse>, ApiError> {
    resource.allows_preview(query.preview)?;
    let (unmasked, blob) = read_access(&auth, &state, resource, &id).await?;
    let mut records = current(&state, resource, &id, query.preview, blob.as_deref()).await?;
    if query.order == Order::Alpha {
        records.sort_by(|a, b| a.key.cmp(&b.key));
    }
    let variables =
        records.iter().map(|record| response(record, unmasked, query.preview)).collect::<Vec<_>>();
    let affected = affected_of_all(&state, resource, &id, &records).await?;
    Ok(Json(VariableListResponse {
        variables,
        preview: query.preview,
        masked: !unmasked,
        affected,
    }))
}

/// `POST /{resource}/{id}/env-vars`.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id))]
pub async fn create(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateVariableRequest>,
) -> Result<(StatusCode, Json<WrittenVariableResponse>), ApiError> {
    let (_, blob) = write_access(&auth, &state, resource, &id).await?;
    resource.allows_preview(body.preview)?;
    let name = body.key.trim();
    if !is_valid_env_name(name) {
        return Err(bad_name(&body.key));
    }
    let records = current(&state, resource, &id, body.preview, blob.as_deref()).await?;
    let mut list = inputs(&records);
    unique(&list, name, None, resource)?;
    let at = body.sort_order.map_or(list.len(), |order| place(order, list.len()));
    list.insert(
        at,
        EnvVarInput {
            id: None,
            key: name.to_owned(),
            value: body.value,
            is_build_time: body.build_time,
            is_runtime: body.runtime,
            is_literal: body.literal,
        },
    );
    let (stored, affected) = save(&state, resource, &id, body.preview, &records, &list).await?;
    let record = stored
        .get(at)
        .ok_or_else(|| ApiError::Internal("the stored variables came back short".to_owned()))?;
    Ok((StatusCode::CREATED, Json(written(record, resource, body.preview, &affected))))
}

/// `PATCH /{resource}/{id}/env-vars/{var_id}`.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id, variable_id = %var_id))]
pub async fn update(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, var_id)): Path<(String, String)>,
    Query(query): Query<ScopeQuery>,
    Json(body): Json<UpdateVariableRequest>,
) -> Result<Json<WrittenVariableResponse>, ApiError> {
    let (_, blob) = write_access(&auth, &state, resource, &id).await?;
    resource.allows_preview(query.preview)?;
    let preview = query.preview;
    let records = current(&state, resource, &id, preview, blob.as_deref()).await?;
    let at = records
        .iter()
        .position(|record| record.id.as_deref() == Some(var_id.as_str()))
        .ok_or_else(|| no_variable(resource, &var_id))?;
    let mut list = inputs(&records);
    {
        let target = &mut list[at];
        if let Some(value) = body.value {
            target.value = value;
        }
        if let Some(flag) = body.build_time {
            target.is_build_time = flag;
        }
        if let Some(flag) = body.runtime {
            target.is_runtime = flag;
        }
        if let Some(flag) = body.literal {
            target.is_literal = flag;
        }
    }
    if let Some(key) = body.key {
        let name = key.trim();
        if !is_valid_env_name(name) {
            return Err(bad_name(&key));
        }
        unique(&list, name, Some(at), resource)?;
        name.clone_into(&mut list[at].key);
    }
    if let Some(order) = body.sort_order {
        let moved = list.remove(at);
        list.insert(place(order, list.len()), moved);
    }
    let (stored, affected) = save(&state, resource, &id, preview, &records, &list).await?;
    let record = stored
        .iter()
        .find(|record| record.id.as_deref() == Some(var_id.as_str()))
        .ok_or_else(|| ApiError::Internal("the stored variables came back short".to_owned()))?;
    Ok(Json(written(record, resource, preview, &affected)))
}

/// `DELETE /{resource}/{id}/env-vars/{var_id}`.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id, variable_id = %var_id))]
pub async fn delete(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, var_id)): Path<(String, String)>,
    Query(query): Query<DeleteQuery>,
) -> Result<Json<DeletedVariableResponse>, ApiError> {
    if query.confirm != Some(true) {
        return Err(super::field_validation_error(
            "confirm",
            "must be true: the variable is forgotten, and a deploy after it no longer passes it"
                .to_owned(),
        ));
    }
    let (_, blob) = write_access(&auth, &state, resource, &id).await?;
    resource.allows_preview(query.preview)?;
    let records = current(&state, resource, &id, query.preview, blob.as_deref()).await?;
    let at = records
        .iter()
        .position(|record| record.id.as_deref() == Some(var_id.as_str()))
        .ok_or_else(|| no_variable(resource, &var_id))?;
    let mut list = inputs(&records);
    list.remove(at);
    let (_, affected) = save(&state, resource, &id, query.preview, &records, &list).await?;
    Ok(Json(DeletedVariableResponse { ok: true, removed: var_id, affected }))
}

/// `POST /{resource}/{id}/env-vars/bulk`: every variable is changed where the
/// scope has its record or its name, and added where it has neither.
///
/// Then the variables that give `sort_order` stand at that place, the others
/// around them as they were.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id))]
pub async fn bulk(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<BulkRequest>,
) -> Result<Json<BulkVariablesResponse>, ApiError> {
    let (_, blob) = write_access(&auth, &state, resource, &id).await?;
    resource.allows_preview(body.preview)?;
    let records = current(&state, resource, &id, body.preview, blob.as_deref()).await?;
    let mut list = inputs(&records);
    let mut touched: Vec<usize> = Vec::with_capacity(body.variables.len());
    let mut moves: Vec<(usize, i32)> = Vec::new();
    for item in body.variables {
        let name = item.key.trim();
        if !is_valid_env_name(name) {
            return Err(bad_name(&item.key));
        }
        let is_untouched = |index: usize| !touched.contains(&index);
        let at = if let Some(var_id) = item.id.as_deref() {
            let at = list
                .iter()
                .enumerate()
                .find(|(index, _)| {
                    records[*index].id.as_deref() == Some(var_id) && is_untouched(*index)
                })
                .map(|(index, _)| index)
                .ok_or_else(|| no_variable(resource, var_id))?;
            unique(&list, name, Some(at), resource)?;
            let target = &mut list[at];
            name.clone_into(&mut target.key);
            target.value = item.value;
            at
        } else {
            let found = list
                .iter()
                .enumerate()
                .find(|(index, other)| other.key == name && is_untouched(*index))
                .map(|(index, _)| index);
            if let Some(at) = found {
                list[at].value = item.value;
                at
            } else {
                unique(&list, name, None, resource)?;
                list.push(EnvVarInput {
                    id: None,
                    key: name.to_owned(),
                    value: item.value,
                    is_build_time: true,
                    is_runtime: true,
                    is_literal: false,
                });
                list.len() - 1
            }
        };
        let target = &mut list[at];
        if let Some(flag) = item.build_time {
            target.is_build_time = flag;
        }
        if let Some(flag) = item.runtime {
            target.is_runtime = flag;
        }
        if let Some(flag) = item.literal {
            target.is_literal = flag;
        }
        if let Some(order) = item.sort_order {
            moves.push((at, order));
        }
        touched.push(at);
    }
    // The places are those of the list before any move, so the moved ones come
    // out from the end first.
    moves.sort_unstable_by(|(one, _), (other, _)| other.cmp(one));
    let mut moved = Vec::with_capacity(moves.len());
    for (at, order) in moves {
        moved.push((list.remove(at), order));
    }
    moved.sort_unstable_by_key(|(_, order)| *order);
    for (input, order) in moved {
        list.insert(place(order, list.len()), input);
    }
    let (stored, affected) = save(&state, resource, &id, body.preview, &records, &list).await?;
    let variables =
        stored.iter().map(|record| response(record, true, body.preview)).collect::<Vec<_>>();
    Ok(Json(BulkVariablesResponse { variables, preview: body.preview, affected }))
}

/// `POST /{resource}/{id}/env-vars/import`.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id))]
pub async fn import_env(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ImportRequest>,
) -> Result<Json<BulkVariablesResponse>, ApiError> {
    let (_, blob) = write_access(&auth, &state, resource, &id).await?;
    resource.allows_preview(body.preview)?;
    let records = current(&state, resource, &id, body.preview, blob.as_deref()).await?;
    let inputs = env_var::import_inputs(&body.env, &records).map_err(bad_text)?;
    let (stored, affected) = save(&state, resource, &id, body.preview, &records, &inputs).await?;
    let variables =
        stored.iter().map(|record| response(record, true, body.preview)).collect::<Vec<_>>();
    Ok(Json(BulkVariablesResponse { variables, preview: body.preview, affected }))
}

/// `GET /{resource}/{id}/env-vars/export`.
#[instrument(skip_all, fields(resource = ?resource, resource_id = %id))]
pub async fn export_env(
    resource: Resource,
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<ListQuery>,
) -> Result<Json<ExportVariablesResponse>, ApiError> {
    resource.allows_preview(query.preview)?;
    let (unmasked, blob) = read_access(&auth, &state, resource, &id).await?;
    let records = current(&state, resource, &id, query.preview, blob.as_deref()).await?;
    let text = if unmasked { env_var::export_text(&records) } else { masked_lines(&records) };
    Ok(Json(ExportVariablesResponse { env: text, preview: query.preview, masked: !unmasked }))
}

/// `GET /applications/{id}/env-vars`.
#[utoipa::path(
    get,
    path = "/applications/{id}/env-vars",
    operation_id = "env_vars_list_application",
    tag = "env_vars",
    params(("id" = String, Path), ListQuery),
    responses((status = OK, body = VariableListResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_application(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    query: Query<ListQuery>,
) -> Result<Json<VariableListResponse>, ApiError> {
    list(Resource::Application, auth, state, path, query).await
}

/// `POST /applications/{id}/env-vars`.
#[utoipa::path(
    post,
    path = "/applications/{id}/env-vars",
    operation_id = "env_vars_create_application",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = CreateVariableRequest,
    responses((status = OK, body = WrittenVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_application(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<CreateVariableRequest>,
) -> Result<(StatusCode, Json<WrittenVariableResponse>), ApiError> {
    create(Resource::Application, auth, state, path, body).await
}

/// `PATCH /applications/{id}/env-vars/{var_id}`.
#[utoipa::path(
    patch,
    path = "/applications/{id}/env-vars/{var_id}",
    operation_id = "env_vars_update_application_variable",
    tag = "env_vars",
    params(("id" = String, Path), ("var_id" = String, Path), ScopeQuery),
    request_body = UpdateVariableRequest,
    responses((status = OK, body = WrittenVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_application_variable(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<(String, String)>,
    query: Query<ScopeQuery>,
    body: Json<UpdateVariableRequest>,
) -> Result<Json<WrittenVariableResponse>, ApiError> {
    update(Resource::Application, auth, state, path, query, body).await
}

/// `DELETE /applications/{id}/env-vars/{var_id}`.
#[utoipa::path(
    delete,
    path = "/applications/{id}/env-vars/{var_id}",
    operation_id = "env_vars_delete_application_variable",
    tag = "env_vars",
    params(("id" = String, Path), ("var_id" = String, Path), DeleteQuery),
    responses((status = OK, body = DeletedVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_application_variable(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<(String, String)>,
    query: Query<DeleteQuery>,
) -> Result<Json<DeletedVariableResponse>, ApiError> {
    delete(Resource::Application, auth, state, path, query).await
}

/// `POST /applications/{id}/env-vars/bulk`.
#[utoipa::path(
    post,
    path = "/applications/{id}/env-vars/bulk",
    operation_id = "env_vars_bulk_application",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = BulkRequest,
    responses((status = OK, body = BulkVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn bulk_application(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<BulkRequest>,
) -> Result<Json<BulkVariablesResponse>, ApiError> {
    bulk(Resource::Application, auth, state, path, body).await
}

/// `POST /applications/{id}/env-vars/import`.
#[utoipa::path(
    post,
    path = "/applications/{id}/env-vars/import",
    operation_id = "env_vars_import_application",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = ImportRequest,
    responses((status = OK, body = BulkVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_application(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<ImportRequest>,
) -> Result<Json<BulkVariablesResponse>, ApiError> {
    import_env(Resource::Application, auth, state, path, body).await
}

/// `GET /applications/{id}/env-vars/export`.
#[utoipa::path(
    get,
    path = "/applications/{id}/env-vars/export",
    operation_id = "env_vars_export_application",
    tag = "env_vars",
    params(("id" = String, Path), ListQuery),
    responses((status = OK, body = ExportVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn export_application(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    query: Query<ListQuery>,
) -> Result<Json<ExportVariablesResponse>, ApiError> {
    export_env(Resource::Application, auth, state, path, query).await
}

/// `GET /compose/{id}/env-vars`.
#[utoipa::path(
    get,
    path = "/compose/{id}/env-vars",
    operation_id = "env_vars_list_compose",
    tag = "env_vars",
    params(("id" = String, Path), ListQuery),
    responses((status = OK, body = VariableListResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_compose(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    query: Query<ListQuery>,
) -> Result<Json<VariableListResponse>, ApiError> {
    list(Resource::Compose, auth, state, path, query).await
}

/// `POST /compose/{id}/env-vars`.
#[utoipa::path(
    post,
    path = "/compose/{id}/env-vars",
    operation_id = "env_vars_create_compose",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = CreateVariableRequest,
    responses((status = OK, body = WrittenVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_compose(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<CreateVariableRequest>,
) -> Result<(StatusCode, Json<WrittenVariableResponse>), ApiError> {
    create(Resource::Compose, auth, state, path, body).await
}

/// `PATCH /compose/{id}/env-vars/{var_id}`.
#[utoipa::path(
    patch,
    path = "/compose/{id}/env-vars/{var_id}",
    operation_id = "env_vars_update_compose_variable",
    tag = "env_vars",
    params(("id" = String, Path), ("var_id" = String, Path), ScopeQuery),
    request_body = UpdateVariableRequest,
    responses((status = OK, body = WrittenVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_compose_variable(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<(String, String)>,
    query: Query<ScopeQuery>,
    body: Json<UpdateVariableRequest>,
) -> Result<Json<WrittenVariableResponse>, ApiError> {
    update(Resource::Compose, auth, state, path, query, body).await
}

/// `DELETE /compose/{id}/env-vars/{var_id}`.
#[utoipa::path(
    delete,
    path = "/compose/{id}/env-vars/{var_id}",
    operation_id = "env_vars_delete_compose_variable",
    tag = "env_vars",
    params(("id" = String, Path), ("var_id" = String, Path), DeleteQuery),
    responses((status = OK, body = DeletedVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_compose_variable(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<(String, String)>,
    query: Query<DeleteQuery>,
) -> Result<Json<DeletedVariableResponse>, ApiError> {
    delete(Resource::Compose, auth, state, path, query).await
}

/// `POST /compose/{id}/env-vars/bulk`.
#[utoipa::path(
    post,
    path = "/compose/{id}/env-vars/bulk",
    operation_id = "env_vars_bulk_compose",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = BulkRequest,
    responses((status = OK, body = BulkVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn bulk_compose(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<BulkRequest>,
) -> Result<Json<BulkVariablesResponse>, ApiError> {
    bulk(Resource::Compose, auth, state, path, body).await
}

/// `POST /compose/{id}/env-vars/import`.
#[utoipa::path(
    post,
    path = "/compose/{id}/env-vars/import",
    operation_id = "env_vars_import_compose",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = ImportRequest,
    responses((status = OK, body = BulkVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_compose(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<ImportRequest>,
) -> Result<Json<BulkVariablesResponse>, ApiError> {
    import_env(Resource::Compose, auth, state, path, body).await
}

/// `GET /compose/{id}/env-vars/export`.
#[utoipa::path(
    get,
    path = "/compose/{id}/env-vars/export",
    operation_id = "env_vars_export_compose",
    tag = "env_vars",
    params(("id" = String, Path), ListQuery),
    responses((status = OK, body = ExportVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn export_compose(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    query: Query<ListQuery>,
) -> Result<Json<ExportVariablesResponse>, ApiError> {
    export_env(Resource::Compose, auth, state, path, query).await
}

/// `GET /organizations/{id}/env-vars`.
#[utoipa::path(
    get,
    path = "/organizations/{id}/env-vars",
    operation_id = "env_vars_list_organization",
    tag = "env_vars",
    params(("id" = String, Path), ListQuery),
    responses((status = OK, body = VariableListResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_organization(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    query: Query<ListQuery>,
) -> Result<Json<VariableListResponse>, ApiError> {
    list(Resource::Organization, auth, state, path, query).await
}

/// `POST /organizations/{id}/env-vars`.
#[utoipa::path(
    post,
    path = "/organizations/{id}/env-vars",
    operation_id = "env_vars_create_organization",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = CreateVariableRequest,
    responses((status = OK, body = WrittenVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_organization(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<CreateVariableRequest>,
) -> Result<(StatusCode, Json<WrittenVariableResponse>), ApiError> {
    create(Resource::Organization, auth, state, path, body).await
}

/// `PATCH /organizations/{id}/env-vars/{var_id}`.
#[utoipa::path(
    patch,
    path = "/organizations/{id}/env-vars/{var_id}",
    operation_id = "env_vars_update_organization_variable",
    tag = "env_vars",
    params(("id" = String, Path), ("var_id" = String, Path), ScopeQuery),
    request_body = UpdateVariableRequest,
    responses((status = OK, body = WrittenVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_organization_variable(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<(String, String)>,
    query: Query<ScopeQuery>,
    body: Json<UpdateVariableRequest>,
) -> Result<Json<WrittenVariableResponse>, ApiError> {
    update(Resource::Organization, auth, state, path, query, body).await
}

/// `DELETE /organizations/{id}/env-vars/{var_id}`.
#[utoipa::path(
    delete,
    path = "/organizations/{id}/env-vars/{var_id}",
    operation_id = "env_vars_delete_organization_variable",
    tag = "env_vars",
    params(("id" = String, Path), ("var_id" = String, Path), DeleteQuery),
    responses((status = OK, body = DeletedVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_organization_variable(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<(String, String)>,
    query: Query<DeleteQuery>,
) -> Result<Json<DeletedVariableResponse>, ApiError> {
    delete(Resource::Organization, auth, state, path, query).await
}

/// `POST /organizations/{id}/env-vars/bulk`.
#[utoipa::path(
    post,
    path = "/organizations/{id}/env-vars/bulk",
    operation_id = "env_vars_bulk_organization",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = BulkRequest,
    responses((status = OK, body = BulkVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn bulk_organization(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<BulkRequest>,
) -> Result<Json<BulkVariablesResponse>, ApiError> {
    bulk(Resource::Organization, auth, state, path, body).await
}

/// `POST /organizations/{id}/env-vars/import`.
#[utoipa::path(
    post,
    path = "/organizations/{id}/env-vars/import",
    operation_id = "env_vars_import_organization",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = ImportRequest,
    responses((status = OK, body = BulkVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_organization(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<ImportRequest>,
) -> Result<Json<BulkVariablesResponse>, ApiError> {
    import_env(Resource::Organization, auth, state, path, body).await
}

/// `GET /organizations/{id}/env-vars/export`.
#[utoipa::path(
    get,
    path = "/organizations/{id}/env-vars/export",
    operation_id = "env_vars_export_organization",
    tag = "env_vars",
    params(("id" = String, Path), ListQuery),
    responses((status = OK, body = ExportVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn export_organization(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    query: Query<ListQuery>,
) -> Result<Json<ExportVariablesResponse>, ApiError> {
    export_env(Resource::Organization, auth, state, path, query).await
}

/// `GET /servers/{id}/env-vars`.
#[utoipa::path(
    get,
    path = "/servers/{id}/env-vars",
    operation_id = "env_vars_list_server",
    tag = "env_vars",
    params(("id" = String, Path), ListQuery),
    responses((status = OK, body = VariableListResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_server(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    query: Query<ListQuery>,
) -> Result<Json<VariableListResponse>, ApiError> {
    list(Resource::Server, auth, state, path, query).await
}

/// `POST /servers/{id}/env-vars`.
#[utoipa::path(
    post,
    path = "/servers/{id}/env-vars",
    operation_id = "env_vars_create_server",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = CreateVariableRequest,
    responses((status = OK, body = WrittenVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_server(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<CreateVariableRequest>,
) -> Result<(StatusCode, Json<WrittenVariableResponse>), ApiError> {
    create(Resource::Server, auth, state, path, body).await
}

/// `PATCH /servers/{id}/env-vars/{var_id}`.
#[utoipa::path(
    patch,
    path = "/servers/{id}/env-vars/{var_id}",
    operation_id = "env_vars_update_server_variable",
    tag = "env_vars",
    params(("id" = String, Path), ("var_id" = String, Path), ScopeQuery),
    request_body = UpdateVariableRequest,
    responses((status = OK, body = WrittenVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_server_variable(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<(String, String)>,
    query: Query<ScopeQuery>,
    body: Json<UpdateVariableRequest>,
) -> Result<Json<WrittenVariableResponse>, ApiError> {
    update(Resource::Server, auth, state, path, query, body).await
}

/// `DELETE /servers/{id}/env-vars/{var_id}`.
#[utoipa::path(
    delete,
    path = "/servers/{id}/env-vars/{var_id}",
    operation_id = "env_vars_delete_server_variable",
    tag = "env_vars",
    params(("id" = String, Path), ("var_id" = String, Path), DeleteQuery),
    responses((status = OK, body = DeletedVariableResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_server_variable(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<(String, String)>,
    query: Query<DeleteQuery>,
) -> Result<Json<DeletedVariableResponse>, ApiError> {
    delete(Resource::Server, auth, state, path, query).await
}

/// `POST /servers/{id}/env-vars/bulk`.
#[utoipa::path(
    post,
    path = "/servers/{id}/env-vars/bulk",
    operation_id = "env_vars_bulk_server",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = BulkRequest,
    responses((status = OK, body = BulkVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn bulk_server(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<BulkRequest>,
) -> Result<Json<BulkVariablesResponse>, ApiError> {
    bulk(Resource::Server, auth, state, path, body).await
}

/// `POST /servers/{id}/env-vars/import`.
#[utoipa::path(
    post,
    path = "/servers/{id}/env-vars/import",
    operation_id = "env_vars_import_server",
    tag = "env_vars",
    params(("id" = String, Path)),
    request_body = ImportRequest,
    responses((status = OK, body = BulkVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn import_server(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    body: Json<ImportRequest>,
) -> Result<Json<BulkVariablesResponse>, ApiError> {
    import_env(Resource::Server, auth, state, path, body).await
}

/// `GET /servers/{id}/env-vars/export`.
#[utoipa::path(
    get,
    path = "/servers/{id}/env-vars/export",
    operation_id = "env_vars_export_server",
    tag = "env_vars",
    params(("id" = String, Path), ListQuery),
    responses((status = OK, body = ExportVariablesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn export_server(
    auth: AuthUser,
    state: State<AppState>,
    path: Path<String>,
    query: Query<ListQuery>,
) -> Result<Json<ExportVariablesResponse>, ApiError> {
    export_env(Resource::Server, auth, state, path, query).await
}
