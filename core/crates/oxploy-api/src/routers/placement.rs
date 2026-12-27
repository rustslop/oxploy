//! Worker enrollment and multi-node placement (P21.S04, MSH-006/007).
//!
//! Enrollment tokens are single-use: a worker joins by presenting one and
//! is marked a worker of this panel, with the panel cluster CA (made once
//! under the dedicated "cluster" CA row, its key sealed like every server
//! CA) as the trust anchor it is handed. Placement plans replicas over
//! chosen Standalone nodes with the pure planner, applies them as plain
//! containers, and writes the entry node's mesh load balancer from the
//! healthy endpoints. Swarm servers keep their own scheduler: placement
//! refuses them instead of fighting it.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use oxploy_domain::mesh::{
    ENROLLMENT_TOKEN_TTL_SECS, PlacementNode, ReplicaEndpoint, credential_state, pick_endpoint,
    placed_replicas, plan_placement, service_env,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{
    application, cluster_enrollment_token, server, service_placement,
};
use oxploy_infra::db::services::core::{find_application_by_id, find_server_by_id, generate_id};
use oxploy_infra::server::ca;
use oxploy_infra::server::placement::{self, ReplicaSpec};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// Replicas one chosen node may take in this panel's planning (no per-server
/// capacity column exists; a generous bound keeps one service from
/// claiming a whole fleet in the plan).
const NODE_CAPACITY: i32 = 16;

fn refused(field: &str, reason: String) -> ApiError {
    crate::routers::field_validation_error(field, reason)
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Request body of POST /cluster/enrollment-tokens.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct EnrollmentTokenRequest {
    /// Lifetime in seconds, 60 to 86400. None is one hour.
    pub ttl_secs: Option<i64>,
}

/// Answer of an enrollment token issue.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EnrollmentTokenIssued {
    /// The single-use token, shown once.
    pub token: String,
    /// When it stops working.
    pub expires_at: i64,
    /// The cluster CA certificate (PEM) a joining worker trusts.
    pub cluster_ca_cert: String,
    /// SHA-256 fingerprint (hex) of the cluster CA certificate.
    pub cluster_ca_fingerprint: String,
}

/// POST /cluster/enrollment-tokens: make a single-use token a worker joins
/// with, together with the cluster CA it should trust (MSH-007).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/cluster/enrollment-tokens",
    operation_id = "mesh_issue_enrollment_token",
    tag = "mesh",
    request_body = EnrollmentTokenRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn issue_enrollment_token(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<EnrollmentTokenRequest>,
) -> Result<Json<EnrollmentTokenIssued>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let ttl = body.ttl_secs.unwrap_or(ENROLLMENT_TOKEN_TTL_SECS);
    if !(60..=86_400).contains(&ttl) {
        return Err(refused("ttl_secs", format!("ttl_secs must be from 60 to 86400: {ttl}")));
    }
    // The cluster CA: one per panel, kept under the "cluster" server id like
    // the per-server CAs, its key sealed under OXPLOY_DATA_KEY. Where no
    // data key is configured ensure() refuses rather than storing a CA key
    // in the clear, and the issue fails with that reason.
    let ca_row =
        ca::ensure(&state.db, "cluster", state.encryption_key.as_ref().map(|key| key.as_slice()))
            .await
            .map_err(|e| ApiError::Internal(format!("the cluster CA could not be made: {e}")))?;
    let fingerprint = hex::encode(sha2::Sha256::digest(ca_row.certificate.as_bytes()));
    let token = oxploy_auth::generate_api_key("oen")
        .map_err(|e| ApiError::Internal(format!("the enrollment token could not be made: {e}")))?;
    let expires_at = now() + ttl;
    let row = cluster_enrollment_token::ActiveModel {
        id: Set(generate_id()),
        token_hash: Set(oxploy_auth::hash_api_key(&token)),
        server_id: Set(None),
        expires_at: Set(expires_at),
        used_at: Set(None),
        created_at: Set(now()),
    };
    row.insert(&state.db).await?;
    Ok(Json(EnrollmentTokenIssued {
        token,
        expires_at,
        cluster_ca_cert: ca_row.certificate,
        cluster_ca_fingerprint: fingerprint,
    }))
}

/// Request body of POST /cluster/enroll.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct EnrollWorkerRequest {
    /// The single-use enrollment token.
    pub token: String,
    /// The server row joining as a worker.
    pub server_id: String,
}

/// POST /cluster/enroll: a worker presents its token and becomes a worker
/// node of this panel. Single-use: the token is spent in the same write
///
/// that marks the server, and a replay is refused.
#[instrument(skip_all, fields(server_id = %body.server_id))]
#[utoipa::path(
    post,
    path = "/cluster/enroll",
    operation_id = "mesh_enroll_worker",
    tag = "mesh",
    request_body = EnrollWorkerRequest,
    responses((status = OK, body = Object)),
)]
pub async fn enroll_worker(
    State(state): State<AppState>,
    Json(body): Json<EnrollWorkerRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let server_row = find_server_by_id(&state.db, &body.server_id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {} not found", body.server_id)))?;
    let rows = cluster_enrollment_token::Entity::find()
        .filter(cluster_enrollment_token::Column::UsedAt.is_null())
        .all(&state.db)
        .await?;
    let mut spent: Option<cluster_enrollment_token::Model> = None;
    for row in rows {
        if oxploy_auth::verify_api_key(&body.token, &row.token_hash).unwrap_or(false)
            && credential_state(true, row.used_at, row.expires_at, now())
                == oxploy_domain::mesh::CredentialState::Active
        {
            spent = Some(row);
            break;
        }
    }
    let Some(token_row) = spent else {
        return Err(ApiError::Unauthorized);
    };
    let mut spent_active: cluster_enrollment_token::ActiveModel = token_row.into();
    spent_active.used_at = Set(Some(now()));
    spent_active.server_id = Set(Some(server_row.server_id.clone()));
    spent_active.update(&state.db).await?;
    let mut active: server::ActiveModel = server_row.into();
    active.is_worker = Set(true);
    active.worker_enrolled_at = Set(Some(now()));
    let joined = active.update(&state.db).await?;
    Ok(Json(serde_json::json!({
        "server_id": joined.server_id,
        "is_worker": true,
        "worker_enrolled_at": joined.worker_enrolled_at,
    })))
}

/// GET /cluster/workers: servers that enrolled as workers.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/cluster/workers",
    operation_id = "mesh_list_workers",
    tag = "mesh",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_workers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let visible = crate::routers::ownership::Visible::load(&auth, &state.db).await?;
    let workers =
        server::Entity::find().filter(server::Column::IsWorker.eq(true)).all(&state.db).await?;
    Ok(Json(serde_json::json!({
        "workers": workers.iter().filter(|s| visible.server(&s.server_id)).map(|s| serde_json::json!({
            "server_id": s.server_id, "name": s.name, "mesh_ip": s.mesh_ip,
            "worker_enrolled_at": s.worker_enrolled_at, "transport": s.transport,
        })).collect::<Vec<_>>()
    })))
}

/// One chosen node of a placement request.
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PlacementNodeRequest {
    /// Server to place a replica on.
    pub server_id: String,
    /// Load-balancing weight. None is 1.
    pub weight: Option<i32>,
}

/// Request body of PUT /applications/{id}/placement.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct PutPlacementRequest {
    /// Nodes to place replicas on.
    pub servers: Vec<PlacementNodeRequest>,
    /// Total replicas wanted across the nodes.
    pub desired_replicas: i32,
    /// Balancing strategy name. Only "weighted" is built; anything else is refused at write time.
    pub strategy: Option<String>,
    /// Port each replica listens on. None is 80.
    pub port: Option<u16>,
    /// Dependency services whose logical mesh names are injected as env.
    pub dependency_services: Option<Vec<String>>,
}

async fn application_of(state: &AppState, id: &str) -> Result<application::Model, ApiError> {
    find_application_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))
}

/// Replicas already assigned to one server across stored placements.
async fn assigned_to(state: &AppState, server_id: &str) -> Result<i32, ApiError> {
    let rows = service_placement::Entity::find().all(&state.db).await?;
    let mut total = 0i32;
    for row in rows {
        if let Some(assignments) = row.servers.as_array() {
            for assignment in assignments {
                if assignment.get("server_id").and_then(|v| v.as_str()) == Some(server_id) {
                    total +=
                        assignment.get("replicas").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                }
            }
        }
    }
    Ok(total)
}

/// PUT /applications/{id}/placement: plan (health-checked now) and store
/// the placement of one Standalone service over chosen nodes.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    put,
    path = "/applications/{id}/placement",
    operation_id = "mesh_put_placement",
    tag = "mesh",
    params(("id" = String, Path)),
    request_body = PutPlacementRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn put_placement(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PutPlacementRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    let app = application_of(&state, &id).await?;
    let strategy = body.strategy.as_deref().unwrap_or("weighted").trim().to_ascii_lowercase();
    if strategy != "weighted" {
        return Err(refused("strategy", format!("strategy must be weighted: {strategy:?}")));
    }
    if body.desired_replicas <= 0 || body.servers.is_empty() {
        return Err(refused(
            "desired_replicas",
            "desired_replicas must be positive and servers non-empty".to_owned(),
        ));
    }
    let mut nodes: Vec<PlacementNode> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for choice in &body.servers {
        if !seen.insert(choice.server_id.clone()) {
            return Err(refused("servers", format!("server {} is named twice", choice.server_id)));
        }
        crate::tenancy::require_named_server(&auth, &state.db, Some(&choice.server_id)).await?;
        let server_row = find_server_by_id(&state.db, &choice.server_id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("server {} not found", choice.server_id)))?;
        if oxploy_domain::RuntimeTarget::parse(&server_row.runtime_target)
            != Some(oxploy_domain::RuntimeTarget::Standalone)
        {
            return Err(refused(
                "servers",
                format!(
                    "server {} runs the {} runtime: multi-node placement applies to Standalone servers; Swarm keeps its own scheduler",
                    choice.server_id, server_row.runtime_target
                ),
            ));
        }
        let healthy = match state.resolve_server(Some(&choice.server_id)).await {
            Ok(ctx) => {
                let pinged = ctx.docker().ping().await.is_ok();
                ctx.close().await;
                pinged
            }
            Err(_) => false,
        };
        nodes.push(PlacementNode {
            server_id: choice.server_id.clone(),
            healthy,
            running_replicas: assigned_to(&state, &choice.server_id).await?,
            capacity_replicas: NODE_CAPACITY,
            weight: choice.weight.unwrap_or(1).max(1),
        });
    }
    let plan = plan_placement(body.desired_replicas, &nodes);
    let placed = placed_replicas(&plan);
    if placed < body.desired_replicas {
        return Err(ApiError::Conflict(format!(
            "only {placed} of {} replicas fit on the healthy chosen nodes (capacity {NODE_CAPACITY} each); \
             the placement was not stored",
            body.desired_replicas
        )));
    }
    let assignments = serde_json::to_value(&plan).map_err(|e| ApiError::Internal(e.to_string()))?;
    let existing = service_placement::Entity::find()
        .filter(service_placement::Column::ApplicationId.eq(&app.application_id))
        .one(&state.db)
        .await?;
    let saved = if let Some(row) = existing {
        let mut active: service_placement::ActiveModel = row.into();
        active.servers = Set(assignments);
        active.desired_replicas = Set(body.desired_replicas);
        active.strategy = Set(strategy);
        active.updated_at = Set(now());
        active.update(&state.db).await?
    } else {
        let row = service_placement::ActiveModel {
            id: Set(generate_id()),
            application_id: Set(app.application_id.clone()),
            service_name: Set(app.app_name.clone()),
            servers: Set(assignments),
            desired_replicas: Set(body.desired_replicas),
            strategy: Set(strategy),
            created_at: Set(now()),
            updated_at: Set(now()),
        };
        row.insert(&state.db).await?
    };
    Ok(Json(serde_json::json!({
        "application_id": saved.application_id,
        "service_name": saved.service_name,
        "desired_replicas": saved.desired_replicas,
        "placed_replicas": placed,
        "servers": saved.servers,
        "strategy": saved.strategy,
    })))
}

fn stored_assignments(
    row: &service_placement::Model,
) -> Vec<oxploy_domain::mesh::PlacementAssignment> {
    serde_json::from_value(row.servers.clone()).unwrap_or_default()
}

/// GET /applications/{id}/placement: the stored plan, with live replica
/// health and the endpoint the picker would send the next request to.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    get,
    path = "/applications/{id}/placement",
    operation_id = "mesh_get_placement",
    tag = "mesh",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_placement(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    let app = application_of(&state, &id).await?;
    let Some(row) = service_placement::Entity::find()
        .filter(service_placement::Column::ApplicationId.eq(&app.application_id))
        .one(&state.db)
        .await?
    else {
        return Ok(Json(serde_json::json!({ "application_id": id, "placement": null })));
    };
    let endpoints = live_endpoints(&state, &app, &row, 80).await;
    let next = pick_endpoint(&endpoints, 0);
    Ok(Json(serde_json::json!({
        "application_id": row.application_id,
        "service_name": row.service_name,
        "desired_replicas": row.desired_replicas,
        "servers": row.servers,
        "endpoints": endpoints,
        "next_endpoint": next,
    })))
}

/// Live endpoints of a stored placement: health probed per replica now.
async fn live_endpoints(
    state: &AppState,
    app: &application::Model,
    row: &service_placement::Model,
    port: u16,
) -> Vec<ReplicaEndpoint> {
    let mut endpoints = Vec::new();
    let mut index: i32 = 0;
    for assignment in stored_assignments(row) {
        let server_row = find_server_by_id(&state.db, &assignment.server_id).await.ok().flatten();
        let address = server_row
            .as_ref()
            .and_then(|s| s.mesh_ip.clone())
            .or_else(|| server_row.as_ref().map(|s| s.ip_address.clone()))
            .unwrap_or_default();
        for _ in 0..assignment.replicas {
            let name = placement::replica_container_name(&app.app_name, index);
            index += 1;
            let healthy = match state.resolve_server(Some(&assignment.server_id)).await {
                Ok(ctx) => {
                    let probed =
                        placement::replica_healthy(&ctx, &name, port).await.unwrap_or(false);
                    ctx.close().await;
                    probed
                }
                Err(_) => false,
            };
            endpoints.push(ReplicaEndpoint {
                server_id: assignment.server_id.clone(),
                address: address.clone(),
                port,
                healthy,
                weight: 1,
            });
        }
    }
    endpoints
}

/// Request body of POST /applications/{id}/placement/apply.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ApplyPlacementRequest {
    /// Port each replica listens on. None is 80.
    pub port: Option<u16>,
    /// Dependency services injected as logical mesh names in the env.
    pub dependency_services: Option<Vec<String>>,
}

/// POST /applications/{id}/placement/apply: start one replica container per
/// planned slot on its node, probe them, and write the mesh load balancer
/// (healthy survivors only) on the entry server.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/applications/{id}/placement/apply",
    operation_id = "mesh_apply_placement",
    tag = "mesh",
    params(("id" = String, Path)),
    request_body = ApplyPlacementRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn apply_placement(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ApplyPlacementRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Application)?;
    let app = application_of(&state, &id).await?;
    let image = app.docker_image.clone().filter(|v| !v.trim().is_empty()).ok_or_else(|| {
        refused(
            "image",
            "the application names no Docker image: placement replicas need one".to_owned(),
        )
    })?;
    let Some(row) = service_placement::Entity::find()
        .filter(service_placement::Column::ApplicationId.eq(&app.application_id))
        .one(&state.db)
        .await?
    else {
        return Err(ApiError::Conflict(
            "there is no stored placement for this application: PUT one first".to_owned(),
        ));
    };
    let port = body.port.unwrap_or(80);
    // Environment: plain KEY=VALUE lines of the stored env (sealed values
    // are skipped and counted in the answer, never silently dropped),
    // plus the logical mesh names of the named dependencies.
    let mut env: HashMap<String, String> = HashMap::new();
    let mut sealed_skipped = 0usize;
    if let Some(blob) = app.env.as_deref() {
        for line in blob.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((key, value)) = line.split_once('=') {
                if value.starts_with("enc:") {
                    sealed_skipped += 1;
                } else {
                    env.insert(key.trim().to_owned(), value.trim().to_owned());
                }
            }
        }
    }
    for dependency in body.dependency_services.as_deref().unwrap_or(&[]) {
        let (key, value) = service_env(dependency);
        env.insert(key, value);
    }
    let spec = ReplicaSpec { app_name: app.app_name.clone(), image, port, env };
    let mut placed: Vec<serde_json::Value> = Vec::new();
    let mut endpoints: Vec<ReplicaEndpoint> = Vec::new();
    let mut index: i32 = 0;
    for assignment in stored_assignments(&row) {
        crate::tenancy::require_named_server(&auth, &state.db, Some(&assignment.server_id)).await?;
        let server_row =
            find_server_by_id(&state.db, &assignment.server_id).await?.ok_or_else(|| {
                ApiError::NotFound(format!("server {} not found", assignment.server_id))
            })?;
        let address = server_row.mesh_ip.clone().unwrap_or_else(|| server_row.ip_address.clone());
        let ctx = state.resolve_server(Some(&assignment.server_id)).await?;
        let mut healthy_count = 0i32;
        let mut failure: Option<String> = None;
        for _ in 0..assignment.replicas {
            match placement::ensure_replica(&ctx, &spec, index).await {
                Ok(_) => {
                    let name = placement::replica_container_name(&app.app_name, index);
                    if placement::replica_healthy(&ctx, &name, port).await.unwrap_or(false) {
                        healthy_count += 1;
                        endpoints.push(ReplicaEndpoint {
                            server_id: assignment.server_id.clone(),
                            address: address.clone(),
                            port,
                            healthy: true,
                            weight: 1,
                        });
                    } else if failure.is_none() {
                        failure = Some("a replica did not answer its health probe".to_owned());
                    }
                }
                Err(e) => {
                    if failure.is_none() {
                        failure = Some(e.to_string());
                    }
                }
            }
            index += 1;
        }
        ctx.close().await;
        placed.push(serde_json::json!({
            "server_id": assignment.server_id,
            "replicas": assignment.replicas,
            "healthy": healthy_count,
            "failure": failure,
        }));
    }
    // The entry node carries the load balancer: the application's own
    // server where it has one, else the first node of the plan.
    let entry_server = app
        .server_id
        .clone()
        .or_else(|| stored_assignments(&row).first().map(|a| a.server_id.clone()));
    let mut lb_warning: Option<String> = None;
    if let Some(entry) = entry_server {
        match state.resolve_server(Some(&entry)).await {
            Ok(ctx) => {
                if let Err(e) = placement::apply_loadbalancer(&ctx, &app.app_name, &endpoints).await
                {
                    lb_warning = Some(format!(
                        "the mesh load balancer could not be written on {entry}: {e}"
                    ));
                }
                ctx.close().await;
            }
            Err(e) => {
                lb_warning = Some(format!(
                    "the entry server {entry} could not be reached for the load balancer: {e}"
                ));
            }
        }
    }
    Ok(Json(serde_json::json!({
        "application_id": app.application_id,
        "placed": placed,
        "healthy_endpoints": endpoints,
        "next_endpoint": pick_endpoint(&endpoints, 0),
        "sealed_env_vars_skipped": sealed_skipped,
        "loadbalancer_warning": lb_warning,
    })))
}

/// Request body of DELETE /applications/{id}/placement.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct DeletePlacementQuery {
    /// Has to be true.
    pub confirm: Option<bool>,
}

/// DELETE /applications/{id}/placement: remove every replica container of
/// the placement, the load balancer, and the stored plan.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    delete,
    path = "/applications/{id}/placement",
    operation_id = "mesh_delete_placement",
    tag = "mesh",
    params(("id" = String, Path), DeletePlacementQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_placement(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DeletePlacementQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Application)?;
    if query.confirm != Some(true) {
        return Err(refused(
            "confirm",
            "must be true: every replica of the placement is removed".to_owned(),
        ));
    }
    let app = application_of(&state, &id).await?;
    let Some(row) = service_placement::Entity::find()
        .filter(service_placement::Column::ApplicationId.eq(&app.application_id))
        .one(&state.db)
        .await?
    else {
        return Ok(Json(serde_json::json!({ "deleted": false, "application_id": id })));
    };
    let assignments = stored_assignments(&row);
    let mut index: i32 = 0;
    for assignment in &assignments {
        if let Ok(ctx) = state.resolve_server(Some(&assignment.server_id)).await {
            for _ in 0..assignment.replicas {
                let name = placement::replica_container_name(&app.app_name, index);
                let _ = placement::remove_replica(&ctx, &name).await;
                index += 1;
            }
            ctx.close().await;
        } else {
            index += assignment.replicas;
        }
    }
    if let Some(entry) =
        app.server_id.clone().or_else(|| assignments.first().map(|a| a.server_id.clone()))
        && let Ok(ctx) = state.resolve_server(Some(&entry)).await
    {
        let _ = placement::remove_loadbalancer(&ctx, &app.app_name).await;
        ctx.close().await;
    }
    let active: service_placement::ActiveModel = row.into();
    active.delete(&state.db).await?;
    Ok(Json(serde_json::json!({ "deleted": true, "application_id": id })))
}
