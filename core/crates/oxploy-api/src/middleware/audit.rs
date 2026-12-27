use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::extract::{MatchedPath, Request};
use axum::http::{HeaderMap, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use chrono::Utc;
use oxploy_infra::db::entities::{audit_log, member, user};
use oxploy_infra::db::services::auth as auth_service;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use serde_json::{Map, Value};
use tokio::sync::Semaphore;
use ulid::Ulid;

use crate::audit::{self, Entry, Trail, security, target::Target};
use crate::extractors::{client_ip_from, peer_of};
use crate::state::AppState;

const SKIP_PATHS: &[&str] = &[
    "/api/v1/health",
    "/api/v1/settings/health",
    "/api/v1/settings/infrastructure-health",
    "/api/v1/auth/cli/start",
    "/api/v1/auth/cli/poll",
    "/api/v1/settings/version",
    "/api/v1/settings/stats",
    "/api/v1/settings/requests/active",
    "/api/v1/github/webhook",
];

const READ_METHODS: &[Method] = &[Method::GET, Method::HEAD, Method::OPTIONS];

const BODY_LIMIT: usize = 256 * 1024;
const SNAPSHOT_TIMEOUT: Duration = Duration::from_millis(300);
static WRITERS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(64)));

struct Seen {
    method: Method,
    template: Vec<String>,
    path: Vec<String>,
    status: StatusCode,
    ip: Option<String>,
    user_agent: Option<String>,
    secret_in_path: bool,
    target: Option<Target>,
    before: Option<Map<String, Value>>,
    body: Option<Map<String, Value>>,
}

fn segments(path: &str) -> Vec<String> {
    path.strip_prefix("/api/v1")
        .unwrap_or(path)
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect()
}

fn borrowed(segments: &[String]) -> Vec<&str> {
    segments.iter().map(String::as_str).collect()
}

fn sign_in_method(template: &[&str]) -> Option<&'static str> {
    match template {
        ["auth", "login"] => Some("password"),
        ["auth", "2fa", "challenge"] => Some("second_factor"),
        ["auth", "passkey", "login", "finish"] => Some("passkey"),
        ["auth", "oauth", _, "callback"] => Some("oauth"),
        ["sso", _, "callback" | "acs"] => Some("sso"),
        _ => None,
    }
}

async fn read_body(req: Request) -> (Request, Option<Map<String, Value>>) {
    let small = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
        .is_some_and(|length| length <= BODY_LIMIT);
    let json = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    if !small || !json {
        return (req, None);
    }
    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, BODY_LIMIT).await else {
        return (Request::from_parts(parts, Body::empty()), None);
    };
    let fields = serde_json::from_slice(&bytes).ok();
    (Request::from_parts(parts, Body::from(bytes)), fields)
}

async fn snapshot(db: &DatabaseConnection, target: Option<&Target>) -> Option<Map<String, Value>> {
    tokio::time::timeout(SNAPSHOT_TIMEOUT, target?.load(db)).await.ok().flatten()
}

/// Record what mutating requests and sign-ins came to.
pub async fn audit_middleware_with_state(
    axum::extract::State(state): axum::extract::State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_owned();
    if is_ws_upgrade(req.headers())
        || !path.starts_with("/api/v1/")
        || SKIP_PATHS.contains(&path.as_str())
    {
        return next.run(req).await;
    }
    let method = req.method().clone();
    let matched = req.extensions().get::<MatchedPath>().map(|m| segments(m.as_str()));
    let secret_in_path =
        matched.as_ref().is_none_or(|t| t.iter().any(|s| s == "{token}" || s == "{refresh_token}"));
    let routed = matched.is_some();
    let template = matched.unwrap_or_default();
    let path_segments = segments(&path);
    let mutating = !READ_METHODS.contains(&method);
    let watched = mutating || sign_in_method(&borrowed(&template)).is_some();
    let ip = client_ip_from(peer_of(req.extensions()), req.headers()).map(|ip| ip.to_string());
    let user_agent = user_agent(req.headers());

    let target = (mutating && !secret_in_path)
        .then(|| audit::target::of_route(&borrowed(&template), &borrowed(&path_segments)))
        .flatten();
    let before = snapshot(&state.db, target.as_ref()).await;
    let (req, body) = if mutating && routed { read_body(req).await } else { (req, None) };

    let trail = Arc::new(Mutex::new(Trail::default()));
    let response = audit::scope(trail.clone(), next.run(req)).await;
    let trail = std::mem::take(&mut *trail.lock().unwrap_or_else(PoisonError::into_inner));
    if trail.entries.is_empty() && !watched {
        return response;
    }

    let seen = Seen {
        method,
        template,
        path: path_segments,
        status: response.status(),
        ip,
        user_agent,
        secret_in_path,
        target,
        before,
        body,
    };
    if let Ok(permit) = WRITERS.clone().try_acquire_owned() {
        let db = state.db.clone();
        tokio::spawn(async move {
            write(&db, seen, trail).await;
            drop(permit);
        });
    } else {
        tracing::warn!(path, "audit log is behind; an entry was dropped");
    }
    response
}

fn user_agent(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.chars().take(512).collect())
}

fn outcome(status: StatusCode, denied: bool) -> &'static str {
    if status.is_success() || status.is_redirection() {
        "success"
    } else if denied
        || matches!(
            status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
        )
    {
        "denied"
    } else {
        "failed"
    }
}

fn generic_entry(seen: &Seen, sign_in: bool) -> Entry {
    let joined = format!("/api/v1/{}", seen.path.join("/"));
    Entry {
        action: if sign_in { "auth.login".to_owned() } else { method_to_action(&seen.method) },
        resource_type: path_to_resource_type(&joined),
        resource_id: path_to_resource_id(&joined).filter(|_| !seen.secret_in_path),
        ..Entry::default()
    }
}

async fn changes_of(db: &DatabaseConnection, seen: &Seen) -> Vec<Value> {
    if seen.method == Method::DELETE {
        return Vec::new();
    }
    let after = snapshot(db, seen.target.as_ref()).await;
    let changed = match (&seen.before, &after) {
        (Some(before), Some(after)) => audit::diff(before, after),
        _ => Vec::new(),
    };
    let replaces = matches!(seen.method, Method::PUT | Method::PATCH);
    let elsewhere = seen.before.is_none() || seen.template.len() > 2;
    match &seen.body {
        Some(body) if changed.is_empty() && replaces && elsewhere => audit::from_body(body),
        _ => changed,
    }
}

async fn membership(db: &DatabaseConnection, user_id: &str) -> Option<String> {
    member::Entity::find()
        .filter(member::Column::UserId.eq(user_id))
        .one(db)
        .await
        .ok()
        .flatten()
        .map(|m| m.organization_id)
}

async fn write(db: &DatabaseConnection, seen: Seen, trail: Trail) {
    let template = borrowed(&seen.template);
    let path = borrowed(&seen.path);
    let sign_in = sign_in_method(&template);
    let outcome = outcome(seen.status, trail.denied);
    let mut entries = trail.entries;
    if entries.is_empty() {
        let mut entry = generic_entry(&seen, sign_in.is_some());
        if sign_in.is_some() && outcome == "success" && trail.signed_in.is_none() {
            entry.metadata = Some("second factor pending".to_owned());
        }
        entries.push(entry);
    }
    let changes = if outcome == "success" { changes_of(db, &seen).await } else { Vec::new() };
    let name = seen
        .before
        .as_ref()
        .and_then(|row| row.get("name"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let claimed = match (&trail.actor, &trail.claimed_email) {
        (None, Some(email)) => auth_service::find_user_by_email(db, email).await.ok().flatten(),
        _ => None,
    };
    let actor = trail.actor.unwrap_or_default();

    for (index, entry) in entries.into_iter().enumerate() {
        let signed_in = trail.signed_in.clone().filter(|_| index == 0);
        let user_id = signed_in
            .clone()
            .or(entry.user_id)
            .or_else(|| Some(actor.user_id.clone()).filter(|id| !id.is_empty()))
            .or_else(|| claimed.as_ref().map(|u| u.id.clone()));
        let mut email = entry.user_email;
        let mut role = entry.user_role;
        if role.is_empty() {
            role = actor.role.clone().unwrap_or_default();
        }
        if (email.is_empty() || email == "anonymous" || role.is_empty())
            && let Some(id) = &user_id
            && let Ok(Some(found)) = user::Entity::find_by_id(id.clone()).one(db).await
        {
            email = found.email;
            if role.is_empty() {
                role = found.role;
            }
        }
        if email.is_empty() {
            email = trail.claimed_email.clone().unwrap_or_else(|| {
                if user_id.is_none() { "anonymous".to_owned() } else { String::new() }
            });
        }
        let mut organization_id = entry.organization_id.or_else(|| actor.organization_id.clone());
        if organization_id.is_none()
            && (sign_in.is_some() || entry.action.starts_with("auth."))
            && let Some(id) = &user_id
        {
            organization_id = membership(db, id).await;
        }
        let auth_method = if actor.auth_method.is_empty() {
            sign_in.unwrap_or("anonymous")
        } else {
            actor.auth_method
        };
        let changes = (index == 0 && !changes.is_empty()).then(|| Value::Array(changes.clone()));
        let row = audit_log::Model {
            id: Ulid::new().to_string(),
            organization_id,
            user_id,
            user_email: email,
            user_role: if role.is_empty() { "none".to_owned() } else { role },
            action: entry.action,
            resource_type: entry.resource_type,
            resource_id: entry.resource_id,
            resource_name: entry.resource_name.or_else(|| name.clone()),
            metadata: entry.metadata,
            created_at: Utc::now().naive_utc(),
            outcome: Some(outcome.to_owned()),
            status_code: Some(i32::from(seen.status.as_u16())),
            ip_address: seen.ip.clone(),
            user_agent: seen.user_agent.clone(),
            auth_method: Some(auth_method.to_owned()),
            api_key_id: actor.api_key_id.clone(),
            api_key_name: actor.api_key_name.clone(),
            impersonator_id: actor.impersonator_id.clone(),
            changes,
            sign_in: signed_in.is_some(),
        };
        let active: audit_log::ActiveModel = row.clone().into();
        if let Err(e) = active.reset_all().insert(db).await {
            tracing::error!(error = %e, "failed to write audit log entry");
            continue;
        }
        security::observe(
            db,
            security::Observed {
                template: &template,
                path: &path,
                row: &row,
                body_role: seen
                    .body
                    .as_ref()
                    .and_then(|body| body.get("role"))
                    .and_then(Value::as_str),
            },
        )
        .await;
    }
}

pub(super) fn is_ws_upgrade(headers: &HeaderMap) -> bool {
    headers
        .get(http::header::CONNECTION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("upgrade"))
}

fn method_to_action(method: &Method) -> String {
    match *method {
        Method::POST => "create".to_owned(),
        Method::PUT | Method::PATCH => "update".to_owned(),
        Method::DELETE => "delete".to_owned(),
        _ => "unknown".to_owned(),
    }
}

fn path_to_resource_type(path: &str) -> String {
    let rest = path.strip_prefix("/api/v1/").unwrap_or(path);
    let segment = rest.split('/').next().unwrap_or("unknown");

    match segment {
        "applications" => String::from("Application"),
        "compose" => String::from("Compose"),
        "deployments" => String::from("Deployment"),
        "servers" => String::from("Server"),
        "projects" => String::from("Project"),
        "organizations" => String::from("Organization"),
        "environments" => String::from("Environment"),
        "users" => String::from("User"),
        "domains" => String::from("Domain"),
        "certificates" => String::from("Certificate"),
        "registry" => String::from("Registry"),
        "ssh-keys" => String::from("SshKey"),
        "notifications" => String::from("Notification"),
        "backups" => String::from("Backup"),
        "schedules" => String::from("Schedule"),
        "settings" => String::from("Settings"),
        "git-providers" => String::from("GitProvider"),
        "destinations" => String::from("Destination"),
        "patches" => String::from("Patch"),
        "rollbacks" => String::from("Rollback"),
        "preview-deployments" => String::from("PreviewDeployment"),
        "postgres" => String::from("Postgres"),
        "mysql" => String::from("MySQL"),
        "mariadb" => String::from("MariaDB"),
        "mongo" => String::from("MongoDB"),
        "redis" => String::from("Redis"),
        "libsql" => String::from("LibSQL"),
        "mounts" => String::from("Mount"),
        "ports" => String::from("Port"),
        "security" => String::from("Security"),
        "redirects" => String::from("Redirect"),
        "volume-backups" => String::from("VolumeBackup"),
        "custom-roles" => String::from("CustomRole"),
        "audit-logs" => String::from("AuditLog"),
        "tags" => String::from("Tag"),
        "templates" => String::from("Template"),
        "docker" => String::from("Docker"),
        "admin" => String::from("Admin"),
        "ai" => String::from("AI"),
        "cluster" => String::from("Cluster"),
        "swarm" => String::from("Swarm"),
        "monitoring" => String::from("Monitoring"),
        "auth" => String::from("Auth"),
        "github" => String::from("GitHub"),
        "gitlab" => String::from("GitLab"),
        "bitbucket" => String::from("Bitbucket"),
        "gitea" => String::from("Gitea"),
        other => to_pascal_case(other),
    }
}

fn to_pascal_case(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    let mut capitalize_next = true;
    for ch in s.chars() {
        if ch == '-' {
            capitalize_next = true;
        } else if capitalize_next {
            for c in ch.to_uppercase() {
                result.push(c);
            }
            capitalize_next = false;
        } else {
            result.push(ch);
        }
    }
    if result.is_empty() { String::from("Unknown") } else { result }
}

fn path_to_resource_id(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/api/v1/")?;
    let segments: Vec<&str> = rest.split('/').collect();
    segments.get(1).and_then(|id| {
        if id.is_empty() || matches!(*id, "search" | "count" | "export" | "templates") {
            None
        } else {
            Some((*id).to_owned())
        }
    })
}
