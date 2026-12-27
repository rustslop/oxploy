//! Network policies, scale to zero and the edge cache (P21.S05/S06).
//!
//! Network policies are validated at write time with the pure evaluator,
//! then rendered to host firewall rules on the target server; removing the
//! last rule for a service removes the table and restores access. The test
//! endpoint explains the decision for one flow.
//!
//! Scale to zero: an activator registry (oxploy-infra) holds who is awake,
//! who is waiting, and the edge cache. The proxy below is the request
//! path: the first request to a sleeping service wakes it and is held up
//! to the wake timeout, a flood beyond the waiting cap gets a retryable
//! 503, and cacheable responses are served from the edge cache while the
//! origin is down.

use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::FromRequest as _;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use oxploy_domain::mesh::{
    NetpolAction, NetpolFlow, NetpolRule, ScaleToZeroConfig, cache_ttl_secs, evaluate_netpol,
    is_cacheable, validate_netpol_rule,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{app_scale_config, application, network_policy, server};
use oxploy_infra::db::services::core::{find_application_by_id, find_server_by_id, generate_id};
use oxploy_infra::process::ProcessExecutor;
use oxploy_infra::server::activator::{ActivatorRegistry, CacheEntry};
use oxploy_infra::server::netpol;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::Deserialize;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

fn refused(field: &str, reason: String) -> ApiError {
    crate::routers::field_validation_error(field, reason)
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

// ---------------------------------------------------------------------------
// Network policies (MSH-011)
// ---------------------------------------------------------------------------

/// Request body of POST /network-policies.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreatePolicyRequest {
    /// Service the rule protects (its app name).
    pub service: String,
    /// Application the service is, where known: its server is derived.
    pub application_id: Option<String>,
    /// Server to enforce on, where not derived or where several apply.
    pub server_id: Option<String>,
    /// allow or deny.
    pub action: String,
    /// tcp, udp or any.
    pub protocol: String,
    /// Destination port, where the rule names one.
    pub port: Option<u16>,
    /// Source IPv4 or CIDR.
    pub source: Option<String>,
    /// Destination IPv4 or CIDR.
    pub destination: Option<String>,
    /// Service port the default-deny lands on. None is the rule port, else 80.
    pub service_port: Option<u16>,
}

fn rule_of(row: &network_policy::Model) -> Option<NetpolRule> {
    Some(NetpolRule {
        id: Some(row.id.clone()),
        service: row.service.clone(),
        action: NetpolAction::parse(&row.action)?,
        protocol: row.protocol.clone(),
        port: u16::try_from(row.port.unwrap_or(-1)).ok(),
        source: row.source.clone(),
        destination: row.destination.clone(),
    })
}

async fn enabled_rules(state: &AppState, service: &str) -> Result<Vec<NetpolRule>, ApiError> {
    let rows = network_policy::Entity::find()
        .filter(network_policy::Column::Service.eq(service))
        .filter(network_policy::Column::Enabled.eq(true))
        .all(&state.db)
        .await?;
    Ok(rows.iter().filter_map(rule_of).collect())
}

/// Apply (or, with no rules left, remove) the policy of one service on one
/// server.
async fn apply_policy(
    state: &AppState,
    service: &str,
    server_id: &str,
    service_port: u16,
) -> Result<(), ApiError> {
    let rules = enabled_rules(state, service).await?;
    let ctx = state.resolve_server(Some(server_id)).await?;
    let outcome = if rules.is_empty() {
        netpol::remove(&ctx).await
    } else {
        netpol::apply(&ctx, &rules, service_port).await
    };
    ctx.close().await;
    outcome.map_err(|e| {
        ApiError::Upstream(format!("the network policy could not be applied on {server_id}: {e}"))
    })
}

/// POST /network-policies: validate a rule, store it, and enforce it on
/// its server through the host firewall.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/network-policies",
    operation_id = "mesh_create_network_policy",
    tag = "mesh",
    request_body = CreatePolicyRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_policy(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePolicyRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    if let Some(id) = body.application_id.as_deref() {
        crate::tenancy::require_application(&auth, &state.db, id, Action::Update).await?;
    }
    let action = NetpolAction::parse(&body.action).ok_or_else(|| {
        refused("action", format!("action must be allow or deny: {:?}", body.action))
    })?;
    let candidate = NetpolRule {
        id: None,
        service: body.service.trim().to_owned(),
        action,
        protocol: body.protocol.clone(),
        port: body.port,
        source: body.source.clone(),
        destination: body.destination.clone(),
    };
    validate_netpol_rule(&candidate).map_err(|reason| refused("rule", reason))?;
    if candidate.service.is_empty() {
        return Err(refused("service", "the service the rule protects is required".to_owned()));
    }
    // Resolve the enforcing server: explicit, else the application's.
    let mut server_id = body.server_id.clone();
    let mut application_id = body.application_id.clone();
    if let Some(app_id) = application_id.clone() {
        let app = find_application_by_id(&state.db, &app_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("application {app_id} not found")))?;
        if server_id.is_none() {
            server_id.clone_from(&app.server_id);
        }
        application_id = Some(app.application_id);
    }
    let Some(server_id) = server_id.filter(|s| !s.trim().is_empty()) else {
        return Err(refused(
            "server_id",
            "name the server to enforce on, or the application whose server it is".to_owned(),
        ));
    };
    crate::tenancy::require_host(&auth, &state.db, Some(&server_id)).await?;
    find_server_by_id(&state.db, &server_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {server_id} not found")))?;
    let row = network_policy::ActiveModel {
        id: Set(generate_id()),
        service: Set(candidate.service.clone()),
        application_id: Set(application_id),
        server_id: Set(Some(server_id.clone())),
        action: Set(action.as_str().to_owned()),
        protocol: Set(candidate.protocol.trim().to_ascii_lowercase()),
        port: Set(body.port.map(i32::from)),
        source: Set(body.source.clone()),
        destination: Set(body.destination.clone()),
        enabled: Set(true),
        created_at: Set(now()),
        updated_at: Set(now()),
    };
    let created = row.insert(&state.db).await?;
    let service_port = body.service_port.or(body.port).unwrap_or(80);
    apply_policy(&state, &candidate.service, &server_id, service_port).await?;
    Ok(Json(serde_json::json!({
        "id": created.id,
        "service": created.service,
        "action": created.action,
        "protocol": created.protocol,
        "port": created.port,
        "source": created.source,
        "destination": created.destination,
        "server_id": server_id,
        "enforced": true,
    })))
}

/// Query of GET /network-policies.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListPoliciesQuery {
    /// Only this service's rules.
    pub service: Option<String>,
}

fn policy_visible(
    auth: &AuthUser,
    visible: &crate::routers::ownership::Visible,
    row: &network_policy::Model,
) -> bool {
    row.server_id
        .as_deref()
        .map_or_else(|| crate::routers::ownership::instance_wide(auth), |id| visible.server(id))
}

/// GET /network-policies: stored rules, optionally for one service.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/network-policies",
    operation_id = "mesh_list_network_policies",
    tag = "mesh",
    params(ListPoliciesQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_policies(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ListPoliciesQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let visible = crate::routers::ownership::Visible::load(&auth, &state.db).await?;
    let mut finder = network_policy::Entity::find();
    if let Some(service) = query.service.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        finder = finder.filter(network_policy::Column::Service.eq(service));
    }
    let rows = finder.all(&state.db).await?;
    Ok(Json(serde_json::json!({
        "policies": rows.iter().filter(|r| policy_visible(&auth, &visible, r)).map(|r| serde_json::json!({
            "id": r.id, "service": r.service, "application_id": r.application_id,
            "server_id": r.server_id, "action": r.action, "protocol": r.protocol,
            "port": r.port, "source": r.source, "destination": r.destination,
            "enabled": r.enabled,
        })).collect::<Vec<_>>()
    })))
}

/// Query of DELETE /network-policies/{id}.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeletePolicyQuery {
    /// Has to be true.
    pub confirm: Option<bool>,
    /// Service port the remaining rules still guard (for re-apply).
    pub service_port: Option<u16>,
}

/// DELETE /network-policies/{id}: remove the rule and re-apply the rest;
/// removing the last rule of a service removes its firewall table, which
/// restores access.
#[instrument(skip_all, fields(policy_id = %id))]
#[utoipa::path(
    delete,
    path = "/network-policies/{id}",
    operation_id = "mesh_delete_network_policy",
    tag = "mesh",
    params(("id" = String, Path), DeletePolicyQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_policy(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DeletePolicyQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    if query.confirm != Some(true) {
        return Err(refused(
            "confirm",
            "must be true: the rule is removed and the rest re-applied".to_owned(),
        ));
    }
    let row = network_policy::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("network policy {id} not found")))?;
    match row.server_id.as_deref() {
        Some(server_id) => crate::tenancy::require_host(&auth, &state.db, Some(server_id)).await?,
        None => crate::tenancy::require_operator(&auth, &state.db).await?,
    }
    let service = row.service.clone();
    let server_id = row.server_id.clone();
    let row_port = row.port;
    let active: network_policy::ActiveModel = row.into();
    active.delete(&state.db).await?;
    if let Some(server_id) = server_id {
        let port =
            query.service_port.or_else(|| u16::try_from(row_port.unwrap_or(-1)).ok()).unwrap_or(80);
        apply_policy(&state, &service, &server_id, port).await?;
    }
    Ok(Json(serde_json::json!({ "deleted": true, "id": id })))
}

/// One flow to decide (the API shape of a netpol flow).
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TestFlow {
    /// Service the flow is headed to.
    pub service: String,
    /// Protocol of the flow.
    pub protocol: String,
    /// Destination port of the flow.
    pub port: u16,
    /// Source address of the flow.
    pub source: String,
    /// Destination address of the flow.
    pub destination: String,
}

/// Request body of POST /network-policies/test.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct TestPolicyRequest {
    /// One flow to decide.
    pub flow: TestFlow,
}

/// POST /network-policies/test: explain the decision for one flow against
/// the stored rules (deny wins, then allow, then the default).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/network-policies/test",
    operation_id = "mesh_test_network_policy",
    tag = "mesh",
    request_body = TestPolicyRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn test_policy(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<TestPolicyRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let visible = crate::routers::ownership::Visible::load(&auth, &state.db).await?;
    let flow = NetpolFlow {
        service: body.flow.service.clone(),
        protocol: body.flow.protocol.clone(),
        port: body.flow.port,
        source: body.flow.source.clone(),
        destination: body.flow.destination.clone(),
    };
    let rules = enabled_rules(&state, &flow.service).await?;
    let hidden: std::collections::HashSet<String> = network_policy::Entity::find()
        .all(&state.db)
        .await?
        .into_iter()
        .filter(|row| !policy_visible(&auth, &visible, row))
        .map(|row| row.id)
        .collect();
    let rules: Vec<_> = rules
        .into_iter()
        .filter(|rule| rule.id.as_ref().is_none_or(|id| !hidden.contains(id)))
        .collect();
    let decision = evaluate_netpol(&rules, &flow);
    Ok(Json(serde_json::json!({
        "allowed": decision.allowed,
        "matched_rule_id": decision.matched_rule_id,
        "reason": decision.reason,
        "rules_considered": rules.len(),
    })))
}

// ---------------------------------------------------------------------------
// Scale to zero and the edge proxy (MSH-012/013)
// ---------------------------------------------------------------------------

fn config_of(row: &app_scale_config::Model) -> ScaleToZeroConfig {
    ScaleToZeroConfig {
        idle_timeout_secs: row.idle_timeout_secs,
        max_waiting: usize::try_from(row.max_waiting).unwrap_or(20),
        wake_timeout_secs: row.wake_timeout_secs,
    }
}

/// The stored config of one application, where it has one.
async fn scale_row(
    state: &AppState,
    application_id: &str,
) -> Result<Option<app_scale_config::Model>, ApiError> {
    Ok(app_scale_config::Entity::find()
        .filter(app_scale_config::Column::ApplicationId.eq(application_id))
        .one(&state.db)
        .await?)
}

/// Request body of PUT /applications/{id}/scale-to-zero.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct PutScaleRequest {
    /// Whether scale-to-zero (and its activator) is on for the application.
    pub enabled: bool,
    /// Idle seconds before stopping. None keeps the stored one, else 600.
    pub idle_timeout_secs: Option<i64>,
    /// Requests held while waking before a 503. None keeps, else 20.
    pub max_waiting: Option<i32>,
    /// Seconds a held request waits for the wake. None keeps, else 30.
    pub wake_timeout_secs: Option<i64>,
    /// Port the origin listens on (the proxy dials it).
    pub origin_port: i32,
    /// Whether this application also gets the edge cache.
    pub edge_cache_enabled: Option<bool>,
    /// Edge cache byte cap per application. None keeps, else 10 MiB.
    pub cache_max_bytes: Option<i64>,
}

/// PUT /applications/{id}/scale-to-zero: store the activator settings.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    put,
    path = "/applications/{id}/scale-to-zero",
    operation_id = "mesh_put_scale_to_zero",
    tag = "mesh",
    params(("id" = String, Path)),
    request_body = PutScaleRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn put_scale(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PutScaleRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let app = find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    if !(1..=65535).contains(&body.origin_port) {
        return Err(refused(
            "origin_port",
            format!("origin_port must be a port from 1 to 65535: {}", body.origin_port),
        ));
    }
    let kept = scale_row(&state, &app.application_id).await?;
    let idle = body
        .idle_timeout_secs
        .or_else(|| kept.as_ref().map(|r| r.idle_timeout_secs))
        .unwrap_or(600);
    let waiting = body.max_waiting.or_else(|| kept.as_ref().map(|r| r.max_waiting)).unwrap_or(20);
    let wake =
        body.wake_timeout_secs.or_else(|| kept.as_ref().map(|r| r.wake_timeout_secs)).unwrap_or(30);
    let cache_bytes = body
        .cache_max_bytes
        .or_else(|| kept.as_ref().map(|r| r.cache_max_bytes))
        .unwrap_or(10 * 1024 * 1024);
    if idle < 1 || !(1..=1000).contains(&waiting) || wake < 1 || cache_bytes < 0 {
        return Err(refused(
            "scale_to_zero",
            "idle_timeout_secs and wake_timeout_secs must be positive, max_waiting from 1 to 1000"
                .to_owned(),
        ));
    }
    let edge = body
        .edge_cache_enabled
        .unwrap_or_else(|| kept.as_ref().is_some_and(|r| r.edge_cache_enabled));
    let saved = match kept {
        Some(row) => {
            let mut active: app_scale_config::ActiveModel = row.into();
            active.enabled = Set(body.enabled);
            active.idle_timeout_secs = Set(idle);
            active.max_waiting = Set(waiting);
            active.wake_timeout_secs = Set(wake);
            active.origin_port = Set(body.origin_port);
            active.edge_cache_enabled = Set(edge);
            active.cache_max_bytes = Set(cache_bytes);
            active.updated_at = Set(now());
            active.update(&state.db).await?
        }
        None => {
            app_scale_config::ActiveModel {
                id: Set(generate_id()),
                application_id: Set(app.application_id.clone()),
                enabled: Set(body.enabled),
                idle_timeout_secs: Set(idle),
                max_waiting: Set(waiting),
                wake_timeout_secs: Set(wake),
                origin_port: Set(body.origin_port),
                edge_cache_enabled: Set(edge),
                cache_max_bytes: Set(cache_bytes),
                created_at: Set(now()),
                updated_at: Set(now()),
            }
            .insert(&state.db)
            .await?
        }
    };
    if !body.enabled {
        ActivatorRegistry::shared().mark_asleep(&app.application_id);
    }
    Ok(Json(serde_json::json!({
        "application_id": saved.application_id,
        "enabled": saved.enabled,
        "idle_timeout_secs": saved.idle_timeout_secs,
        "max_waiting": saved.max_waiting,
        "wake_timeout_secs": saved.wake_timeout_secs,
        "origin_port": saved.origin_port,
        "edge_cache_enabled": saved.edge_cache_enabled,
        "cache_max_bytes": saved.cache_max_bytes,
    })))
}

/// The origin address (host, port) the activator proxy dials for an app.
async fn origin_of(
    state: &AppState,
    app: &application::Model,
    config: &app_scale_config::Model,
) -> Result<String, ApiError> {
    let port = config.origin_port;
    match app.server_id.as_deref() {
        None => {
            // Local app: dial the running task container itself (a Swarm
            // service publishes no host port; its task IP on the shared
            // network is what answers). Falls back to loopback where no
            // container is running right now.
            if let Ok(ctx) = state.resolve_server(None).await {
                let swarm_name = oxploy_infra::docker::swarm_service_name(&app.app_name);
                let mut found_ip: Option<String> = None;
                for candidate in [app.app_name.as_str(), swarm_name.as_str()] {
                    if found_ip.is_some() {
                        break;
                    }
                    if let Ok(Some(id)) =
                        ctx.docker().find_running_container_by_name(candidate).await
                        && let Ok(info) = ctx.docker().inspect_container(&id).await
                    {
                        found_ip = info
                            .network_settings
                            .as_ref()
                            .and_then(|ns| ns.networks.as_ref())
                            .and_then(|nets| {
                                nets.values()
                                    .find_map(|n| n.ip_address.clone().filter(|s| !s.is_empty()))
                            });
                    }
                }
                ctx.close().await;
                if let Some(ip) = found_ip {
                    return Ok(format!("{ip}:{port}"));
                }
            }
            Ok(format!("127.0.0.1:{port}"))
        }
        Some(server_id) => {
            let server_row: server::Model = find_server_by_id(&state.db, server_id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("server {server_id} not found")))?;
            let host = server_row.mesh_ip.clone().unwrap_or(server_row.ip_address);
            Ok(format!("{host}:{port}"))
        }
    }
}

/// Wake the application of one sleeping service: scale its Swarm service
/// back, or start its standalone container.
async fn wake_app(state: &AppState, app: &application::Model) -> Result<(), ApiError> {
    let ctx = state.resolve_server(app.server_id.as_deref()).await?;
    let outcome = async {
        let service_name = oxploy_infra::docker::swarm_service_name(&app.app_name);
        if ctx.docker().inspect_service(&service_name).await.is_ok() {
            let replicas = u64::try_from(app.replicas.max(1)).unwrap_or(1);
            return ctx
                .docker()
                .scale_service(&service_name, replicas)
                .await
                .map_err(ApiError::from);
        }
        let script = format!(
            "docker start {} >/dev/null 2>&1 || docker start {} >/dev/null 2>&1 || true",
            shell_quote(&app.app_name),
            shell_quote(&format!("oxploy-{}", app.app_name))
        );
        let out = ctx.executor().exec(&script).await?;
        let _ = out;
        Ok(())
    }
    .await;
    ctx.close().await;
    outcome
}

/// Stop one application (the idle tick and manual sleep share this).
async fn stop_app(state: &AppState, app: &application::Model) -> Result<(), ApiError> {
    let ctx = state.resolve_server(app.server_id.as_deref()).await?;
    let outcome = async {
        let service_name = oxploy_infra::docker::swarm_service_name(&app.app_name);
        if ctx.docker().inspect_service(&service_name).await.is_ok() {
            return ctx.docker().scale_service(&service_name, 0).await.map_err(ApiError::from);
        }
        let script = format!(
            "docker ps -q --filter name={} | xargs -r docker stop",
            shell_quote(&app.app_name)
        );
        let out = ctx.executor().exec(&script).await?;
        if out.exit_code != 0 {
            return Err(ApiError::Upstream(format!(
                "the application could not be stopped (exit {}): {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(())
    }
    .await;
    ctx.close().await;
    outcome
}

/// POST /applications/{id}/scale-to-zero/tick: stop the application if idle.
///
/// One tick of the activator; the panel scheduler runs this for every
/// enabled config on its interval.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/applications/{id}/scale-to-zero/tick",
    operation_id = "mesh_scale_tick",
    tag = "mesh",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn scale_tick(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let app = find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    let Some(row) = scale_row(&state, &app.application_id).await? else {
        return Ok(Json(
            serde_json::json!({ "stopped": false, "reason": "no scale-to-zero config for this application" }),
        ));
    };
    if !row.enabled {
        return Ok(Json(
            serde_json::json!({ "stopped": false, "reason": "scale-to-zero is disabled for this application" }),
        ));
    }
    let registry = ActivatorRegistry::shared();
    if !registry.idle_due(&app.application_id, &config_of(&row), now()) {
        return Ok(Json(
            serde_json::json!({ "stopped": false, "reason": "still inside its idle timeout, or never served a request through the activator" }),
        ));
    }
    stop_app(&state, &app).await?;
    registry.mark_asleep(&app.application_id);
    Ok(Json(serde_json::json!({ "stopped": true, "application_id": app.application_id })))
}

/// POST /applications/{id}/wake: start the application now.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/applications/{id}/wake",
    operation_id = "mesh_wake_application",
    tag = "mesh",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn wake(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let app = find_application_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
    wake_app(&state, &app).await?;
    ActivatorRegistry::shared().mark_awake(&app.application_id, now());
    Ok(Json(serde_json::json!({ "awake": true, "application_id": app.application_id })))
}

fn problem_json(status: StatusCode, detail: &str, extra: serde_json::Value) -> Response {
    let mut body = serde_json::json!({
        "type": "about:blank",
        "title": detail,
        "status": status.as_u16(),
        "detail": detail,
    });
    if let Some(object) = extra.as_object() {
        for (key, value) in object {
            body[key] = value.clone();
        }
    }
    (status, axum::Json(body)).into_response()
}

/// Poll the origin until it answers anything, or the wake timeout passes.
async fn await_origin(origin: &str, timeout: Duration) -> bool {
    let client = reqwest::Client::new();
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let url = format!("http://{origin}/");
        if client.get(&url).timeout(Duration::from_secs(2)).send().await.is_ok() {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
}

async fn proxy_inner(
    state: &AppState,
    application_id: &str,
    method: Method,
    path_and_query: &str,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<Response, ApiError> {
    let app = find_application_by_id(&state.db, application_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {application_id} not found")))?;
    let row = scale_row(state, &app.application_id).await?.ok_or_else(|| {
        ApiError::Conflict(
            "scale-to-zero and the edge proxy are not configured for this application".to_owned(),
        )
    })?;
    if !row.enabled && !row.edge_cache_enabled {
        return Err(ApiError::Conflict(
            "scale-to-zero is disabled for this application".to_owned(),
        ));
    }
    let config = config_of(&row);
    let registry = ActivatorRegistry::shared();
    let mut origin = origin_of(state, &app, &row).await?;

    // Wake path: hold this request while the service wakes; a flood gets a
    // retryable 503 instead of a hang (the acceptance line of P21.S06).
    if row.enabled && !registry.is_awake(&app.application_id) {
        match registry.admit(&app.application_id, &config) {
            oxploy_domain::mesh::ActivatorAdmission::Overloaded => {
                let mut response = problem_json(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "too many requests are waiting for this application to wake; retry shortly",
                    serde_json::json!({ "retryable": true }),
                );
                response.headers_mut().insert("retry-after", HeaderValue::from_static("5"));
                return Ok(response);
            }
            oxploy_domain::mesh::ActivatorAdmission::ProxyNow => {}
            oxploy_domain::mesh::ActivatorAdmission::Hold => {
                let timeout = Duration::from_secs(
                    u64::try_from(config.wake_timeout_secs.max(1)).unwrap_or(30),
                );
                // The first waiting request wakes the service itself; the
                // rest wait for its mark_awake. No detached task: a wake
                // lost to a panel restart must not strand the claim, and
                // try_begin_wake is cleared by mark_awake/end_wake.
                let woke = if registry.try_begin_wake(&app.application_id) {
                    let started = wake_app(state, &app).await.is_ok();
                    // The woken task may sit at a new address: resolve again
                    // before polling and proxying.
                    if let Ok(fresh) = origin_of(state, &app, &row).await {
                        origin = fresh;
                    }
                    let woke = started && await_origin(&origin, timeout).await;
                    if woke {
                        registry.mark_awake(&app.application_id, now());
                    } else {
                        registry.end_wake(&app.application_id);
                    }
                    woke
                } else {
                    registry.wait_for_wake(&app.application_id, timeout).await
                };
                registry.release_wait(&app.application_id);
                if !woke && !registry.is_awake(&app.application_id) {
                    let mut response = problem_json(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "this application did not wake in time; retry shortly",
                        serde_json::json!({ "retryable": true }),
                    );
                    response.headers_mut().insert("retry-after", HeaderValue::from_static("5"));
                    return Ok(response);
                }
            }
        }
    }

    let cache_key = path_and_query.to_owned();
    if row.edge_cache_enabled
        && method == Method::GET
        && let Some(entry) = registry.cache_get(&app.application_id, &cache_key, now())
    {
        return Ok(cached_response(&entry, "hit"));
    }

    let url = format!("http://{origin}{path_and_query}");
    let mut request = reqwest::Client::new().request(method.clone(), &url);
    for (name, value) in headers.iter() {
        let lower = name.as_str().to_ascii_lowercase();
        if lower == "host" || lower == "content-length" || lower == "connection" {
            continue;
        }
        request = request.header(name.as_str(), value.as_bytes());
    }
    let sent = request.body(body.to_vec()).send().await;
    let cache_max = usize::try_from(row.cache_max_bytes.max(0)).unwrap_or(0);
    match sent {
        Ok(upstream) => {
            let status = upstream.status();
            let cache_control = upstream
                .headers()
                .get(reqwest::header::CACHE_CONTROL)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let content_type = upstream
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let bytes = upstream.bytes().await.unwrap_or_default();
            if row.edge_cache_enabled
                && is_cacheable(
                    method.as_str(),
                    status.as_u16(),
                    cache_control.as_deref(),
                    path_and_query,
                )
            {
                registry.cache_put(
                    &app.application_id,
                    &cache_key,
                    CacheEntry {
                        status: status.as_u16(),
                        content_type: content_type.clone(),
                        body: bytes.to_vec(),
                        stored_at: now(),
                        ttl_secs: cache_ttl_secs(cache_control.as_deref()),
                    },
                    cache_max,
                );
            }
            registry.note_request(&app.application_id, now());
            let mut response = Response::new(axum::body::Body::from(bytes));
            *response.status_mut() =
                StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
            if let Some(content_type) = content_type.as_deref()
                && let Ok(value) = HeaderValue::from_str(content_type)
            {
                response.headers_mut().insert("content-type", value);
            }
            Ok(response)
        }
        Err(error) => {
            if row.edge_cache_enabled
                && let Some(entry) = registry.cache_get_stale(&app.application_id, &cache_key)
            {
                return Ok(cached_response(&entry, "stale-on-error"));
            }
            Err(ApiError::Upstream(format!("the origin {origin} could not be reached: {error}")))
        }
    }
}

fn cached_response(entry: &CacheEntry, edge: &str) -> Response {
    let mut response = Response::new(axum::body::Body::from(entry.body.clone()));
    *response.status_mut() = StatusCode::from_u16(entry.status).unwrap_or(StatusCode::OK);
    if let Some(content_type) = entry.content_type.as_deref()
        && let Ok(value) = HeaderValue::from_str(content_type)
    {
        response.headers_mut().insert("content-type", value);
    }
    if let Ok(value) = HeaderValue::from_str(edge) {
        response.headers_mut().insert("x-oxploy-edge", value);
    }
    response
}

/// Any method on /activator/{id}: the activator proxy at the root path.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/activator/{id}",
    operation_id = "mesh_activator_proxy_root",
    tag = "mesh",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
)]
pub async fn proxy_root(
    State(state): State<AppState>,
    Path(id): Path<String>,
    request: axum::extract::Request,
) -> Result<Response, ApiError> {
    let method = request.method().clone();
    let headers = request.headers().clone();
    let body = Bytes::from_request(request, &state).await.unwrap_or_default();
    Box::pin(proxy_inner(&state, &id, method, "/", &headers, body)).await
}

/// Any method on /activator/{id}/{*path}: the activator proxy.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/activator/{id}/{path}",
    operation_id = "mesh_activator_proxy",
    tag = "mesh",
    params(("id" = String, Path), ("path" = String, Path)),
    responses((status = OK, body = Object)),
)]
pub async fn proxy_path(
    State(state): State<AppState>,
    Path((id, path)): Path<(String, String)>,
    request: axum::extract::Request,
) -> Result<Response, ApiError> {
    let method = request.method().clone();
    let headers = request.headers().clone();
    let query = request.uri().query().map(str::to_owned);
    let body = Bytes::from_request(request, &state).await.unwrap_or_default();
    let path_and_query = query.map_or_else(|| format!("/{path}"), |q| format!("/{path}?{q}"));
    Box::pin(proxy_inner(&state, &id, method, &path_and_query, &headers, body)).await
}
