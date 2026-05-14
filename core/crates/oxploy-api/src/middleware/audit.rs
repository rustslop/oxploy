//! Audit-log middleware for Axum.
//!
//! Intercepts requests to `/api/v1/*` and writes an audit log entry after
//! the handler completes. The write is fire-and-forget via `tokio::spawn`
//! so it never blocks the response.
//!
//! Skipped endpoints:
//! - Health checks (`/api/v1/health`, `/api/v1/settings/health`)
//! - Public auth endpoints (login, register, forgot-password, reset-password)
//! - WebSocket upgrade requests (any request with `Connection: Upgrade`)

#![cfg(feature = "cloud")]
#![allow(clippy::missing_docs_in_private_items)]

use axum::extract::Request;
use axum::http::{HeaderMap, Method};
use axum::middleware::Next;
use axum::response::Response;
use chrono::Utc;
use sea_orm::{ActiveModelTrait, Set};
use ulid::Ulid;

use crate::extractors::MaybeAuthUser;
use crate::state::AppState;
use oxploy_infra::db::entities::audit_log;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Paths that should not be audit-logged.
const SKIP_PATHS: &[&str] = &[
    "/api/v1/health",
    "/api/v1/settings/health",
    "/api/v1/settings/infrastructure-health",
    "/api/v1/auth/login",
    "/api/v1/auth/register",
    "/api/v1/auth/forgot-password",
    "/api/v1/auth/reset-password",
    "/api/v1/settings/version",
    "/api/v1/settings/stats",
    "/api/v1/settings/requests/active",
    "/api/v1/github/webhook",
];

/// HTTP methods that are "read" actions -- only mutating actions are logged.
const READ_METHODS: &[Method] = &[Method::GET, Method::HEAD, Method::OPTIONS];

// ---------------------------------------------------------------------------
// Middleware implementation
// ---------------------------------------------------------------------------

/// Audit-log middleware that records mutating API operations.
///
/// Uses `from_fn_with_state` to access the database connection. Writes
/// audit entries fire-and-forget via `tokio::spawn` to avoid blocking
/// the response.
pub async fn audit_middleware_with_state(
    axum::extract::State(state): axum::extract::State<AppState>,
    MaybeAuthUser(maybe_auth): MaybeAuthUser,
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let headers = req.headers().clone();

    // Skip WebSocket upgrade requests.
    if is_ws_upgrade(&headers) {
        return next.run(req).await;
    }

    // Skip non-API paths.
    if !path.starts_with("/api/v1/") {
        return next.run(req).await;
    }

    // Skip health/public endpoints.
    if SKIP_PATHS.iter().any(|skip| path == *skip) {
        return next.run(req).await;
    }

    // Skip GET/HEAD/OPTIONS -- only audit mutating actions.
    if READ_METHODS.contains(&method) {
        return next.run(req).await;
    }

    // Run the handler and capture the response status.
    let response = next.run(req).await;
    let status = response.status();

    // Only log successful (2xx) and client-error (4xx) requests.
    // 5xx errors are already traced; logging them here would be noisy.
    if status.is_server_error() {
        return response;
    }

    // Extract user info for the audit entry.
    let (user_id, user_email, user_role) = match &maybe_auth {
        Some(auth) => {
            let role = match auth.member_role() {
                oxploy_auth::MemberRole::Owner => "admin",
                oxploy_auth::MemberRole::Member => "member",
            };
            (
                Some(auth.user_id()),
                String::new(), // Email would need a DB lookup; we store the user_id instead.
                role.to_owned(),
            )
        }
        None => (None, String::from("anonymous"), String::from("none")),
    };

    // Determine action and resource type from the request.
    let action = method_to_action(&method);
    let resource_type = path_to_resource_type(&path);
    let resource_id = path_to_resource_id(&path);

    // Build the audit log entry.
    let entry = audit_log::ActiveModel {
        id: Set(Ulid::new().to_string()),
        organization_id: Set(None),
        user_id: Set(user_id),
        user_email: Set(user_email),
        user_role: Set(user_role),
        action: Set(action),
        resource_type: Set(resource_type),
        resource_id: Set(resource_id),
        resource_name: Set(None),
        metadata: Set(None),
        created_at: Set(Utc::now().naive_utc()),
    };

    // Fire-and-forget DB write. Do NOT block the response.
    let db = state.db.clone();
    tokio::spawn(async move {
        if let Err(e) = entry.insert(&db).await {
            tracing::error!(error = %e, "failed to write audit log entry");
        }
    });

    response
}

// ---------------------------------------------------------------------------
// AuditLogLayer (tower Layer wrapper)
// ---------------------------------------------------------------------------

/// Tower layer that wraps the audit middleware.
///
/// Use this when composing layers on a router:
///
/// ```ignore
/// use oxploy_api::middleware::AuditLogLayer;
///
/// let api_router = Router::new()
///     .route("/applications", get(list).post(create))
///     .layer(AuditLogLayer);
/// ```
pub struct AuditLogLayer;

impl<S> tower::Layer<S> for AuditLogLayer {
    type Service = axum::middleware::FromFnLayer<S, AppState, audit_middleware_with_state>;

    fn layer(&self, inner: S) -> Self::Service {
        axum::middleware::from_fn_with_state(inner, audit_middleware_with_state)
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Check if the request is a WebSocket upgrade.
fn is_ws_upgrade(headers: &HeaderMap) -> bool {
    headers
        .get(http::header::CONNECTION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.eq_ignore_ascii_case("upgrade"))
        .unwrap_or(false)
}

/// Map an HTTP method to an audit action string.
fn method_to_action(method: &Method) -> String {
    match *method {
        Method::POST => "create".to_owned(),
        Method::PUT | Method::PATCH => "update".to_owned(),
        Method::DELETE => "delete".to_owned(),
        _ => "unknown".to_owned(),
    }
}

/// Extract the resource type from the URL path.
///
/// `/api/v1/applications` -> "Application"
/// `/api/v1/applications/abc123/deploy` -> "Application"
/// `/api/v1/settings/reload-server` -> "Settings"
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

/// Convert a kebab-case or lowercase string to PascalCase.
///
/// `"my-resource"` -> `"MyResource"`
/// `"server"` -> `"Server"`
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
    if result.is_empty() {
        String::from("Unknown")
    } else {
        result
    }
}

/// Extract the resource ID from the URL path.
///
/// `/api/v1/applications/abc123` -> Some("abc123")
/// `/api/v1/applications/abc123/deploy` -> Some("abc123")
/// `/api/v1/applications` -> None
fn path_to_resource_id(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/api/v1/")?;
    let segments: Vec<&str> = rest.split('/').collect();
    // The second segment (index 1) is typically the resource ID.
    // Skip if it looks like a sub-resource action (e.g., "deploy", "stop").
    segments.get(1).and_then(|id| {
        if id.is_empty() || matches!(*id, "search" | "count" | "export" | "templates") {
            None
        } else {
            Some(id.to_owned())
        }
    })
}
