//! Builders: the machines builds run on (BLD-022, P05.S14).
//!
//! A builder is a row of its own: a server Oxploy reaches over SSH, or an
//! AWS account with its EC2 settings, which starts an instance for each run
//! of a build that names the builder and terminates it when the run ends
//! (`oxploy_jobs::cloud_builder`). A build names one with `builderId`.
//!
//! The routes need the permissions of a server: a builder is a machine that
//! builds run on.

#![allow(missing_docs)]

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use oxploy_domain::cloud_builder::{
    AwsBuilder, AwsCredentials, BuilderDefinition, BuilderType, ServerBuilder, validate_builder,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::builder;
use oxploy_infra::db::entities::enums::BuilderTypeEnum;
use oxploy_infra::db::services::core::{find_server_by_id, generate_id};
use oxploy_infra::db::services::infra::{
    count_live_cloud_instances, find_builder_by_id, find_builders,
};
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, ModelTrait, PaginatorTrait, QueryFilter, Set,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::{field_validation_error, network::deserialize_nullable_string};
use crate::state::AppState;
use oxploy_jobs::cloud_builder::{aws_settings_of, server_of};

/// A builder as the API shows it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuilderResponse {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    /// What it is: a server, or AWS.
    #[schema(value_type = String)]
    pub builder_type: BuilderType,
    /// The server of a server builder.
    pub server_id: Option<String>,
    /// The EC2 settings of an AWS builder.
    #[schema(value_type = Option<Object>)]
    pub aws: Option<AwsBuilder>,
    /// Whether the keys of an AWS builder are stored. They are never sent back.
    pub has_credentials: bool,
    pub created_at: String,
    pub updated_at: String,
}

impl From<builder::Model> for BuilderResponse {
    fn from(m: builder::Model) -> Self {
        let (server_id, aws) = match m.builder_type {
            BuilderTypeEnum::Server => (
                serde_json::from_value::<ServerBuilder>(m.config.clone()).ok().map(|s| s.server_id),
                None,
            ),
            BuilderTypeEnum::Aws => {
                (None, serde_json::from_value::<AwsBuilder>(m.config.clone()).ok())
            }
        };
        Self {
            id: m.builder_id,
            name: m.name,
            description: m.description,
            builder_type: match m.builder_type {
                BuilderTypeEnum::Server => BuilderType::Server,
                BuilderTypeEnum::Aws => BuilderType::Aws,
            },
            server_id,
            aws,
            has_credentials: m.credentials.as_deref().is_some_and(|c| !c.is_empty()),
            created_at: rfc3339(m.created_at),
            updated_at: rfc3339(m.updated_at),
        }
    }
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}

/// The body of `POST /builders`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateBuilderRequest {
    pub name: String,
    pub description: Option<String>,
    /// What the builder is: `server` or `aws`.
    #[schema(value_type = String)]
    pub builder_type: BuilderType,
    /// The server a server builder builds on.
    pub server_id: Option<String>,
    /// The EC2 settings of an AWS builder.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub aws: Option<AwsBuilder>,
    /// The keys of an AWS builder.
    pub access_key_id: Option<String>,
    /// The keys of an AWS builder.
    pub secret_access_key: Option<String>,
}

/// The body of `PATCH /builders/{id}`. A field left out is unchanged. The
/// name and the type stay: builds name the builder by them.
#[derive(Debug, Default, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateBuilderRequest {
    pub description: Option<String>,
    #[serde(default, deserialize_with = "deserialize_nullable_string")]
    pub server_id: Option<Option<String>>,
    /// The EC2 settings, as a whole.
    #[schema(value_type = Option<Object>)]
    pub aws: Option<AwsBuilder>,
    /// New keys, both at once.
    pub access_key_id: Option<String>,
    pub secret_access_key: Option<String>,
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim().to_owned();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn not_found(id: &str) -> ApiError {
    ApiError::NotFound(format!("builder {id} not found"))
}

async fn find(state: &AppState, id: &str) -> Result<builder::Model, ApiError> {
    find_builder_by_id(&state.db, id).await?.ok_or_else(|| not_found(id))
}

fn job_error(error: oxploy_jobs::JobError) -> ApiError {
    ApiError::Internal(error.to_string())
}

/// The keys a request carries: both, or none.
fn credentials_of(
    access_key_id: Option<String>,
    secret_access_key: Option<String>,
) -> Result<Option<AwsCredentials>, ApiError> {
    match (access_key_id, secret_access_key) {
        (Some(access_key_id), Some(secret_access_key)) => Ok(Some(AwsCredentials {
            access_key_id: access_key_id.trim().to_owned(),
            secret_access_key: secret_access_key.trim().to_owned(),
        })),
        (None, None) => Ok(None),
        _ => Err(field_validation_error(
            "secret_access_key",
            "access_key_id and secret_access_key go together".to_owned(),
        )),
    }
}

fn refused(error: oxploy_domain::cloud_builder::BuilderError) -> ApiError {
    let message = error.0;
    let field = [
        "name",
        "server_id",
        "aws",
        "region",
        "instance_type",
        "ami_id",
        "subnet_id",
        "key_pair_name",
        "assign_public_ip",
        "use_public_ip",
        "security_group_ids",
        "user_data",
        "ssh_user",
        "ssh_key_id",
        "access_key_id",
        "secret_access_key",
    ]
    .into_iter()
    .find(|field| message.starts_with(field) && message[field.len()..].starts_with([':', ' ']))
    .unwrap_or("builder");
    field_validation_error(field, message)
}

/// Refuse a builder that cannot run: `422`, on the field the fault is on.
fn check(definition: &BuilderDefinition<'_>) -> Result<(), ApiError> {
    validate_builder(definition).map_err(refused)
}

/// The settings a server builder and an AWS builder are stored as.
fn stored_config(
    kind: BuilderType,
    server_id: Option<&str>,
    aws: Option<&AwsBuilder>,
) -> Result<serde_json::Value, ApiError> {
    let encoded = match kind {
        BuilderType::Server => serde_json::to_value(ServerBuilder {
            server_id: server_id.unwrap_or_default().to_owned(),
        }),
        BuilderType::Aws => serde_json::to_value(aws.cloned().unwrap_or_default()),
    };
    encoded.map_err(|e| ApiError::Internal(format!("builder could not be encoded: {e}")))
}

fn api_type(stored: BuilderTypeEnum) -> BuilderType {
    match stored {
        BuilderTypeEnum::Server => BuilderType::Server,
        BuilderTypeEnum::Aws => BuilderType::Aws,
    }
}

/// The server, or the SSH key, that the builder names must exist.
async fn referenced_exist(
    state: &AppState,
    kind: BuilderType,
    server_id: Option<&str>,
    aws: Option<&AwsBuilder>,
) -> Result<(), ApiError> {
    if kind == BuilderType::Server {
        let server_id = server_id.unwrap_or_default().trim();
        if find_server_by_id(&state.db, server_id).await?.is_none() {
            return Err(field_validation_error(
                "server_id",
                format!("server {server_id} not found"),
            ));
        }
    }
    if let Some(aws) = aws
        && oxploy_infra::db::entities::ssh_key::Entity::find_by_id(aws.ssh_key_id.trim())
            .one(&state.db)
            .await?
            .is_none()
    {
        return Err(field_validation_error(
            "ssh_key_id",
            format!("ssh key {} not found", aws.ssh_key_id.trim()),
        ));
    }
    Ok(())
}

async fn name_taken(state: &AppState, name: &str) -> Result<bool, ApiError> {
    let taken =
        builder::Entity::find().filter(builder::Column::Name.eq(name)).count(&state.db).await?;
    Ok(taken > 0)
}

async fn require_references(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    kind: BuilderType,
    server_id: Option<&str>,
    aws: Option<&AwsBuilder>,
) -> Result<(), ApiError> {
    if kind == BuilderType::Server {
        return crate::tenancy::require_host(auth, db, server_id).await;
    }
    let key = match aws {
        Some(aws) => {
            oxploy_infra::db::entities::ssh_key::Entity::find_by_id(aws.ssh_key_id.trim())
                .one(db)
                .await?
        }
        None => None,
    };
    match key {
        Some(key) => crate::tenancy::require_org(auth, Some(&key.organization_id), "ssh key"),
        None => crate::tenancy::require_operator(auth, db).await,
    }
}

pub(crate) async fn require_builder(
    auth: &AuthUser,
    db: &sea_orm::DatabaseConnection,
    row: &builder::Model,
) -> Result<(), ApiError> {
    let stored = BuilderResponse::from(row.clone());
    let server = match stored.server_id.as_deref() {
        Some(id) => find_server_by_id(db, id).await?,
        None => None,
    };
    let key = match stored.aws.as_ref() {
        Some(aws) => {
            oxploy_infra::db::entities::ssh_key::Entity::find_by_id(aws.ssh_key_id.trim())
                .one(db)
                .await?
        }
        None => None,
    };
    let outcome = if let Some(server) = server {
        crate::tenancy::require_server(auth, db, &server.server_id).await
    } else if let Some(key) = key {
        crate::tenancy::require_org(auth, Some(&key.organization_id), "ssh key")
    } else {
        crate::tenancy::require_operator(auth, db).await
    };
    outcome.map_err(|_| not_found(&row.builder_id))
}

async fn find_for(auth: &AuthUser, state: &AppState, id: &str) -> Result<builder::Model, ApiError> {
    let row = find(state, id).await?;
    require_builder(auth, &state.db, &row).await?;
    Ok(row)
}

/// Refuse a change to a builder while a cloud instance of it exists: one
/// that changed its region or its keys could no longer end the instance.
async fn no_live_instance(state: &AppState, id: &str) -> Result<(), ApiError> {
    if count_live_cloud_instances(&state.db, id).await? > 0 {
        return Err(ApiError::Conflict(
            "a run of this builder has a cloud instance: wait for the run to end".to_owned(),
        ));
    }
    Ok(())
}

/// `GET /builders`: the builders, by name.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/builders",
    operation_id = "builder_list_builders",
    tag = "builder",
    responses((status = OK, body = Vec<BuilderResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_builders(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<BuilderResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let rows = find_builders(&state.db).await?;
    let mut visible = Vec::new();
    for row in rows {
        if require_builder(&auth, &state.db, &row).await.is_ok() {
            visible.push(BuilderResponse::from(row));
        }
    }
    Ok(Json(visible))
}

/// `POST /builders`: make a builder.
#[instrument(skip_all, fields(name = %body.name))]
#[utoipa::path(
    post,
    path = "/builders",
    operation_id = "builder_create_builder",
    tag = "builder",
    request_body = CreateBuilderRequest,
    responses((status = CREATED, body = BuilderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_builder(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateBuilderRequest>,
) -> Result<(StatusCode, Json<BuilderResponse>), ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let name = body.name.trim().to_owned();
    let server_id = body.server_id.as_deref().map(str::trim);
    let credentials = credentials_of(body.access_key_id, body.secret_access_key)?;
    check(&BuilderDefinition {
        name: &name,
        builder_type: body.builder_type,
        server_id,
        aws: body.aws.as_ref(),
        credentials: credentials.as_ref(),
        has_credentials: false,
    })?;
    referenced_exist(&state, body.builder_type, server_id, body.aws.as_ref()).await?;
    require_references(&auth, &state.db, body.builder_type, server_id, body.aws.as_ref()).await?;
    if name_taken(&state, &name).await? {
        return Err(ApiError::Conflict(format!("a builder named {name} exists already")));
    }
    let stored = stored_credentials(&state, credentials.as_ref())?;
    let now = OffsetDateTime::now_utc();
    let saved = builder::ActiveModel {
        builder_id: Set(generate_id()),
        name: Set(name),
        description: Set(body.description.and_then(non_empty)),
        builder_type: Set(match body.builder_type {
            BuilderType::Server => BuilderTypeEnum::Server,
            BuilderType::Aws => BuilderTypeEnum::Aws,
        }),
        config: Set(stored_config(body.builder_type, server_id, body.aws.as_ref())?),
        credentials: Set(stored),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(&state.db)
    .await?;
    Ok((StatusCode::CREATED, Json(saved.into())))
}

/// The keys as they are stored, encrypted; an AWS builder refuses to keep
/// them unencrypted.
fn stored_credentials(
    state: &AppState,
    credentials: Option<&AwsCredentials>,
) -> Result<Option<String>, ApiError> {
    let Some(credentials) = credentials else {
        return Ok(None);
    };
    let Some(key) = state.encryption_key.as_deref() else {
        return Err(ApiError::BadRequest(
            "OXPLOY_DATA_KEY is not set, so the keys of an AWS builder cannot be stored \
             encrypted; set it and try again"
                .to_owned(),
        ));
    };
    let sealed = crate::crypto::encrypt_value(
        Some(key),
        &serde_json::to_string(credentials).map_err(|e| ApiError::Internal(e.to_string()))?,
    )
    .map_err(|e| ApiError::Internal(e.to_string()))?;
    Ok(Some(sealed))
}

/// `GET /builders/{id}`: one builder.
#[instrument(skip_all, fields(builder_id = %id))]
#[utoipa::path(
    get,
    path = "/builders/{id}",
    operation_id = "builder_get_builder",
    tag = "builder",
    params(("id" = String, Path)),
    responses((status = OK, body = BuilderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_builder(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<BuilderResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    Ok(BuilderResponse::from(find_for(&auth, &state, &id).await?).into())
}

/// `PATCH /builders/{id}`: change a builder.
///
/// The EC2 settings go as a whole. What cannot run is refused as on
/// creation. A builder with a live cloud instance is a `409` until the run
/// ends: one that changed its region or its keys could no longer end it.
#[instrument(skip_all, fields(builder_id = %id))]
#[utoipa::path(
    patch,
    path = "/builders/{id}",
    operation_id = "builder_update_builder",
    tag = "builder",
    params(("id" = String, Path)),
    request_body = UpdateBuilderRequest,
    responses((status = OK, body = BuilderResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_builder(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateBuilderRequest>,
) -> Result<Json<BuilderResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let row = find_for(&auth, &state, &id).await?;
    no_live_instance(&state, &row.builder_id).await?;

    let kind = api_type(row.builder_type);
    let has_credentials = row.credentials.as_deref().is_some_and(|stored| !stored.is_empty());
    let settings_given = body.server_id.is_some() || body.aws.is_some();
    let stored_server = (row.builder_type == BuilderTypeEnum::Server)
        .then(|| server_of(&row))
        .transpose()
        .map_err(job_error)?;
    let stored_aws = (row.builder_type == BuilderTypeEnum::Aws)
        .then(|| aws_settings_of(&row))
        .transpose()
        .map_err(job_error)?;
    let server_id = body.server_id.map_or_else(
        || stored_server.unwrap_or_default(),
        |server_id| server_id.and_then(non_empty).unwrap_or_default(),
    );
    let aws = body.aws.or(stored_aws);
    let credentials = credentials_of(body.access_key_id, body.secret_access_key)?;
    check(&BuilderDefinition {
        name: &row.name,
        builder_type: kind,
        server_id: Some(server_id.as_str()),
        aws: aws.as_ref(),
        credentials: credentials.as_ref(),
        has_credentials,
    })?;
    referenced_exist(&state, kind, Some(server_id.as_str()), aws.as_ref()).await?;
    if settings_given {
        require_references(&auth, &state.db, kind, Some(server_id.as_str()), aws.as_ref()).await?;
    }

    let mut active: builder::ActiveModel = row.into();
    if let Some(description) = body.description {
        active.description = Set(Some(description));
    }
    if settings_given {
        active.config = Set(stored_config(kind, Some(server_id.as_str()), aws.as_ref())?);
    }
    if let Some(sealed) = stored_credentials(&state, credentials.as_ref())? {
        active.credentials = Set(Some(sealed));
    }
    active.updated_at = Set(OffsetDateTime::now_utc());
    let saved = active.update(&state.db).await?;
    Ok(Json(saved.into()))
}

/// What forgetting a builder answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct BuilderDeleteResponse {
    pub ok: bool,
}

/// `DELETE /builders/{id}`: forget a builder.
///
/// A builder with a live cloud instance, or one that builds name, is a
/// `409`: unset `builderId` on those first.
#[instrument(skip_all, fields(builder_id = %id))]
#[utoipa::path(
    delete,
    path = "/builders/{id}",
    operation_id = "builder_delete_builder",
    tag = "builder",
    params(("id" = String, Path)),
    responses((status = OK, body = BuilderDeleteResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_builder(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<BuilderDeleteResponse>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    let row = find_for(&auth, &state, &id).await?;
    no_live_instance(&state, &row.builder_id).await?;
    let named_by = oxploy_infra::db::entities::build::Entity::find()
        .filter(oxploy_infra::db::entities::build::Column::BuilderId.eq(row.builder_id.as_str()))
        .count(&state.db)
        .await?;
    if named_by > 0 {
        return Err(ApiError::Conflict(format!(
            "{named_by} build(s) name builder \"{}\": unset builderId on them first",
            row.name
        )));
    }
    row.delete(&state.db).await?;
    Ok(Json(BuilderDeleteResponse { ok: true }))
}
