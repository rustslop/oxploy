//! Dependency edges between the services of a project (APP-022, P05.S12).
//!
//! An edge says one service depends on another: a deploy of the dependency
//! queues the dependent once the dependency is healthy. Both services must be
//! in the project of the path. An edge that would close a cycle, or make a
//! service depend on itself, is refused with `422`, and the check and the
//! insert are one transaction under the project's row lock, so two edges
//! added at once cannot close a cycle between them.
//!
//! Lists and changes of edges live here; what a deploy does with them is in
//! `oxploy_jobs::dependencies`.

#![allow(missing_docs)]

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_domain::service_dependency::{DependencyEdge, ServiceKind, ServiceRef, validate_edge};
use oxploy_infra::databases::{Engine, find_database};
use oxploy_infra::db::entities::project;
use oxploy_infra::db::entities::service_dependency;
use oxploy_infra::db::services::core::{
    delete_dependency, find_application_by_id, find_compose_by_id, find_dependency_by_id,
    find_dependency_edge, find_environment_by_id, find_project_by_id, find_project_dependencies,
};
use oxploy_infra::db::services::infra::{
    find_libsql_by_id, find_mariadb_by_id, find_mongo_by_id, find_mysql_by_id, find_postgres_by_id,
    find_redis_by_id,
};
use sea_orm::{
    ActiveModelTrait, DatabaseConnection, EntityTrait, QuerySelect, Set, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::field_validation_error;
use crate::state::AppState;

/// One edge as the API shows it, with the name of each service.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct DependencyResponse {
    pub id: String,
    pub project_id: String,
    pub service_type: String,
    pub service_id: String,
    pub service_name: String,
    pub depends_on_type: String,
    pub depends_on_id: String,
    pub depends_on_name: String,
    pub created_at: String,
}

/// The body of `POST /projects/{id}/dependencies`: the dependent and what it
/// depends on.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddDependencyRequest {
    /// `application`, `compose` or a database engine.
    pub service_type: ServiceKind,
    pub service_id: String,
    pub depends_on_type: ServiceKind,
    pub depends_on_id: String,
}

/// A service as far as an edge needs it: its name, and the project it is in
/// through its environment.
struct Located {
    environment_id: String,
    name: String,
    project_id: String,
}

async fn locate(db: &DatabaseConnection, service: &ServiceRef) -> Result<Located, ApiError> {
    let id = service.service_id.as_str();
    let not_found = || ApiError::NotFound(format!("{} {id} not found", service.service_type));
    let (name, environment_id) = match service.service_type {
        ServiceKind::Application => {
            let app = find_application_by_id(db, id).await?.ok_or_else(not_found)?;
            (app.app_name, app.environment_id)
        }
        ServiceKind::Compose => {
            let compose = find_compose_by_id(db, id).await?.ok_or_else(not_found)?;
            (compose.app_name, compose.environment_id)
        }
        ServiceKind::Postgres => {
            let row = find_postgres_by_id(db, id).await?.ok_or_else(not_found)?;
            (row.app_name, row.environment_id)
        }
        ServiceKind::Mysql => {
            let row = find_mysql_by_id(db, id).await?.ok_or_else(not_found)?;
            (row.app_name, row.environment_id)
        }
        ServiceKind::Mariadb => {
            let row = find_mariadb_by_id(db, id).await?.ok_or_else(not_found)?;
            (row.app_name, row.environment_id)
        }
        ServiceKind::Mongo => {
            let row = find_mongo_by_id(db, id).await?.ok_or_else(not_found)?;
            (row.app_name, row.environment_id)
        }
        ServiceKind::Redis => {
            let row = find_redis_by_id(db, id).await?.ok_or_else(not_found)?;
            (row.app_name, row.environment_id)
        }
        ServiceKind::Libsql => {
            let row = find_libsql_by_id(db, id).await?.ok_or_else(not_found)?;
            (row.app_name, row.environment_id)
        }
        // The eight engines whose rows are in `engine_database` (P07.S08, P07.S11): the kind
        // says which one the row has to name.
        _ => {
            let kind = service.service_type;
            let engine = Engine::of_transfer_kind(kind)
                .ok_or_else(|| ApiError::Internal(format!("{kind} names no engine")))?;
            let row = find_database(db, engine, id).await?.ok_or_else(not_found)?;
            (row.app_name, row.environment_id)
        }
    };
    let environment = find_environment_by_id(db, &environment_id).await?.ok_or_else(not_found)?;
    Ok(Located { name, environment_id, project_id: environment.project_id })
}

/// The project of the path, or 404.
async fn project_of(db: &DatabaseConnection, project_id: &str) -> Result<(), ApiError> {
    find_project_by_id(db, project_id)
        .await?
        .map(|_| ())
        .ok_or_else(|| ApiError::NotFound(format!("project {project_id} not found")))
}

fn rfc3339(at: sea_orm::prelude::DateTimeWithTimeZone) -> String {
    at.to_rfc3339()
}

struct Visible<'a> {
    auth: &'a AuthUser,
    environments: Option<std::collections::HashSet<String>>,
}

impl<'a> Visible<'a> {
    async fn of(db: &DatabaseConnection, auth: &'a AuthUser) -> Result<Self, ApiError> {
        Ok(Self { auth, environments: auth.allowed_environment_ids(db).await? })
    }

    fn allows(&self, environment_id: &str, service_id: &str) -> bool {
        self.environments.as_ref().is_none_or(|set| set.contains(environment_id))
            && self.auth.can_access_service(service_id)
    }
}

async fn require_service(
    db: &DatabaseConnection,
    auth: &AuthUser,
    service: &ServiceRef,
    action: Action,
) -> Result<(), ApiError> {
    let located = locate(db, service).await?;
    auth.require_env_and_service_access(
        db,
        &located.environment_id,
        &service.service_id,
        action,
        "service",
    )
    .await
}

async fn responses(
    auth: &AuthUser,
    db: &DatabaseConnection,
    rows: Vec<service_dependency::Model>,
) -> Result<Vec<DependencyResponse>, ApiError> {
    let visible = Visible::of(db, auth).await?;
    let mut hidden: std::collections::BTreeSet<ServiceRef> = std::collections::BTreeSet::new();
    let mut names: BTreeMap<ServiceRef, String> = BTreeMap::new();
    let parsed = |kind: &str, id: &str| -> Result<ServiceRef, ApiError> {
        let kind = ServiceKind::parse(kind).map_err(|e| ApiError::Internal(e.to_string()))?;
        Ok(ServiceRef::new(kind, id.to_owned()))
    };
    for row in &rows {
        for service in [
            parsed(&row.service_type, &row.service_id)?,
            parsed(&row.depends_on_type, &row.depends_on_id)?,
        ] {
            if let Entry::Vacant(entry) = names.entry(service) {
                let name = match locate(db, entry.key()).await {
                    Ok(located) => {
                        if !visible.allows(&located.environment_id, &entry.key().service_id) {
                            hidden.insert(entry.key().clone());
                        }
                        located.name
                    }
                    Err(ApiError::NotFound(_)) => String::new(),
                    Err(e) => return Err(e),
                };
                entry.insert(name);
            }
        }
    }
    let name_of = |kind: &str, id: &str| {
        ServiceKind::parse(kind)
            .ok()
            .and_then(|kind| names.get(&ServiceRef::new(kind, id.to_owned())))
            .cloned()
            .unwrap_or_default()
    };
    let is_hidden = |kind: &str, id: &str| {
        ServiceKind::parse(kind)
            .is_ok_and(|kind| hidden.contains(&ServiceRef::new(kind, id.to_owned())))
    };
    Ok(rows
        .into_iter()
        .filter(|row| {
            !is_hidden(&row.service_type, &row.service_id)
                && !is_hidden(&row.depends_on_type, &row.depends_on_id)
        })
        .map(|row| DependencyResponse {
            service_name: name_of(&row.service_type, &row.service_id),
            depends_on_name: name_of(&row.depends_on_type, &row.depends_on_id),
            id: row.dependency_id,
            project_id: row.project_id,
            service_type: row.service_type,
            service_id: row.service_id,
            depends_on_type: row.depends_on_type,
            depends_on_id: row.depends_on_id,
            created_at: rfc3339(row.created_at),
        })
        .collect())
}

/// `GET /projects/{id}/dependencies`: every edge of the project.
#[instrument(skip_all, fields(project_id = %project_id))]
#[utoipa::path(
    get,
    path = "/projects/{id}/dependencies",
    operation_id = "dependencies_list_project",
    tag = "dependencies",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<DependencyResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_project(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
) -> Result<Json<Vec<DependencyResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Project)?;
    project_of(&state.db, &project_id).await?;
    let rows = find_project_dependencies(&state.db, &project_id).await?;
    Ok(Json(responses(&auth, &state.db, rows).await?))
}

/// `GET /applications/{id}/dependencies`: every edge of the project the
/// application is in.
#[instrument(skip_all, fields(application_id = %application_id))]
#[utoipa::path(
    get,
    path = "/applications/{id}/dependencies",
    operation_id = "dependencies_list_application",
    tag = "dependencies",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<DependencyResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(application_id): Path<String>,
) -> Result<Json<Vec<DependencyResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let service = ServiceRef::new(ServiceKind::Application, application_id);
    let located = locate(&state.db, &service).await?;
    let rows = find_project_dependencies(&state.db, &located.project_id).await?;
    Ok(Json(responses(&auth, &state.db, rows).await?))
}

/// `GET /compose/{id}/dependencies`: every edge of the project the compose
/// is in.
#[instrument(skip_all, fields(compose_id = %compose_id))]
#[utoipa::path(
    get,
    path = "/compose/{id}/dependencies",
    operation_id = "dependencies_list_compose",
    tag = "dependencies",
    params(("id" = String, Path)),
    responses((status = OK, body = Vec<DependencyResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(compose_id): Path<String>,
) -> Result<Json<Vec<DependencyResponse>>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Compose)?;
    let service = ServiceRef::new(ServiceKind::Compose, compose_id);
    let located = locate(&state.db, &service).await?;
    let rows = find_project_dependencies(&state.db, &located.project_id).await?;
    Ok(Json(responses(&auth, &state.db, rows).await?))
}

/// The body of `POST /applications/{id}/dependencies` and
/// `POST /compose/{id}/dependencies`: what the service of the path depends on.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddServiceDependencyRequest {
    #[serde(default = "default_application_kind")]
    pub depends_on_type: ServiceKind,
    pub depends_on_id: String,
}

const fn default_application_kind() -> ServiceKind {
    ServiceKind::Application
}

async fn add_edge(
    db: &DatabaseConnection,
    project_id: &str,
    service: ServiceRef,
    depends_on: ServiceRef,
) -> Result<(StatusCode, Json<DependencyResponse>), ApiError> {
    let service_at = locate(db, &service).await?;
    let depends_on_at = locate(db, &depends_on).await?;
    for (at, field) in [(&service_at, "service_id"), (&depends_on_at, "depends_on_id")] {
        if at.project_id != project_id {
            return Err(field_validation_error(
                field,
                format!("the service is in project {}, not in {project_id}", at.project_id),
            ));
        }
    }

    let tx = db.begin().await?;
    // The project's row lock: edges added at once are checked one after another.
    project::Entity::find_by_id(project_id.to_owned())
        .lock(sea_orm::sea_query::LockType::Update)
        .one(&tx)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("project {project_id} not found")))?;
    let edges: Vec<DependencyEdge> = find_project_dependencies(&tx, project_id)
        .await?
        .iter()
        .map(DependencyEdge::try_from)
        .collect::<Result<_, _>>()
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    let candidate = DependencyEdge { service: service.clone(), depends_on: depends_on.clone() };
    validate_edge(&edges, &candidate).map_err(|e| match e {
        oxploy_domain::service_dependency::DependencyError::SelfDependency(_) => {
            field_validation_error("service_id", e.to_string())
        }
        oxploy_domain::service_dependency::DependencyError::Cycle { .. }
        | oxploy_domain::service_dependency::DependencyError::CrossProject => {
            field_validation_error("depends_on_id", e.to_string())
        }
    })?;
    if find_dependency_edge(
        &tx,
        service.service_type.as_str(),
        &service.service_id,
        depends_on.service_type.as_str(),
        &depends_on.service_id,
    )
    .await?
    .is_some()
    {
        return Err(ApiError::Conflict(format!("{service} already depends on {depends_on}")));
    }
    let row = service_dependency::ActiveModel {
        dependency_id: Set(oxploy_infra::db::services::core::generate_id()),
        project_id: Set(project_id.to_owned()),
        service_type: Set(service.service_type.as_str().to_owned()),
        service_id: Set(service.service_id.clone()),
        depends_on_type: Set(depends_on.service_type.as_str().to_owned()),
        depends_on_id: Set(depends_on.service_id.clone()),
        created_at: Set(chrono::Utc::now().into()),
    }
    .insert(&tx)
    .await?;
    tx.commit().await?;

    Ok((
        StatusCode::CREATED,
        Json(DependencyResponse {
            service_name: service_at.name,
            depends_on_name: depends_on_at.name,
            id: row.dependency_id,
            project_id: row.project_id,
            service_type: row.service_type,
            service_id: row.service_id,
            depends_on_type: row.depends_on_type,
            depends_on_id: row.depends_on_id,
            created_at: rfc3339(row.created_at),
        }),
    ))
}

/// `POST /projects/{id}/dependencies`: add an edge. A cycle, a self-dependency
/// or a service outside the project is a `422`; an edge that stands already
/// is a `409`.
#[instrument(skip_all, fields(project_id = %project_id))]
#[utoipa::path(
    post,
    path = "/projects/{id}/dependencies",
    operation_id = "dependencies_add",
    tag = "dependencies",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = DependencyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn add(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Json(body): Json<AddDependencyRequest>,
) -> Result<(StatusCode, Json<DependencyResponse>), ApiError> {
    auth.require_permission(Action::Update, ResourceType::Project)?;
    project_of(&state.db, &project_id).await?;
    let service = ServiceRef::new(body.service_type, body.service_id);
    let depends_on = ServiceRef::new(body.depends_on_type, body.depends_on_id);
    require_service(&state.db, &auth, &service, Action::Update).await?;
    require_service(&state.db, &auth, &depends_on, Action::Read).await?;
    add_edge(&state.db, &project_id, service, depends_on).await
}

/// `POST /applications/{id}/dependencies`: declare that this application
/// depends on another service in the same project.
#[instrument(skip_all, fields(application_id = %application_id))]
#[utoipa::path(
    post,
    path = "/applications/{id}/dependencies",
    operation_id = "dependencies_add_application",
    tag = "dependencies",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = DependencyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn add_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(application_id): Path<String>,
    Json(body): Json<AddServiceDependencyRequest>,
) -> Result<(StatusCode, Json<DependencyResponse>), ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let service = ServiceRef::new(ServiceKind::Application, application_id);
    let located = locate(&state.db, &service).await?;
    let depends_on = ServiceRef::new(body.depends_on_type, body.depends_on_id);
    require_service(&state.db, &auth, &service, Action::Update).await?;
    require_service(&state.db, &auth, &depends_on, Action::Read).await?;
    add_edge(&state.db, &located.project_id, service, depends_on).await
}

/// `DELETE /applications/{id}/dependencies/{dependency_id}`: remove a
/// dependency edge owned by this application.
#[instrument(skip_all, fields(application_id = %application_id, dependency_id = %dependency_id))]
#[utoipa::path(
    delete,
    path = "/applications/{id}/dependencies/{dependency_id}",
    operation_id = "dependencies_remove_application",
    tag = "dependencies",
    params(("id" = String, Path), ("dependency_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_application(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((application_id, dependency_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let gone = || ApiError::NotFound(format!("dependency {dependency_id} not found"));
    let row = find_dependency_by_id(&state.db, &dependency_id).await?.ok_or_else(gone)?;
    if row.service_type != ServiceKind::Application.as_str() || row.service_id != application_id {
        return Err(gone());
    }
    delete_dependency(&state.db, &dependency_id).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// `POST /compose/{id}/dependencies`: declare that this compose stack depends
/// on another service in the same project.
#[instrument(skip_all, fields(compose_id = %compose_id))]
#[utoipa::path(
    post,
    path = "/compose/{id}/dependencies",
    operation_id = "dependencies_add_compose",
    tag = "dependencies",
    params(("id" = String, Path)),
    request_body = Object,
    responses((status = OK, body = DependencyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn add_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(compose_id): Path<String>,
    Json(body): Json<AddServiceDependencyRequest>,
) -> Result<(StatusCode, Json<DependencyResponse>), ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let service = ServiceRef::new(ServiceKind::Compose, compose_id);
    let located = locate(&state.db, &service).await?;
    let depends_on = ServiceRef::new(body.depends_on_type, body.depends_on_id);
    require_service(&state.db, &auth, &service, Action::Update).await?;
    require_service(&state.db, &auth, &depends_on, Action::Read).await?;
    add_edge(&state.db, &located.project_id, service, depends_on).await
}

/// `DELETE /compose/{id}/dependencies/{dependency_id}`: remove a dependency
/// edge owned by this compose stack.
#[instrument(skip_all, fields(compose_id = %compose_id, dependency_id = %dependency_id))]
#[utoipa::path(
    delete,
    path = "/compose/{id}/dependencies/{dependency_id}",
    operation_id = "dependencies_remove_compose",
    tag = "dependencies",
    params(("id" = String, Path), ("dependency_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_compose(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((compose_id, dependency_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Compose)?;
    let gone = || ApiError::NotFound(format!("dependency {dependency_id} not found"));
    let row = find_dependency_by_id(&state.db, &dependency_id).await?.ok_or_else(gone)?;
    if row.service_type != ServiceKind::Compose.as_str() || row.service_id != compose_id {
        return Err(gone());
    }
    delete_dependency(&state.db, &dependency_id).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}

/// `DELETE /projects/{id}/dependencies/{dependency_id}`: remove an edge. An
/// edge of another project is as good as not there.
#[instrument(skip_all, fields(project_id = %project_id, dependency_id = %dependency_id))]
#[utoipa::path(
    delete,
    path = "/projects/{id}/dependencies/{dependency_id}",
    operation_id = "dependencies_remove",
    tag = "dependencies",
    params(("id" = String, Path), ("dependency_id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((project_id, dependency_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Project)?;
    let gone = || ApiError::NotFound(format!("dependency {dependency_id} not found"));
    let row = find_dependency_by_id(&state.db, &dependency_id).await?.ok_or_else(gone)?;
    if row.project_id != project_id {
        return Err(gone());
    }
    delete_dependency(&state.db, &dependency_id).await?;
    Ok(Json(serde_json::json!({ "ok": true })))
}
