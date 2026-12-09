//! The compose policy of a project (CMP-021, P06.S07).
//!
//! `GET` and `PUT /projects/{id}/compose-policy` read and set which of
//! privileged mode, host networking and host mounts every compose deployed
//! into the project is refused for. A deploy refused by it answers `422` and
//! queues nothing when the file is held in Oxploy, and the worker refuses
//! again on the file it resolved, a clone included.

#![allow(missing_docs)]

use axum::{
    Json,
    extract::{Path, State},
};
use garde::Validate;
use oxploy_domain::compose::policy::ComposePolicy;
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{compose, compose_policy};
use oxploy_infra::db::services::core::{find_environment_by_id, find_project_by_id};
use sea_orm::{ActiveModelTrait, EntityTrait, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// The policy as the API gives it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ComposePolicyResponse {
    pub project_id: String,
    /// Refuse a service that runs `privileged: true`.
    pub refuse_privileged: bool,
    /// Refuse a service on the host's network.
    pub refuse_host_network: bool,
    /// Refuse a mount of a path on the host.
    pub refuse_host_mounts: bool,
}

impl ComposePolicyResponse {
    fn of(project_id: &str, policy: ComposePolicy) -> Self {
        Self {
            project_id: project_id.to_owned(),
            refuse_privileged: policy.refuse_privileged,
            refuse_host_network: policy.refuse_host_network,
            refuse_host_mounts: policy.refuse_host_mounts,
        }
    }
}

/// What `PUT` changes. A switch left out keeps its value.
#[derive(Debug, Default, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateComposePolicyRequest {
    #[garde(skip)]
    pub refuse_privileged: Option<bool>,
    #[garde(skip)]
    pub refuse_host_network: Option<bool>,
    #[garde(skip)]
    pub refuse_host_mounts: Option<bool>,
}

/// The compose policy of the project `project_id`. A project with no row
/// refuses nothing.
pub(crate) async fn of_project(
    db: &sea_orm::DatabaseConnection,
    project_id: &str,
) -> Result<ComposePolicy, ApiError> {
    use oxploy_infra::db::entities::compose_policy;

    Ok(compose_policy::Entity::find_by_id(project_id.to_owned())
        .one(db)
        .await?
        .map_or_else(ComposePolicy::default, Into::into))
}

/// The compose policy of the project `compose` is in through its environment.
/// A compose whose environment no longer exists has no policy.
pub(crate) async fn of_compose(
    db: &sea_orm::DatabaseConnection,
    compose: &compose::Model,
) -> Result<ComposePolicy, ApiError> {
    match find_environment_by_id(db, &compose.environment_id).await? {
        Some(environment) => of_project(db, &environment.project_id).await,
        None => Ok(ComposePolicy::default()),
    }
}

/// `GET /projects/{id}/compose-policy`: the policy of the project.
#[instrument(skip_all, fields(project_id = %project_id))]
#[utoipa::path(
    get,
    path = "/projects/{id}/compose-policy",
    operation_id = "compose_policy_get_policy",
    tag = "compose_policy",
    params(("id" = String, Path)),
    responses((status = OK, body = ComposePolicyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_policy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<ComposePolicyResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    find_project_by_id(&state.db, &project_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("project {project_id} not found")))?;
    Ok(Json(ComposePolicyResponse::of(&project_id, of_project(&state.db, &project_id).await?)))
}

/// `PUT /projects/{id}/compose-policy`: turn checks on or off.
///
/// A switch left out keeps its value and `false` turns a check off. The policy
/// holds from the next deploy on; containers that run already are left as they
/// are.
#[instrument(skip_all, fields(project_id = %project_id))]
#[utoipa::path(
    put,
    path = "/projects/{id}/compose-policy",
    operation_id = "compose_policy_update_policy",
    tag = "compose_policy",
    params(("id" = String, Path)),
    request_body = UpdateComposePolicyRequest,
    responses((status = OK, body = ComposePolicyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_policy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<UpdateComposePolicyRequest>,
) -> Result<Json<ComposePolicyResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Project)?;
    body.validate()?;
    find_project_by_id(&state.db, &project_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("project {project_id} not found")))?;

    let stored = compose_policy::Entity::find_by_id(project_id.clone()).one(&state.db).await?;
    let current = stored.as_ref().map_or_else(ComposePolicy::default, |row| row.clone().into());
    let next = ComposePolicy {
        refuse_privileged: body.refuse_privileged.unwrap_or(current.refuse_privileged),
        refuse_host_network: body.refuse_host_network.unwrap_or(current.refuse_host_network),
        refuse_host_mounts: body.refuse_host_mounts.unwrap_or(current.refuse_host_mounts),
    };
    let saved = match stored {
        Some(row) => {
            let mut active: compose_policy::ActiveModel = row.into();
            active.refuse_privileged = Set(next.refuse_privileged);
            active.refuse_host_network = Set(next.refuse_host_network);
            active.refuse_host_mounts = Set(next.refuse_host_mounts);
            active.updated_at = Set(chrono::Utc::now().into());
            active.update(&state.db).await?
        }
        None => {
            compose_policy::ActiveModel {
                project_id: Set(project_id.clone()),
                refuse_privileged: Set(next.refuse_privileged),
                refuse_host_network: Set(next.refuse_host_network),
                refuse_host_mounts: Set(next.refuse_host_mounts),
                updated_at: Set(chrono::Utc::now().into()),
            }
            .insert(&state.db)
            .await?
        }
    };
    Ok(Json(ComposePolicyResponse::of(&project_id, saved.into())))
}
