//! The resource-agnostic API: one deploy, one list, one search (PLT-009, PLT-010, PLT-013;
//! P16.S02).
//!
//! An application, a compose and each database engine have a router of their own, each with
//! its own deploy. [`deploy`] starts any of them from one route, and by tag every one of them
//! that the projects carrying the tag hold: a tag is on a project here, so its resources are
//! the ones in the environments of that project.
//!
//! Every answer holds only what the caller may see. A service is in an environment of a
//! project, on a server: the caller's organization, projects, environments, services and
//! servers must reach it, and the tier of its environment must allow the action. What the
//! role permits is narrowed by the scopes of an API token, so a token deploys only what its
//! owner may deploy and its scopes allow. A resource outside that reach is left out as if it
//! were not there: [`deploy`] by id answers `404` for it, and a search or a list never names it.

#![allow(missing_docs)]

use std::collections::{HashMap, HashSet};

use axum::body::Body;
use axum::extract::{Json, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::databases::{Engine, all_databases, find_database};
use oxploy_infra::db::entities::enums::{ApplicationStatus, ServerStatus};
use oxploy_infra::db::entities::{application, compose, environment, project, server, tag};
use oxploy_infra::db::services::{core, infra};
use oxploy_jobs::queue::Actor;
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, FromQueryResult, QueryFilter, QuerySelect,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use super::database;
use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// The most hits one kind of resource contributes to a search.
const SEARCH_LIMIT_PER_TYPE: usize = 25;

/// The kind of a resource these endpoints deploy, as the API names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Application,
    Compose,
    Database(Engine),
}

impl Kind {
    /// The kind a request names, or `None` when it names none.
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "application" => Some(Self::Application),
            "compose" => Some(Self::Compose),
            other => Engine::parse(other).map(Self::Database),
        }
    }

    /// The name on the wire: `application`, `compose`, or the slug of the engine.
    fn name(self) -> String {
        match self {
            Self::Application => "application".to_owned(),
            Self::Compose => "compose".to_owned(),
            Self::Database(engine) => engine.slug().to_owned(),
        }
    }

    /// The resource type its permission is on.
    fn resource_type(self) -> ResourceType {
        match self {
            Self::Application => ResourceType::Application,
            Self::Compose => ResourceType::Compose,
            Self::Database(engine) => database::resource_type(engine),
        }
    }
}

/// What the caller may reach, read once per request.
struct Scope<'a> {
    auth: &'a AuthUser,
    /// The environments the caller's organization and project scope reach, or `None` when
    /// neither restricts the caller.
    environments: Option<HashSet<String>>,
}

/// Whether the caller may do something to a resource.
#[derive(Debug, PartialEq, Eq)]
enum Access {
    Granted,
    /// Outside the caller's organization or scope: not named to the caller.
    Hidden,
    /// The caller can see it, and the role, the tier of its environment or the scopes of the
    /// token do not allow the action.
    Denied,
}

impl<'a> Scope<'a> {
    async fn load(auth: &'a AuthUser, db: &DatabaseConnection) -> Result<Self, ApiError> {
        let environments = auth.allowed_environment_ids(db).await?;
        Ok(Self { auth, environments })
    }

    /// Whether `organization_id` is the caller's, or the caller has no organization.
    fn in_organization(&self, organization_id: &str) -> bool {
        self.auth.organization_id().is_none_or(|org| org == organization_id)
    }

    /// Whether the role permits `action` on `resource_type`, narrowed by the scopes of a token.
    fn permitted(&self, action: Action, resource_type: ResourceType) -> bool {
        self.auth.auth_context().has_permission(action, resource_type)
    }

    /// Whether the caller may do `action` to the service `id` in `environment_id`, on
    /// `server_id` where it has one.
    fn service(
        &self,
        action: Action,
        resource_type: ResourceType,
        id: &str,
        environment_id: &str,
        server_id: Option<&str>,
    ) -> Access {
        let reaches_environment =
            self.environments.as_ref().is_none_or(|set| set.contains(environment_id));
        if !reaches_environment
            || !self.auth.can_access_service(id)
            || server_id.is_some_and(|server| !self.auth.can_access_server(server))
        {
            return Access::Hidden;
        }
        if !self.auth.can_access_environment_action(environment_id, action)
            || !self.permitted(action, resource_type)
        {
            return Access::Denied;
        }
        Access::Granted
    }

    /// Whether the caller may read the project `project`, which the caller's organization must
    /// hold.
    fn reads_project(&self, project: &ProjectRow) -> bool {
        self.in_organization(&project.organization_id)
            && self.auth.can_access_project(&project.id)
            && self.permitted(Action::Read, ResourceType::Project)
    }

    /// Whether the caller may read the server `server`, which the caller's organization must
    /// hold.
    fn reads_server(&self, server: &ServerRow) -> bool {
        self.auth.key_limit().is_none()
            && self.in_organization(&server.organization_id)
            && self.auth.can_access_server(&server.id)
            && self.permitted(Action::Read, ResourceType::Server)
    }
}

/// A project as these endpoints read it.
#[derive(Debug, FromQueryResult)]
struct ProjectRow {
    id: String,
    name: String,
    description: Option<String>,
    organization_id: String,
}

/// An environment as these endpoints read it.
#[derive(Debug, FromQueryResult)]
struct EnvironmentRow {
    id: String,
    name: String,
    project_id: String,
}

/// A server as these endpoints read it.
#[derive(Debug, FromQueryResult)]
struct ServerRow {
    id: String,
    name: String,
    description: Option<String>,
    status: ServerStatus,
    organization_id: String,
}

/// An application or a compose as these endpoints read it: what they show, what the access
/// check needs, and none of the blobs the row holds.
#[derive(Debug, FromQueryResult)]
struct ServiceRow {
    id: String,
    name: String,
    app_name: String,
    description: Option<String>,
    status: ApplicationStatus,
    environment_id: String,
    server_id: Option<String>,
    created_at: String,
}

/// One deployable resource.
struct Resource {
    kind: Kind,
    id: String,
    name: String,
    /// The name of the container, as Docker knows it: where a shell opens and a command runs.
    container_name: String,
    description: Option<String>,
    status: String,
    environment_id: String,
    server_id: Option<String>,
    created_at: String,
}

impl Resource {
    fn service(kind: Kind, row: ServiceRow) -> Self {
        Self {
            kind,
            id: row.id,
            name: row.name,
            container_name: row.app_name,
            description: row.description,
            status: format!("{:?}", row.status).to_lowercase(),
            environment_id: row.environment_id,
            server_id: row.server_id,
            created_at: row.created_at,
        }
    }

    fn database(engine: Engine, row: oxploy_infra::databases::DatabaseRecord) -> Self {
        Self {
            kind: Kind::Database(engine),
            id: row.id,
            name: row.name,
            container_name: row.app_name,
            description: row.description,
            status: format!("{:?}", row.application_status).to_lowercase(),
            environment_id: row.environment_id,
            server_id: row.server_id,
            created_at: row.created_at,
        }
    }

    fn access(&self, scope: &Scope<'_>, action: Action) -> Access {
        scope.service(
            action,
            self.kind.resource_type(),
            &self.id,
            &self.environment_id,
            self.server_id.as_deref(),
        )
    }
}

/// The columns of an application or a compose that these endpoints read.
macro_rules! service_base {
    ($entity:ident, $id:ident, $status:ident) => {
        $entity::Entity::find()
            .select_only()
            .column_as($entity::Column::$id, "id")
            .column_as($entity::Column::Name, "name")
            .column_as($entity::Column::AppName, "app_name")
            .column_as($entity::Column::Description, "description")
            .column_as($entity::Column::$status, "status")
            .column_as($entity::Column::EnvironmentId, "environment_id")
            .column_as($entity::Column::ServerId, "server_id")
            .column_as($entity::Column::CreatedAt, "created_at")
    };
}

/// The applications or the composes that `kind` names: the row `id` when it is given, and
/// else every row, in the environments `in_environments` when they are given. An empty set
/// names none.
async fn service_rows(
    db: &DatabaseConnection,
    kind: Kind,
    id: Option<&str>,
    in_environments: Option<&HashSet<String>>,
) -> Result<Vec<ServiceRow>, ApiError> {
    let ids: Option<Vec<String>> = in_environments.map(|set| set.iter().cloned().collect());
    let rows = match kind {
        Kind::Application => {
            let mut query = service_base!(application, ApplicationId, ApplicationStatus);
            if let Some(id) = id {
                query = query.filter(application::Column::ApplicationId.eq(id));
            }
            if let Some(ids) = ids {
                query = query.filter(application::Column::EnvironmentId.is_in(ids));
            }
            query.into_model::<ServiceRow>().all(db).await?
        }
        Kind::Compose => {
            let mut query = service_base!(compose, ComposeId, ComposeStatus);
            if let Some(id) = id {
                query = query.filter(compose::Column::ComposeId.eq(id));
            }
            if let Some(ids) = ids {
                query = query.filter(compose::Column::EnvironmentId.is_in(ids));
            }
            query.into_model::<ServiceRow>().all(db).await?
        }
        Kind::Database(_) => Vec::new(),
    };
    Ok(rows)
}

/// The applications, the composes and the databases, in the environments `in_environments`
/// when it is given. An empty set names none.
async fn services(
    db: &DatabaseConnection,
    in_environments: Option<&HashSet<String>>,
) -> Result<Vec<Resource>, ApiError> {
    if in_environments.is_some_and(HashSet::is_empty) {
        return Ok(Vec::new());
    }
    let mut resources = Vec::new();
    for kind in [Kind::Application, Kind::Compose] {
        for row in service_rows(db, kind, None, in_environments).await? {
            resources.push(Resource::service(kind, row));
        }
    }
    for (engine, row) in all_databases(db).await? {
        if in_environments.is_none_or(|ids| ids.contains(&row.environment_id)) {
            resources.push(Resource::database(engine, row));
        }
    }
    Ok(resources)
}

pub(crate) async fn service_ids(
    db: &DatabaseConnection,
    in_environments: Option<&HashSet<String>>,
) -> Result<HashSet<String>, ApiError> {
    Ok(services(db, in_environments).await?.into_iter().map(|resource| resource.id).collect())
}

/// Every project, as these endpoints read it.
async fn projects(db: &DatabaseConnection) -> Result<Vec<ProjectRow>, ApiError> {
    let rows = project::Entity::find()
        .select_only()
        .column_as(project::Column::ProjectId, "id")
        .column_as(project::Column::Name, "name")
        .column_as(project::Column::Description, "description")
        .column_as(project::Column::OrganizationId, "organization_id")
        .into_model::<ProjectRow>()
        .all(db)
        .await?;
    Ok(rows)
}

/// Every environment, as these endpoints read it.
async fn environments(db: &DatabaseConnection) -> Result<Vec<EnvironmentRow>, ApiError> {
    let rows = environment::Entity::find()
        .select_only()
        .column_as(environment::Column::EnvironmentId, "id")
        .column_as(environment::Column::Name, "name")
        .column_as(environment::Column::ProjectId, "project_id")
        .into_model::<EnvironmentRow>()
        .all(db)
        .await?;
    Ok(rows)
}

/// Every server, as these endpoints read it.
async fn servers(db: &DatabaseConnection) -> Result<Vec<ServerRow>, ApiError> {
    let rows = server::Entity::find()
        .select_only()
        .column_as(server::Column::ServerId, "id")
        .column_as(server::Column::Name, "name")
        .column_as(server::Column::Description, "description")
        .column_as(server::Column::ServerStatus, "status")
        .column_as(server::Column::OrganizationId, "organization_id")
        .into_model::<ServerRow>()
        .all(db)
        .await?;
    Ok(rows)
}

/// The service `id` of the kind `kind`, or of every kind when `kind` is `None`.
async fn service_by_id(
    db: &DatabaseConnection,
    kind: Option<Kind>,
    id: &str,
) -> Result<Option<Resource>, ApiError> {
    let kinds: Vec<Kind> = match kind {
        Some(Kind::Database(engine)) => vec![Kind::Database(engine)],
        Some(one) => vec![one],
        None => vec![Kind::Application, Kind::Compose],
    };
    for kind in &kinds {
        if let Some(row) = service_rows(db, *kind, Some(id), None).await?.into_iter().next() {
            return Ok(Some(Resource::service(*kind, row)));
        }
    }
    if !matches!(kind, Some(Kind::Application | Kind::Compose)) {
        for engine in Engine::ALL {
            if let Some(row) = find_database(db, engine, id).await? {
                return Ok(Some(Resource::database(engine, row)));
            }
        }
    }
    Ok(None)
}

/// The `404` of a resource the caller asked for by id.
fn not_found(kind: Option<Kind>, id: &str) -> ApiError {
    let what = kind.map_or_else(|| "resource".to_owned(), Kind::name);
    ApiError::NotFound(format!("{what} {id} not found"))
}

/// The body of `POST /deploy`.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeployRequest {
    /// The resource to deploy, by its id: an application, a compose, or a database of any
    /// engine. Not with `tag`.
    pub resource_id: Option<String>,
    /// With `resource_id`, the kind it is: `application`, `compose`, or the slug of a database
    /// engine (`postgres`, `mysql`, ...). Without it every kind is searched.
    pub resource_type: Option<String>,
    /// Deploy every resource of the projects that carry this tag, by name or by id: what the
    /// caller may deploy is queued, and the rest is listed. Not with `resource_id`.
    pub tag: Option<String>,
}

/// What a request asks to deploy.
enum Target {
    One { id: String, kind: Option<Kind> },
    Tag(String),
}

/// What `body` asks for, or the `422` of a body that asks for nothing or for both.
fn target_of(body: &DeployRequest) -> Result<Target, ApiError> {
    let id = body.resource_id.as_deref().map(str::trim).filter(|id| !id.is_empty());
    let tag = body.tag.as_deref().map(str::trim).filter(|tag| !tag.is_empty());
    let kind = body.resource_type.as_deref().map(str::trim).filter(|kind| !kind.is_empty());
    if id.is_some() && tag.is_some() {
        return Err(super::field_validation_error(
            "tag",
            "send resource_id or tag, not both".to_owned(),
        ));
    }
    if tag.is_some() && kind.is_some() {
        return Err(super::field_validation_error(
            "resource_type",
            "resource_type narrows resource_id; a tag deploys every kind".to_owned(),
        ));
    }
    if let Some(id) = id {
        let kind = match kind {
            None => None,
            Some(raw) => Some(Kind::parse(raw).ok_or_else(|| {
                super::field_validation_error(
                    "resource_type",
                    format!(
                        "unknown resource_type {raw}: application, compose, or the slug of a \
                         database engine"
                    ),
                )
            })?),
        };
        return Ok(Target::One { id: id.to_owned(), kind });
    }
    match tag {
        Some(tag) => Ok(Target::Tag(tag.to_owned())),
        None => {
            Err(super::field_validation_error("resource_id", "send resource_id or tag".to_owned()))
        }
    }
}

/// A deploy that was queued.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct QueuedDeployment {
    /// `application`, `compose`, or the slug of the database's engine.
    pub resource_type: String,
    pub resource_id: String,
    pub deployment_id: String,
    /// The job of the first server an application deploys to.
    pub job_id: String,
}

/// A resource of a tag that was not queued.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SkippedResource {
    /// `application`, `compose`, or the slug of the database's engine.
    pub resource_type: String,
    pub resource_id: String,
    pub name: String,
    /// Why it was not queued: the role, the tier of the environment or the scopes of the
    /// token do not allow it, or the deploy was refused, with the detail of the refusal.
    pub reason: String,
    /// The status the deploy of this resource alone would have answered with.
    pub status: u16,
}

/// The answer of `POST /deploy`.
#[derive(Debug, Default, Serialize, utoipa::ToSchema)]
pub struct DeployResponse {
    /// What was queued: the answer is `202` when this holds anything, and `200` when it holds
    /// nothing and nothing was refused.
    pub deployments: Vec<QueuedDeployment>,
    /// What the caller can see and was not queued, each with why. A resource outside the
    /// caller's reach is in neither list.
    pub skipped: Vec<SkippedResource>,
}

/// Queue the deploy of `resource`. The caller's access to it is checked before.
async fn start(
    state: &AppState,
    resource: &Resource,
    actor: Actor,
) -> Result<QueuedDeployment, ApiError> {
    let missing = || not_found(Some(resource.kind), &resource.id);
    match resource.kind {
        Kind::Application => {
            let app =
                core::find_application_by_id(&state.db, &resource.id).await?.ok_or_else(missing)?;
            let enqueued =
                super::application::enqueue_application_deploy(state, &app, actor).await?;
            Ok(QueuedDeployment {
                resource_type: resource.kind.name(),
                resource_id: app.application_id,
                job_id: enqueued.first_job_id(),
                deployment_id: enqueued.deployment_id,
            })
        }
        Kind::Compose => {
            let compose =
                core::find_compose_by_id(&state.db, &resource.id).await?.ok_or_else(missing)?;
            let (deployment_id, job_id) =
                super::compose::start_compose_deploy(state, &compose, false, actor).await?;
            Ok(QueuedDeployment {
                resource_type: resource.kind.name(),
                resource_id: compose.compose_id,
                deployment_id,
                job_id,
            })
        }
        Kind::Database(engine) => {
            let item = find_database(&state.db, engine, &resource.id).await?.ok_or_else(missing)?;
            let (_, body) = database::enqueue_deploy(state, engine, &item, actor, None).await?;
            let field = |name: &str| {
                body.get(name).and_then(serde_json::Value::as_str).unwrap_or_default().to_owned()
            };
            Ok(QueuedDeployment {
                resource_type: resource.kind.name(),
                resource_id: item.id,
                deployment_id: field("deploymentId"),
                job_id: field("job_id"),
            })
        }
    }
}

/// An error as the caller reads it, kept whole so that it can still be the answer.
struct Problem {
    status: StatusCode,
    headers: HeaderMap,
    body: axum::body::Bytes,
    /// The `detail` of the problem.
    detail: String,
}

impl Problem {
    async fn of(error: ApiError) -> Self {
        let (parts, body) = error.into_response().into_parts();
        let status = parts.status;
        // The problem of an error is a few hundred bytes; the cap only bounds a runaway body.
        let body = axum::body::to_bytes(body, 64 * 1024).await.unwrap_or_default();
        let detail = serde_json::from_slice::<serde_json::Value>(&body)
            .ok()
            .and_then(|problem| {
                problem.get("detail").and_then(serde_json::Value::as_str).map(str::to_owned)
            })
            .unwrap_or_default();
        Self { status, headers: parts.headers, body, detail }
    }

    fn into_response(self) -> Response {
        let mut response = Response::new(Body::from(self.body));
        *response.status_mut() = self.status;
        *response.headers_mut() = self.headers;
        response
    }
}

/// The tag that `name` names by id or by name, when the caller's organization holds it.
async fn tag_named(
    db: &DatabaseConnection,
    scope: &Scope<'_>,
    name: &str,
) -> Result<Option<tag::Model>, ApiError> {
    if let Some(found) = infra::find_tag_by_id(db, name).await? {
        return Ok(scope.in_organization(&found.organization_id).then_some(found));
    }
    let mut found = None;
    for candidate in tag::Entity::find().filter(tag::Column::Name.eq(name)).all(db).await? {
        if scope.in_organization(&candidate.organization_id) {
            found = Some(candidate);
            break;
        }
    }
    Ok(found)
}

/// The ids of the environments of the projects `project_ids`: none for no project.
async fn environments_of_projects(
    db: &DatabaseConnection,
    project_ids: Vec<String>,
) -> Result<HashSet<String>, ApiError> {
    if project_ids.is_empty() {
        return Ok(HashSet::new());
    }
    let ids = environment::Entity::find()
        .filter(environment::Column::ProjectId.is_in(project_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|env| env.environment_id)
        .collect();
    Ok(ids)
}

/// The environments of the projects that carry the tag `name`, when the caller's organization
/// holds it; `None` when there is no such tag.
async fn tagged_environments(
    db: &DatabaseConnection,
    scope: &Scope<'_>,
    name: &str,
) -> Result<Option<HashSet<String>>, ApiError> {
    let Some(tag) = tag_named(db, scope, name).await? else {
        return Ok(None);
    };
    let projects: Vec<String> = infra::find_projects_by_tag(db, &tag.tag_id)
        .await?
        .into_iter()
        .map(|tagging| tagging.project_id)
        .collect();
    Ok(Some(environments_of_projects(db, projects).await?))
}

/// Start the deploy of one resource, or of every resource the projects carrying a tag hold.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/deploy",
    operation_id = "resources_deploy",
    tag = "resources",
    request_body = DeployRequest,
    responses(
        (status = ACCEPTED, body = DeployResponse),
        (status = OK, body = DeployResponse),
    ),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deploy(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<DeployRequest>,
) -> Result<Response, ApiError> {
    let scope = Scope::load(&auth, &state.db).await?;
    let actor = super::actor_of(&auth);
    let mut response = DeployResponse::default();
    match target_of(&body)? {
        Target::One { id, kind } => {
            let resource =
                service_by_id(&state.db, kind, &id).await?.ok_or_else(|| not_found(kind, &id))?;
            match resource.access(&scope, Action::Execute) {
                Access::Hidden => return Err(not_found(kind, &id)),
                Access::Denied => {
                    return Err(ApiError::Forbidden(format!(
                        "permission denied: execute on {}",
                        resource.kind.resource_type()
                    )));
                }
                Access::Granted => {}
            }
            response.deployments.push(start(&state, &resource, actor).await?);
        }
        Target::Tag(name) => {
            let environments = tagged_environments(&state.db, &scope, &name)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("tag {name} not found")))?;
            let mut first_refusal: Option<Problem> = None;
            for resource in services(&state.db, Some(&environments)).await? {
                let resource_type = resource.kind.name();
                match resource.access(&scope, Action::Execute) {
                    Access::Hidden => {}
                    Access::Denied => response.skipped.push(SkippedResource {
                        resource_type,
                        resource_id: resource.id,
                        name: resource.name,
                        reason: format!(
                            "the caller may not deploy it: execute on {} is not granted, or the \
                             tier of its environment does not allow it",
                            resource.kind.resource_type()
                        ),
                        status: StatusCode::FORBIDDEN.as_u16(),
                    }),
                    Access::Granted => match start(&state, &resource, actor.clone()).await {
                        Ok(queued) => response.deployments.push(queued),
                        Err(error) => {
                            let problem = Problem::of(error).await;
                            response.skipped.push(SkippedResource {
                                resource_type,
                                resource_id: resource.id,
                                name: resource.name,
                                reason: problem.detail.clone(),
                                status: problem.status.as_u16(),
                            });
                            first_refusal.get_or_insert(problem);
                        }
                    },
                }
            }
            // Nothing queued and something refused: the refusal is the answer, with its
            // status and its headers, as a full queue says when to come back.
            if response.deployments.is_empty()
                && let Some(refusal) = first_refusal
            {
                return Ok(refusal.into_response());
            }
        }
    }
    let status =
        if response.deployments.is_empty() { StatusCode::OK } else { StatusCode::ACCEPTED };
    Ok((status, Json(response)).into_response())
}

/// The query of `GET /resources`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListResourcesQuery {
    /// Only this kind: `application`, `compose`, or the slug of a database engine.
    pub resource_type: Option<String>,
    /// Only what is in the environments of this project.
    pub project_id: Option<String>,
    /// Only what is in the environments of the projects that carry this tag, by name or by id.
    pub tag: Option<String>,
}

/// One deployable resource, as `GET /resources` lists it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct ResourceItem {
    pub id: String,
    /// `application`, `compose`, or the slug of the database's engine.
    pub resource_type: String,
    pub name: String,
    /// The name of the container, as Docker knows it: where a shell opens, a command runs and
    /// the logs are read. A compose names several: the name of its stack.
    pub container_name: String,
    pub description: Option<String>,
    pub status: String,
    pub project_id: String,
    pub project_name: String,
    pub environment_id: String,
    pub environment_name: String,
    pub server_id: Option<String>,
    pub created_at: String,
    /// Whether `POST /deploy` with this id queues a deploy for this caller.
    pub deployable: bool,
}

/// List the resources `POST /deploy` takes: the applications, the composes and the databases
/// the caller may read.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/resources",
    operation_id = "resources_list_resources",
    tag = "resources",
    params(ListResourcesQuery),
    responses((status = OK, body = Vec<ResourceItem>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_resources(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListResourcesQuery>,
) -> Result<Json<Vec<ResourceItem>>, ApiError> {
    let kind = match query.resource_type.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        None => None,
        Some(raw) => Some(
            Kind::parse(raw).ok_or_else(|| ApiError::BadRequest(format!(
                "unknown resource_type {raw}: application, compose, or the slug of a database engine"
            )))?,
        ),
    };
    let scope = Scope::load(&auth, &state.db).await?;
    let in_environments: Option<HashSet<String>> =
        if let Some(project) = query.project_id.as_deref().map(str::trim) {
            Some(environments_of_projects(&state.db, vec![project.to_owned()]).await?)
        } else if let Some(tag) = query.tag.as_deref().map(str::trim) {
            Some(tagged_environments(&state.db, &scope, tag).await?.unwrap_or_default())
        } else {
            None
        };
    let names: HashMap<String, String> = projects(&state.db)
        .await?
        .into_iter()
        .filter(|project| scope.reads_project(project))
        .map(|project| (project.id.clone(), project.name))
        .collect();
    let places: HashMap<String, (String, String)> = environments(&state.db)
        .await?
        .into_iter()
        .filter(|environment| names.contains_key(&environment.project_id))
        .map(|environment| (environment.id.clone(), (environment.name, environment.project_id)))
        .collect();
    let mut items = Vec::new();
    for resource in services(&state.db, in_environments.as_ref()).await? {
        if kind.is_some_and(|kind| kind != resource.kind) {
            continue;
        }
        let Some((environment_name, project_id)) = places.get(&resource.environment_id) else {
            continue;
        };
        if resource.access(&scope, Action::Read) != Access::Granted {
            continue;
        }
        let Some(project_name) = names.get(project_id) else {
            continue;
        };
        let deployable = resource.access(&scope, Action::Execute) == Access::Granted;
        items.push(ResourceItem {
            id: resource.id,
            resource_type: resource.kind.name(),
            name: resource.name,
            container_name: resource.container_name,
            description: resource.description,
            status: resource.status,
            project_id: project_id.clone(),
            project_name: project_name.clone(),
            environment_id: resource.environment_id,
            environment_name: environment_name.clone(),
            server_id: resource.server_id,
            created_at: resource.created_at,
            deployable,
        });
    }
    items.sort_by(|a, b| (&a.resource_type, &a.name).cmp(&(&b.resource_type, &b.name)));
    Ok(Json(items))
}

/// The query of `GET /search`.
#[derive(Debug, Default, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SearchQuery {
    /// What the name or the description of a resource contains, whatever the case.
    pub q: Option<String>,
}

/// One result of `GET /search`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SearchHit {
    pub id: String,
    /// `project`, `application`, `compose`, the slug of a database's engine, or `server`.
    pub resource_type: String,
    pub name: String,
    pub description: Option<String>,
    /// The status of the application, the compose, the database or the server.
    pub status: Option<String>,
    /// The project it is in, where it is in one.
    pub project_id: Option<String>,
    /// The environment it is in, where it is in one.
    pub environment_id: Option<String>,
}

/// The answer of `GET /search`.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SearchResponse {
    pub data: Vec<SearchHit>,
    /// The most each kind of resource contributes.
    pub limit_per_type: usize,
}

/// Whether the lower-cased `text` of a name or a description contains `needle`.
fn matches(text: Option<&str>, needle: &str) -> bool {
    text.is_some_and(|text| text.to_lowercase().contains(needle))
}

/// Search projects, applications, compose, databases and servers by name or description,
/// each kind under its own permission, and name only what the caller may read.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/search",
    operation_id = "resources_search",
    tag = "resources",
    params(SearchQuery),
    responses((status = OK, body = SearchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn search(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<SearchResponse>, ApiError> {
    let needle = query.q.unwrap_or_default().trim().to_lowercase();
    if needle.is_empty() {
        return Ok(Json(SearchResponse {
            data: Vec::new(),
            limit_per_type: SEARCH_LIMIT_PER_TYPE,
        }));
    }
    let scope = Scope::load(&auth, &state.db).await?;
    let projects = projects(&state.db).await?;
    let names: HashMap<String, String> = projects
        .iter()
        .filter(|project| scope.reads_project(project))
        .map(|project| (project.id.clone(), project.name.clone()))
        .collect();
    let places: HashMap<String, String> = environments(&state.db)
        .await?
        .into_iter()
        .filter(|environment| names.contains_key(&environment.project_id))
        .map(|environment| (environment.id.clone(), environment.project_id))
        .collect();
    let mut hits = Vec::new();
    for project in &projects {
        if scope.reads_project(project)
            && (matches(Some(&project.name), &needle)
                || matches(project.description.as_deref(), &needle))
        {
            hits.push(SearchHit {
                id: project.id.clone(),
                resource_type: "project".to_owned(),
                name: project.name.clone(),
                description: project.description.clone(),
                status: None,
                project_id: Some(project.id.clone()),
                environment_id: None,
            });
        }
    }
    for server in servers(&state.db).await? {
        if scope.reads_server(&server)
            && (matches(Some(&server.name), &needle)
                || matches(server.description.as_deref(), &needle))
        {
            hits.push(SearchHit {
                id: server.id,
                resource_type: "server".to_owned(),
                name: server.name,
                description: server.description,
                status: Some(format!("{:?}", server.status).to_lowercase()),
                project_id: None,
                environment_id: None,
            });
        }
    }
    for resource in services(&state.db, None).await? {
        if resource.access(&scope, Action::Read) != Access::Granted
            || (!matches(Some(&resource.name), &needle)
                && !matches(resource.description.as_deref(), &needle))
        {
            continue;
        }
        hits.push(SearchHit {
            id: resource.id,
            resource_type: resource.kind.name(),
            name: resource.name,
            description: resource.description,
            status: Some(resource.status),
            project_id: places.get(&resource.environment_id).cloned(),
            environment_id: Some(resource.environment_id),
        });
    }
    hits.sort_by(|a, b| (&a.resource_type, &a.name).cmp(&(&b.resource_type, &b.name)));
    let mut per_type: HashMap<String, usize> = HashMap::new();
    hits.retain(|hit| {
        let count = per_type.entry(hit.resource_type.clone()).or_default();
        *count += 1;
        *count <= SEARCH_LIMIT_PER_TYPE
    });
    Ok(Json(SearchResponse { data: hits, limit_per_type: SEARCH_LIMIT_PER_TYPE }))
}
