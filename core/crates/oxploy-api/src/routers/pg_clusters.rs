//! Postgres clusters and failover endpoints (P21.S07, MSH-014, Experimental).
//!
//! A cluster registers one primary Postgres and its replica members across
//! nodes. Replication setup is an explicit, confirmed action per replica.
//! Failover is manual first: the plan (with its plain data-loss estimate)
//! is computed from live replay lag, the old primary is fenced read-only
//! when it answers, the target is promoted, and the old primary rejoins as
//! a replica -- or stays fenced, reported as such, where the rejoin fails.
//! A killed old primary that does not answer does not block promotion: it
//! is marked fenced, brought back read-only if its container can be
//! restarted, and rejoined. Automatic failover acts only behind its
//! setting, through the same plan.

use axum::Json;
use axum::extract::{Path, Query, State};
use oxploy_domain::mesh::{
    FailoverMode, PG_CLUSTER_EXPERIMENTAL_NOTE, PgMember, PgRole, automatic_failover_due,
    choose_failover_target, plan_failover,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::databases::Engine;
use oxploy_infra::db::entities::{database_cluster, database_cluster_member, postgres, server};
use oxploy_infra::db::services::core::{find_server_by_id, generate_id};
use oxploy_infra::server::pg_cluster;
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

/// Request body of POST /database-clusters.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateClusterRequest {
    /// Cluster name.
    pub name: String,
    /// The Postgres service id the cluster is anchored on.
    pub postgres_id: String,
    /// Database id of the primary member.
    pub primary_database_id: String,
    /// Database ids of the replica members.
    pub replica_database_ids: Vec<String>,
    /// manual or automatic. None is manual, the safe default.
    pub failover_mode: Option<String>,
    /// Whether automatic failover may act. Only with mode automatic.
    pub auto_failover_enabled: Option<bool>,
}

async fn postgres_of(state: &AppState, id: &str) -> Result<postgres::Model, ApiError> {
    postgres::Entity::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("postgres {id} not found")))
}

/// The replication password of one cluster, generated at setup and kept on
/// the cluster row? No: it is generated per setup call, used for both
/// sides, and not stored. Re-running setup rotates it on both sides together.
fn replication_password() -> Result<String, ApiError> {
    oxploy_auth::generate_api_key("pgrepl")
        .map_err(|e| ApiError::Internal(format!("the replication password could not be made: {e}")))
}

/// POST /database-clusters: register a cluster (Experimental). Registering
/// starts no replication; setup is the explicit next action.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/database-clusters",
    operation_id = "mesh_create_database_cluster",
    tag = "mesh",
    request_body = CreateClusterRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_cluster(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateClusterRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Database)?;
    own_postgres(&auth, &state, &body.postgres_id, Action::Create).await?;
    own_postgres(&auth, &state, &body.primary_database_id, Action::Create).await?;
    for replica_id in &body.replica_database_ids {
        own_postgres(&auth, &state, replica_id, Action::Create).await?;
    }
    let mode = body.failover_mode.as_deref().map_or(FailoverMode::Manual, FailoverMode::parse);
    let auto = body.auto_failover_enabled.unwrap_or(false) && mode == FailoverMode::Automatic;
    let primary = postgres_of(&state, &body.primary_database_id).await?;
    let cluster_id = generate_id();
    let cluster = database_cluster::ActiveModel {
        id: Set(cluster_id.clone()),
        name: Set(body.name.trim().to_owned()),
        postgres_id: Set(body.postgres_id.clone()),
        primary_database_id: Set(primary.postgres_id.clone()),
        failover_mode: Set(mode.as_str().to_owned()),
        auto_failover_enabled: Set(auto),
        status: Set("registered".to_owned()),
        created_at: Set(now()),
        updated_at: Set(now()),
    };
    cluster.insert(&state.db).await?;
    let mut member_specs: Vec<(postgres::Model, PgRole)> = vec![(primary, PgRole::Primary)];
    for replica_id in &body.replica_database_ids {
        let replica = postgres_of(&state, replica_id).await?;
        member_specs.push((replica, PgRole::Replica));
    }
    for (member, role) in &member_specs {
        let server_id = member.server_id.clone().unwrap_or_default();
        let row = database_cluster_member::ActiveModel {
            id: Set(generate_id()),
            cluster_id: Set(cluster_id.clone()),
            database_id: Set(member.postgres_id.clone()),
            server_id: Set(server_id),
            role: Set(role.as_str().to_owned()),
            reachable: Set(false),
            replay_lag_bytes: Set(0),
            created_at: Set(now()),
            updated_at: Set(now()),
        };
        row.insert(&state.db).await?;
    }
    Ok(Json(serde_json::json!({
        "id": cluster_id,
        "name": body.name,
        "failover_mode": mode.as_str(),
        "auto_failover_enabled": auto,
        "status": "registered",
        "experimental_note": PG_CLUSTER_EXPERIMENTAL_NOTE,
    })))
}

async fn cluster_of(state: &AppState, id: &str) -> Result<database_cluster::Model, ApiError> {
    database_cluster::Entity::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("database cluster {id} not found")))
}

async fn require_cluster(
    auth: &AuthUser,
    state: &AppState,
    cluster: &database_cluster::Model,
    action: Action,
) -> Result<(), ApiError> {
    let mut ids = vec![cluster.primary_database_id.clone(), cluster.postgres_id.clone()];
    ids.extend(members_of(state, &cluster.id).await?.into_iter().map(|row| row.database_id));
    let mut seen = false;
    for id in ids {
        if postgres::Entity::find_by_id(&id).one(&state.db).await?.is_some() {
            own_postgres(auth, state, &id, action).await.map_err(|error| match error {
                ApiError::NotFound(_) => {
                    ApiError::NotFound(format!("database cluster {} not found", cluster.id))
                }
                other => other,
            })?;
            seen = true;
        }
    }
    if !seen && !auth.is_platform_admin() {
        return Err(ApiError::NotFound(format!("database cluster {} not found", cluster.id)));
    }
    Ok(())
}

async fn own_postgres(
    auth: &AuthUser,
    state: &AppState,
    id: &str,
    action: Action,
) -> Result<(), ApiError> {
    super::ownership::database(auth, &state.db, Engine::Postgres, id, action).await.map(drop)
}

async fn members_of(
    state: &AppState,
    cluster_id: &str,
) -> Result<Vec<database_cluster_member::Model>, ApiError> {
    Ok(database_cluster_member::Entity::find()
        .filter(database_cluster_member::Column::ClusterId.eq(cluster_id))
        .all(&state.db)
        .await?)
}

/// Refresh one member from the live server: reachable, in-recovery role,
/// replay lag. Writes the row and returns the planner's view.
async fn refresh_member(
    state: &AppState,
    member: &database_cluster_member::Model,
) -> Result<PgMember, ApiError> {
    let stored_role = PgRole::parse(&member.role);
    let (reachable, role, lag) = match postgres_of(state, &member.database_id).await {
        Ok(pg_row) => {
            let server_id = pg_row.server_id.clone().unwrap_or_else(|| member.server_id.clone());
            match state.resolve_server(Some(&server_id)).await {
                Ok(ctx) => {
                    let running =
                        pg_cluster::reachable(&ctx, &pg_row.app_name).await.unwrap_or(false);
                    let (role, lag) = if running {
                        let recovery =
                            pg_cluster::in_recovery(&ctx, &pg_row.app_name).await.unwrap_or(None);
                        let lag = pg_cluster::replay_lag_bytes(&ctx, &pg_row.app_name)
                            .await
                            .unwrap_or(u64::MAX);
                        let role = match recovery {
                            Some(true) => PgRole::Replica,
                            Some(false) => PgRole::Primary,
                            None => PgRole::Unknown,
                        };
                        // A fenced row stays fenced until a rejoin proves otherwise.
                        let role =
                            if stored_role == PgRole::Fenced { PgRole::Fenced } else { role };
                        (role, lag)
                    } else {
                        (stored_role, u64::MAX)
                    };
                    ctx.close().await;
                    (running, role, lag)
                }
                Err(_) => (false, stored_role, u64::MAX),
            }
        }
        Err(_) => (false, stored_role, u64::MAX),
    };
    let mut active: database_cluster_member::ActiveModel = member.clone().into();
    active.reachable = Set(reachable);
    active.role = Set(role.as_str().to_owned());
    active.replay_lag_bytes = Set(i64::try_from(lag.min(i64::MAX as u64)).unwrap_or(i64::MAX));
    active.updated_at = Set(now());
    let _ = active.update(&state.db).await;
    Ok(PgMember {
        database_id: member.database_id.clone(),
        server_id: member.server_id.clone(),
        role,
        reachable,
        replay_lag_bytes: lag,
    })
}

/// GET /database-clusters/{id}: the cluster with live member state.
#[instrument(skip_all, fields(cluster_id = %id))]
#[utoipa::path(
    get,
    path = "/database-clusters/{id}",
    operation_id = "mesh_get_database_cluster",
    tag = "mesh",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_cluster(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Database)?;
    let cluster = cluster_of(&state, &id).await?;
    require_cluster(&auth, &state, &cluster, Action::Read).await?;
    let rows = members_of(&state, &id).await?;
    let mut members = Vec::new();
    for row in &rows {
        let live = refresh_member(&state, row).await?;
        members.push(serde_json::json!({
            "database_id": live.database_id,
            "server_id": live.server_id,
            "role": live.role.as_str(),
            "reachable": live.reachable,
            "replay_lag_bytes": live.replay_lag_bytes,
        }));
    }
    Ok(Json(serde_json::json!({
        "id": cluster.id,
        "name": cluster.name,
        "postgres_id": cluster.postgres_id,
        "primary_database_id": cluster.primary_database_id,
        "failover_mode": cluster.failover_mode,
        "auto_failover_enabled": cluster.auto_failover_enabled,
        "status": cluster.status,
        "members": members,
        "experimental_note": PG_CLUSTER_EXPERIMENTAL_NOTE,
    })))
}

/// Request body of POST /database-clusters/{id}/replication/setup.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SetupReplicationRequest {
    /// Replica member to build from the primary (its data is replaced).
    pub replica_database_id: String,
    /// Has to be true: the replica data directory is wiped and rebuilt.
    pub confirm: bool,
}

/// POST /database-clusters/{id}/replication/setup: create the replication
/// role on the primary and base-backup one replica from it over the mesh.
#[instrument(skip_all, fields(cluster_id = %id))]
#[utoipa::path(
    post,
    path = "/database-clusters/{id}/replication/setup",
    operation_id = "mesh_setup_replication",
    tag = "mesh",
    params(("id" = String, Path)),
    request_body = SetupReplicationRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn setup_replication(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetupReplicationRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Database)?;
    if !body.confirm {
        return Err(refused(
            "confirm",
            "must be true: the replica data directory is wiped and rebuilt from the primary"
                .to_owned(),
        ));
    }
    let cluster = cluster_of(&state, &id).await?;
    require_cluster(&auth, &state, &cluster, Action::Update).await?;
    own_postgres(&auth, &state, &body.replica_database_id, Action::Update).await?;
    let primary_pg = postgres_of(&state, &cluster.primary_database_id).await?;
    let replica_pg = postgres_of(&state, &body.replica_database_id).await?;
    let password = replication_password()?;
    let primary_ctx = state
        .resolve_server(primary_pg.server_id.as_deref())
        .await
        .map_err(|e| ApiError::Upstream(format!("the primary server could not be reached: {e}")))?;
    let role_ready =
        pg_cluster::ensure_replication_role(&primary_ctx, &primary_pg.app_name, &password).await;
    primary_ctx.close().await;
    role_ready.map_err(|e| {
        ApiError::Upstream(format!("the replication role could not be created on the primary: {e}"))
    })?;
    let primary_host = match primary_pg.server_id.as_deref() {
        Some(server_id) => find_server_by_id(&state.db, server_id).await?.map_or_else(
            || "127.0.0.1".to_owned(),
            |s: server::Model| s.mesh_ip.clone().unwrap_or(s.ip_address),
        ),
        None => "127.0.0.1".to_owned(),
    };
    let replica_ctx = state
        .resolve_server(replica_pg.server_id.as_deref())
        .await
        .map_err(|e| ApiError::Upstream(format!("the replica server could not be reached: {e}")))?;
    let primary_port = u16::try_from(primary_pg.external_port.unwrap_or(5432)).unwrap_or(5432);
    let built = pg_cluster::setup_replica(
        &replica_ctx,
        &replica_pg.app_name,
        &primary_host,
        &password,
        primary_port,
    )
    .await;
    replica_ctx.close().await;
    built.map_err(|e| {
        ApiError::Upstream(format!("the replica could not be built from the primary: {e}"))
    })?;
    Ok(Json(serde_json::json!({
        "cluster_id": id,
        "replica_database_id": body.replica_database_id,
        "primary_host": primary_host,
        "replicating": true,
    })))
}

/// Request body of POST /database-clusters/{id}/failover.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct FailoverRequest {
    /// Replica to promote. None picks the least-lagged reachable replica.
    pub target_database_id: Option<String>,
    /// Has to be true: the risk text in the plan is acknowledged.
    pub confirm: bool,
}

async fn live_members(state: &AppState, cluster_id: &str) -> Result<Vec<PgMember>, ApiError> {
    let rows = members_of(state, cluster_id).await?;
    let mut live = Vec::with_capacity(rows.len());
    for row in &rows {
        live.push(refresh_member(state, row).await?);
    }
    Ok(live)
}

async fn set_member_role(
    state: &AppState,
    cluster_id: &str,
    database_id: &str,
    role: PgRole,
) -> Result<(), ApiError> {
    let rows = members_of(state, cluster_id).await?;
    if let Some(member) = rows.iter().find(|m| m.database_id == database_id) {
        let mut active: database_cluster_member::ActiveModel = member.clone().into();
        active.role = Set(role.as_str().to_owned());
        active.updated_at = Set(now());
        active.update(&state.db).await?;
    }
    Ok(())
}

/// Fence the old primary before promotion when it answers. When it does not
/// answer (killed or partitioned), promotion still proceeds: the member is
/// marked fenced, and the rejoin path brings its stopped container back
/// read-only. A reachable old primary that cannot be fenced refuses the
/// failover, because it could still accept writes.
async fn fence_old_primary(
    state: &AppState,
    cluster_id: &str,
    live: &[PgMember],
    old_id: &str,
) -> Result<Option<String>, ApiError> {
    let old_reachable = live.iter().find(|m| m.database_id == old_id).is_some_and(|m| m.reachable);
    if old_reachable {
        let old_pg = postgres_of(state, old_id).await?;
        let ctx = state
            .resolve_server(old_pg.server_id.as_deref())
            .await
            .map_err(|e| {
                ApiError::Upstream(format!(
                    "the old primary server could not be reached to fence it, so the failover was refused: {e}"
                ))
            })?;
        let fenced = pg_cluster::fence(&ctx, &old_pg.app_name).await;
        ctx.close().await;
        fenced.map_err(|e| {
            ApiError::Upstream(format!(
                "the old primary could not be fenced read-only, so the failover was refused: {e}"
            ))
        })?;
        set_member_role(state, cluster_id, old_id, PgRole::Fenced).await?;
        Ok(None)
    } else {
        Ok(Some(
            "the old primary did not answer, so it could not be fenced read-only before promotion; it was marked fenced only after promotion and is brought back as a replica"
                .to_owned(),
        ))
    }
}

/// Promote the replica and refresh the replication role on it with the same
/// password the old primary will rejoin with.
async fn promote_replica(
    state: &AppState,
    target_pg: &postgres::Model,
    password: &str,
) -> Result<(), ApiError> {
    let target_ctx = state
        .resolve_server(target_pg.server_id.as_deref())
        .await
        .map_err(|e| ApiError::Upstream(format!("the target server could not be reached: {e}")))?;
    let promoted = pg_cluster::promote(&target_ctx, &target_pg.app_name).await;
    let role_ready = if promoted.is_ok() {
        pg_cluster::ensure_replication_role(&target_ctx, &target_pg.app_name, password).await
    } else {
        Ok(())
    };
    target_ctx.close().await;
    promoted.map_err(|e| ApiError::Upstream(format!("the replica could not be promoted: {e}")))?;
    role_ready.map_err(|e| {
        ApiError::Upstream(format!(
            "the replication role could not be ensured on the promoted replica: {e}"
        ))
    })?;
    Ok(())
}

/// Rejoin the old primary as a replica of the new one. Failure leaves it
/// fenced and says so, instead of pretending it rejoined.
async fn rejoin_old_primary(
    state: &AppState,
    cluster_id: &str,
    old_id: &str,
    target_pg: &postgres::Model,
    password: &str,
) -> Result<(bool, Option<String>), ApiError> {
    let source_password = match crate::crypto::decrypt_value(
        state.encryption_key.as_deref(),
        &target_pg.database_password,
    ) {
        Ok(value) => value,
        Err(error) => {
            return Ok((
                false,
                Some(format!(
                    "the new primary's superuser password could not be read to rewind the old primary: {error}"
                )),
            ));
        }
    };
    let old_pg = match postgres_of(state, old_id).await {
        Ok(pg) => pg,
        Err(e) => return Ok((false, Some(crate::routers::git_provider::detail_of(&e)))),
    };
    let new_host = match target_pg.server_id.as_deref() {
        Some(server_id) => {
            find_server_by_id(&state.db, server_id).await.ok().flatten().map_or_else(
                || "127.0.0.1".to_owned(),
                |s: server::Model| s.mesh_ip.clone().unwrap_or(s.ip_address),
            )
        }
        None => "127.0.0.1".to_owned(),
    };
    let ctx = match state.resolve_server(old_pg.server_id.as_deref()).await {
        Ok(ctx) => ctx,
        Err(error) => {
            return Ok((
                false,
                Some(format!("the old primary could not be reached to rejoin: {error}")),
            ));
        }
    };
    let port = u16::try_from(target_pg.external_port.unwrap_or(5432)).unwrap_or(5432);
    let rejoined = pg_cluster::rejoin_as_replica(
        &ctx,
        &old_pg.app_name,
        &new_host,
        &target_pg.database_user,
        &source_password,
        password,
        port,
    )
    .await;
    ctx.close().await;
    match rejoined {
        Ok(()) => {
            set_member_role(state, cluster_id, old_id, PgRole::Replica).await?;
            Ok((true, None))
        }
        Err(error) => Ok((false, Some(error.to_string()))),
    }
}

async fn execute_failover(
    state: &AppState,
    cluster: &database_cluster::Model,
    target_database_id: &str,
) -> Result<serde_json::Value, ApiError> {
    let live = live_members(state, &cluster.id).await?;
    let plan = plan_failover(&live, target_database_id).ok_or_else(|| {
        ApiError::Conflict(format!(
            "database {target_database_id} is not a reachable replica, so it cannot be promoted; nothing was changed"
        ))
    })?;
    let password = replication_password()?;
    let old_primary_reachable = plan
        .demote_database_id
        .as_ref()
        .map(|id| live.iter().find(|m| &m.database_id == id).is_some_and(|m| m.reachable));
    // Fence the old primary first when it answers: a partitioned primary
    // that keeps accepting writes is the split-brain this ordering exists to
    // prevent.
    let fence_warning = match plan.demote_database_id.as_deref() {
        Some(old_id) => fence_old_primary(state, &cluster.id, &live, old_id).await?,
        None => None,
    };
    let target_pg = postgres_of(state, target_database_id).await?;
    promote_replica(state, &target_pg, &password).await?;
    // Roles in the panel now follow the plan.
    let rows_now = members_of(state, &cluster.id).await?;
    for member in &rows_now {
        let role = if member.database_id == target_database_id {
            PgRole::Primary
        } else if Some(member.database_id.as_str()) == plan.demote_database_id.as_deref() {
            PgRole::Fenced
        } else {
            PgRole::Replica
        };
        let mut active: database_cluster_member::ActiveModel = member.clone().into();
        active.role = Set(role.as_str().to_owned());
        active.updated_at = Set(now());
        let _ = active.update(&state.db).await;
    }
    let mut cluster_active: database_cluster::ActiveModel = cluster.clone().into();
    cluster_active.primary_database_id = Set(target_database_id.to_owned());
    cluster_active.status = Set("failed-over".to_owned());
    cluster_active.updated_at = Set(now());
    let _ = cluster_active.update(&state.db).await;
    let (rejoined, rejoin_warning) = match plan.demote_database_id.as_deref() {
        Some(old_id) => {
            rejoin_old_primary(state, &cluster.id, old_id, &target_pg, &password).await?
        }
        None => (false, None),
    };
    Ok(serde_json::json!({
        "cluster_id": cluster.id,
        "promoted": target_database_id,
        "demoted": plan.demote_database_id,
        "estimated_lost_writes": plan.estimated_lost_writes,
        "risk_text": plan.risk_text,
        "old_primary_reachable": old_primary_reachable,
        "fence_warning": fence_warning,
        "old_primary_rejoined_as_replica": rejoined,
        "rejoin_warning": rejoin_warning,
        "experimental_note": PG_CLUSTER_EXPERIMENTAL_NOTE,
    }))
}

/// POST /database-clusters/{id}/failover: manual failover to a chosen (or
/// the least-lagged) replica, with the data-loss estimate in the answer.
#[instrument(skip_all, fields(cluster_id = %id))]
#[utoipa::path(
    post,
    path = "/database-clusters/{id}/failover",
    operation_id = "mesh_database_failover",
    tag = "mesh",
    params(("id" = String, Path)),
    request_body = FailoverRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn failover(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<FailoverRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    if !body.confirm {
        return Err(refused("confirm", "must be true: read the data-loss risk first (GET the cluster), then confirm the failover".to_owned()));
    }
    let cluster = cluster_of(&state, &id).await?;
    require_cluster(&auth, &state, &cluster, Action::Execute).await?;
    if let Some(target) = body.target_database_id.as_deref() {
        own_postgres(&auth, &state, target, Action::Execute).await?;
    }
    let target = if let Some(target) = body.target_database_id.clone() {
        target
    } else {
        let rows = members_of(&state, &id).await?;
        let mut live = Vec::new();
        for row in &rows {
            live.push(refresh_member(&state, row).await?);
        }
        choose_failover_target(&live)
            .ok_or_else(|| ApiError::Conflict("no reachable replica can take over".to_owned()))?
    };
    Ok(Json(execute_failover(&state, &cluster, &target).await?))
}

/// POST /database-clusters/{id}/failover/auto-check: act only where automatic.
///
/// Only where the cluster setting is automatic and the primary is
/// unreachable. Answers due:false with the reason everywhere else.
#[instrument(skip_all, fields(cluster_id = %id))]
#[utoipa::path(
    post,
    path = "/database-clusters/{id}/failover/auto-check",
    operation_id = "mesh_database_auto_failover",
    tag = "mesh",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn auto_failover_check(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Database)?;
    let cluster = cluster_of(&state, &id).await?;
    require_cluster(&auth, &state, &cluster, Action::Execute).await?;
    let mode = FailoverMode::parse(&cluster.failover_mode);
    if mode != FailoverMode::Automatic || !cluster.auto_failover_enabled {
        return Ok(Json(serde_json::json!({
            "due": false,
            "reason": "automatic failover is not enabled on this cluster (mode manual, or the setting is off)",
        })));
    }
    let rows = members_of(&state, &id).await?;
    let mut live = Vec::new();
    for row in &rows {
        live.push(refresh_member(&state, row).await?);
    }
    if !automatic_failover_due(mode, &live) {
        return Ok(Json(
            serde_json::json!({ "due": false, "reason": "the primary still answers, or no replica can take over" }),
        ));
    }
    let target = choose_failover_target(&live).unwrap_or_default();
    let answer = execute_failover(&state, &cluster, &target).await?;
    Ok(Json(answer))
}

/// Query of DELETE /database-clusters/{id}.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeleteClusterQuery {
    /// Has to be true. Deletes panel records only, never a database.
    pub confirm: Option<bool>,
}

/// DELETE /database-clusters/{id}: forget the cluster records. The
/// databases themselves are untouched.
#[instrument(skip_all, fields(cluster_id = %id))]
#[utoipa::path(
    delete,
    path = "/database-clusters/{id}",
    operation_id = "mesh_delete_database_cluster",
    tag = "mesh",
    params(("id" = String, Path), DeleteClusterQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_cluster(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DeleteClusterQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Database)?;
    if query.confirm != Some(true) {
        return Err(refused(
            "confirm",
            "must be true: the cluster records are deleted (the databases are not)".to_owned(),
        ));
    }
    let cluster = cluster_of(&state, &id).await?;
    require_cluster(&auth, &state, &cluster, Action::Delete).await?;
    for member in members_of(&state, &id).await? {
        let active: database_cluster_member::ActiveModel = member.into();
        active.delete(&state.db).await?;
    }
    let active: database_cluster::ActiveModel = cluster.into();
    active.delete(&state.db).await?;
    Ok(Json(serde_json::json!({ "deleted": true, "id": id })))
}
