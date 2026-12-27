use axum::body::Body;
use axum::extract::{FromRequestParts, MatchedPath, Request, State};
use axum::http::{Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use oxploy_infra::db::entities::deployment;
use sea_orm::EntityTrait;
use serde_json::Value;

use crate::audit::{self, target::Target};
use crate::error::ApiError;
use crate::extractors::MaybeAuthUser;
use crate::key_limit::KeyLimit;
use crate::routers::ownership::{DeploymentOwners, Owner};
use crate::state::AppState;

const BODY_LIMIT: usize = 2 * 1024 * 1024;

const ENGINES: &[&str] = &[
    "postgres",
    "mysql",
    "mariadb",
    "mongo",
    "redis",
    "libsql",
    "clickhouse",
    "dragonfly",
    "keydb",
    "valkey",
    "timescaledb",
    "postgis",
    "sqlite",
    "rustfs",
    "cassandra",
    "scylla",
];

const OWNED: &[&str] = &[
    "domains",
    "ports",
    "redirects",
    "security",
    "mounts",
    "backups",
    "volume-backups",
    "schedules",
    "rollbacks",
    "preview-deployments",
    "patches",
];

const SERVICE_KEYS: &[&str] = &[
    "application_id",
    "compose_id",
    "postgres_id",
    "mysql_id",
    "mariadb_id",
    "mongo_id",
    "redis_id",
    "libsql_id",
    "engine_database_id",
    "service_id",
    "service_database_id",
    "depends_on_id",
];

fn is_service_family(family: &str) -> bool {
    family == "applications" || family == "compose" || ENGINES.contains(&family)
}

fn open_read(segments: &[&str]) -> bool {
    match segments {
        [
            "health" | "capabilities" | "database-engines" | "projects" | "deployments"
            | "resources" | "search" | "templates",
        ]
        | ["users", "me"]
        | ["users", "me", "permissions"]
        | ["projects" | "environments", "search"]
        | ["deployments", "centralized"]
        | ["templates", _]
        | ["overview", "services" | "domains" | "backups"] => true,
        [family] => is_service_family(family) || OWNED.contains(family),
        [family, "search"] => is_service_family(family),
        _ => false,
    }
}

fn not_found() -> ApiError {
    ApiError::NotFound("not found".to_owned())
}

fn require(allowed: bool) -> Result<(), ApiError> {
    if allowed { Ok(()) } else { Err(not_found()) }
}

fn in_full_project(limit: &KeyLimit, service: &str) -> bool {
    limit.service_environments.get(service).is_some_and(|env| limit.full_environments.contains(env))
}

fn service_ids_of(row: &serde_json::Map<String, Value>) -> Vec<String> {
    row.iter()
        .filter(|(column, _)| {
            let column: String =
                column.chars().filter(|c| *c != '_').collect::<String>().to_ascii_lowercase();
            SERVICE_KEYS.iter().any(|key| key.replace('_', "") == column)
        })
        .filter_map(|(_, value)| value.as_str().map(str::to_owned))
        .collect()
}

async fn owns_deployment(
    state: &AppState,
    limit: &KeyLimit,
    deployment_id: &str,
) -> Result<bool, ApiError> {
    let Some(row) = deployment::Entity::find_by_id(deployment_id.to_owned()).one(&state.db).await?
    else {
        return Ok(false);
    };
    let owners = DeploymentOwners::load(&state.db, std::slice::from_ref(&row)).await?;
    Ok(match owners.owner(&row) {
        Owner::Service(id) | Owner::ServiceDatabase(id) => limit.services.contains(&id),
        Owner::Server(_) | Owner::Platform => false,
    })
}

async fn owns_row(
    state: &AppState,
    limit: &KeyLimit,
    family: &str,
    id: &str,
) -> Result<bool, ApiError> {
    let Some(row) = async {
        match Target::family(family, id) {
            Some(target) => target.load(&state.db).await,
            None => None,
        }
    }
    .await
    else {
        return Ok(false);
    };
    if family == "rollbacks" {
        let deployment = row.get("deploymentId").or_else(|| row.get("deployment_id"));
        return match deployment.and_then(Value::as_str) {
            Some(deployment) => owns_deployment(state, limit, deployment).await,
            None => Ok(false),
        };
    }
    let ids = service_ids_of(&row);
    Ok(!ids.is_empty() && ids.iter().all(|id| limit.services.contains(id)))
}

async fn route(
    state: &AppState,
    limit: &KeyLimit,
    method: &Method,
    template: &[&str],
    path: &[&str],
) -> Result<(), ApiError> {
    let read = matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS);
    let has_param = |at: usize| template.get(at).is_some_and(|s| s.starts_with('{'));
    let param = |at: usize| path.get(at).copied().unwrap_or_default();

    if !template.iter().any(|segment| segment.starts_with('{')) && read {
        return require(open_read(template));
    }
    match template {
        ["ws", "listen-deployment", _] => require(owns_deployment(state, limit, param(2)).await?),
        ["projects", _, rest @ ..] if has_param(1) => {
            let id = param(1);
            if read && rest.is_empty() {
                require(limit.visible_projects.contains(id))
            } else {
                require(limit.full_projects.contains(id) && rest != ["duplicate"])
            }
        }
        ["environments", _, rest @ ..] if has_param(1) => {
            let id = param(1);
            if read && rest.is_empty() {
                require(limit.visible_environments.contains(id))
            } else {
                require(limit.full_environments.contains(id))
            }
        }
        ["deployments", "application" | "compose", _] | ["mounts", "application", _, ..] => {
            require(limit.services.contains(param(2)))
        }
        ["deployments", _, ..] if has_param(1) => {
            require(owns_deployment(state, limit, param(1)).await?)
        }
        ["mounts", "service", _, _] => require(limit.services.contains(param(3))),
        [family, _, rest @ ..] if has_param(1) && is_service_family(family) => {
            let id = param(1);
            require(limit.services.contains(id))?;
            match rest {
                ["move-server"] => Err(not_found()),
                ["clone" | "duplicate" | "move"] => require(in_full_project(limit, id)),
                _ => Ok(()),
            }
        }
        [family, _, ..] if has_param(1) && OWNED.contains(family) => {
            require(owns_row(state, limit, family, param(1)).await?)
        }
        [family] if !read && (is_service_family(family) || OWNED.contains(family)) => Ok(()),
        ["mounts", "bulk"] | ["templates", _, "deploy" | "preview"] => Ok(()),
        ["templates", _] | ["environments"]
            if matches!(
                (read, template.first()),
                (true, Some(&"templates")) | (false, Some(&"environments"))
            ) =>
        {
            Ok(())
        }
        _ => Err(not_found()),
    }
}

#[derive(Default)]
struct References {
    count: usize,
    refused: bool,
}

impl References {
    fn take(&mut self, limit: &KeyLimit, own_environment: Option<&str>, value: &Value) {
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    self.field(limit, own_environment, key, value);
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.take(limit, own_environment, item);
                }
            }
            _ => {}
        }
    }

    fn field(&mut self, limit: &KeyLimit, own_environment: Option<&str>, key: &str, value: &Value) {
        if key == "schedule_type"
            && value.as_str().is_some_and(|kind| !matches!(kind, "application" | "compose"))
        {
            self.refused = true;
        }
        let single = key.strip_suffix('s').filter(|k| k.ends_with("_id")).unwrap_or(key);
        let ids: Vec<&str> = match value {
            Value::String(id) if !id.is_empty() => vec![id],
            Value::Array(items) if single != key => {
                items.iter().filter_map(Value::as_str).collect()
            }
            _ => return self.take(limit, own_environment, value),
        };
        for id in ids {
            let allowed = match single {
                "project_id" | "target_project_id" => limit.full_projects.contains(id),
                "environment_id" | "target_environment_id" => {
                    limit.full_environments.contains(id) || own_environment == Some(id)
                }
                key if SERVICE_KEYS.contains(&key) => limit.services.contains(id),
                _ => return,
            };
            self.count += 1;
            self.refused |= !allowed;
        }
    }
}

async fn check(
    state: &AppState,
    limit: &KeyLimit,
    req: Request,
    template: &[&str],
    path: &[&str],
) -> Result<Request, ApiError> {
    let method = req.method().clone();
    route(state, limit, &method, template, path).await?;
    if matches!(method, Method::GET | Method::HEAD | Method::OPTIONS | Method::DELETE) {
        return Ok(req);
    }
    let needs_reference = matches!(template, [family] if *family != "mounts" || method == Method::POST)
        || matches!(template, ["mounts", "bulk"] | ["templates", _, "deploy" | "preview"]);
    let json = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    if !json {
        require(!needs_reference)?;
        return Ok(req);
    }
    let (parts, body) = req.into_parts();
    let bytes = axum::body::to_bytes(body, BODY_LIMIT).await.map_err(|_| not_found())?;
    let own_environment = match template {
        [family, id, ..] if id.starts_with('{') && is_service_family(family) => {
            path.get(1).and_then(|id| limit.service_environments.get(*id)).map(String::as_str)
        }
        _ => None,
    };
    let mut references = References::default();
    if let Ok(value) = serde_json::from_slice::<Value>(&bytes) {
        references.take(limit, own_environment, &value);
    }
    require(!references.refused && (!needs_reference || references.count > 0))?;
    Ok(Request::from_parts(parts, Body::from(bytes)))
}

pub async fn key_limit_guard(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let bearer = req.headers().contains_key(header::AUTHORIZATION)
        || req.headers().contains_key(header::SEC_WEBSOCKET_PROTOCOL);
    let Some(matched) = req.extensions().get::<MatchedPath>().cloned() else {
        return next.run(req).await;
    };
    if !bearer {
        return next.run(req).await;
    }
    let (mut parts, body) = req.into_parts();
    let auth = match MaybeAuthUser::from_request_parts(&mut parts, &state).await {
        Ok(MaybeAuthUser(auth)) => auth,
        Err(never) => match never {},
    };
    let req = Request::from_parts(parts, body);
    let Some(limit) = auth.as_ref().and_then(|auth| auth.key_limit()) else {
        return next.run(req).await;
    };
    let template: Vec<String> = segments(matched.as_str());
    let path: Vec<String> = segments(req.uri().path());
    let template: Vec<&str> = template.iter().map(String::as_str).collect();
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    match check(&state, limit, req, &template, &path).await {
        Ok(req) => next.run(req).await,
        Err(error) => {
            audit::deny();
            error.into_response()
        }
    }
}

fn segments(path: &str) -> Vec<String> {
    path.strip_prefix("/api/v1")
        .unwrap_or(path)
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect()
}
