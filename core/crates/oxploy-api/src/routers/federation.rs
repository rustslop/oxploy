//! Federation between panels (P21.S03, MSH-008/009/010).
//!
//! Outbound: this panel holds peers with the scoped grant token each peer
//! issued for it, caches their projects and stacks, and marks a snapshot
//! stale by age instead of showing old data as fresh. Remote deploy, stop
//! and logs go to the peer with that grant and are audited here.
//! Inbound: grants this panel issued are checked against the live row on
//! every call (a revoked grant stops a peer at once), and the federation
//! agent endpoints serve snapshot, deploy, stop, restart and logs under
//! the scopes the grant carries, audited here as the caller.
//! Promotion: a signed, sanitized bundle exports one server for import
//! into a new panel; the signature is checked at import.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, header::AUTHORIZATION};
use oxploy_domain::mesh::{
    FEDERATION_STALE_SECS, FederationGrant, FederationScope, PromotionBundle, peer_is_stale,
    sign_promotion_bundle, verify_promotion_bundle,
};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{
    application, audit_log, compose, federation_grant, federation_peer, project, server, user,
};
use oxploy_infra::db::services::core::{
    create_server, find_application_by_id, find_compose_by_id, find_server_by_id, generate_id,
};
use oxploy_infra::process::ProcessExecutor;
use oxploy_infra::server::federation::{FederationError, PeerClient, sync_peer};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

fn refused(field: &str, reason: String) -> ApiError {
    crate::routers::field_validation_error(field, reason)
}

/// The audit identity of a signed-in user: their email where the row has
/// one, else their id (the auth context carries no email).
async fn actor_email(state: &AppState, auth: &AuthUser) -> String {
    let user_id = auth.user_id();
    match user::Entity::find_by_id(&user_id).one(&state.db).await {
        Ok(Some(row)) if !row.email.trim().is_empty() => row.email,
        _ => user_id,
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn scopes_of(value: &serde_json::Value) -> Vec<FederationScope> {
    value
        .as_array()
        .map(|items| {
            items.iter().filter_map(|item| item.as_str().and_then(FederationScope::parse)).collect()
        })
        .unwrap_or_default()
}

fn scopes_json(scopes: &[FederationScope]) -> serde_json::Value {
    serde_json::Value::Array(
        scopes.iter().map(|s| serde_json::Value::String(s.as_str().to_owned())).collect(),
    )
}

fn parse_scopes(raw: &[String], field: &str) -> Result<Vec<FederationScope>, ApiError> {
    let mut out = Vec::new();
    for item in raw {
        let scope = FederationScope::parse(item)
            .ok_or_else(|| refused(field, format!("unknown federation scope: {item:?}")))?;
        if !out.contains(&scope) {
            out.push(scope);
        }
    }
    if out.is_empty() {
        return Err(refused(field, "at least one scope is required".to_owned()));
    }
    Ok(out)
}

/// Write one audit row. A failure to audit a federation action is logged by
///
/// the returned error propagation at the call site where it matters; here
/// it is best-effort so a full audit table never blocks a deploy readout.
async fn audit(
    state: &AppState,
    email: &str,
    action: &str,
    resource_type: &str,
    resource_id: &str,
    metadata: serde_json::Value,
) {
    let row = audit_log::ActiveModel {
        id: Set(generate_id()),
        organization_id: Set(None),
        user_id: Set(None),
        user_email: Set(email.to_owned()),
        user_role: Set("federation".to_owned()),
        action: Set(action.to_owned()),
        resource_type: Set(resource_type.to_owned()),
        resource_id: Set(Some(resource_id.to_owned())),
        resource_name: Set(None),
        metadata: Set(Some(metadata.to_string())),
        created_at: Set(chrono::Utc::now().naive_utc()),
    };
    if let Err(e) = row.insert(&state.db).await {
        tracing::warn!(error = %e, action, "a federation audit row could not be written");
    }
}

fn peer_view(peer: &federation_peer::Model) -> serde_json::Value {
    let stale = peer_is_stale(peer.last_sync_at, now(), FEDERATION_STALE_SECS);
    serde_json::json!({
        "id": peer.id,
        "name": peer.name,
        "base_url": peer.base_url,
        "scopes": peer.scopes,
        "enabled": peer.enabled,
        "last_sync_at": peer.last_sync_at,
        "last_sync_error": peer.last_sync_error,
        "stale": stale,
        "snapshot": peer.snapshot,
        "created_at": peer.created_at,
        "updated_at": peer.updated_at,
    })
}

async fn peer_of(state: &AppState, id: &str) -> Result<federation_peer::Model, ApiError> {
    federation_peer::Entity::find_by_id(id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("federation peer {id} not found")))
}

fn peer_token(state: &AppState, peer: &federation_peer::Model) -> Result<String, ApiError> {
    crate::crypto::decrypt_value(state.encryption_key.as_deref(), &peer.grant_token).map_err(|e| {
        ApiError::Internal(format!("the grant token of the peer could not be read: {e}"))
    })
}

fn peer_error(error: FederationError) -> ApiError {
    match error {
        FederationError::Unreachable(reason) => {
            ApiError::Upstream(format!("the peer panel could not be reached: {reason}"))
        }
        FederationError::Peer { status, body } => {
            if status == 401 || status == 403 {
                ApiError::Forbidden(format!("the peer refused the grant ({status}): {body}"))
            } else if status == 404 {
                ApiError::NotFound(format!("the peer answered 404: {body}"))
            } else {
                ApiError::Upstream(format!("the peer answered {status}: {body}"))
            }
        }
        FederationError::BadResponse(reason) => ApiError::Upstream(reason),
    }
}

/// Request body of POST /federation/peers.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreatePeerRequest {
    /// Display name of the peer panel.
    pub name: String,
    /// Base URL of the peer panel, such as https://panel-b.example.com.
    pub base_url: String,
    /// The grant token the peer issued to this panel. Stored sealed where a
    /// data key is configured, never returned by the API.
    pub token: String,
    /// Scopes the grant carries on the peer.
    pub scopes: Vec<String>,
}

/// POST /federation/peers: register another panel to view and act on.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/federation/peers",
    operation_id = "federation_create_peer",
    tag = "federation",
    request_body = CreatePeerRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_peer(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreatePeerRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let scopes = parse_scopes(&body.scopes, "scopes")?;
    let base_url = body.base_url.trim().trim_end_matches('/').to_owned();
    if !(base_url.starts_with("https://") || base_url.starts_with("http://")) || base_url.len() < 10
    {
        return Err(refused(
            "base_url",
            format!(
                "base_url must be a panel URL such as https://panel-b.example.com: {base_url:?}"
            ),
        ));
    }
    if body.token.trim().is_empty() {
        return Err(refused(
            "token",
            "the grant token the peer issued to this panel is required".to_owned(),
        ));
    }
    let sealed =
        crate::crypto::encrypt_value(state.encryption_key.as_deref(), body.token.trim())
            .map_err(|e| ApiError::Internal(format!("the grant token could not be sealed: {e}")))?;
    let row = federation_peer::ActiveModel {
        id: Set(generate_id()),
        name: Set(body.name.trim().to_owned()),
        base_url: Set(base_url),
        grant_token: Set(sealed),
        scopes: Set(scopes_json(&scopes)),
        last_sync_at: Set(None),
        last_sync_error: Set(None),
        snapshot: Set(None),
        enabled: Set(true),
        created_at: Set(now()),
        updated_at: Set(now()),
    };
    let created = row.insert(&state.db).await?;
    Ok(Json(peer_view(&created)))
}

/// GET /federation/peers: every registered peer with its cache state. The
/// grant token is never in the answer.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/federation/peers",
    operation_id = "federation_list_peers",
    tag = "federation",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_peers(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let peers = federation_peer::Entity::find().all(&state.db).await?;
    Ok(Json(serde_json::json!({ "peers": peers.iter().map(peer_view).collect::<Vec<_>>() })))
}

/// DELETE /federation/peers/{id}: forget a peer and its cached snapshot.
#[instrument(skip_all, fields(peer_id = %id))]
#[utoipa::path(
    delete,
    path = "/federation/peers/{id}",
    operation_id = "federation_delete_peer",
    tag = "federation",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_peer(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Delete, ResourceType::Server)?;
    let peer = peer_of(&state, &id).await?;
    let active: federation_peer::ActiveModel = peer.into();
    active.delete(&state.db).await?;
    Ok(Json(serde_json::json!({ "deleted": true, "id": id })))
}

/// POST /federation/peers/{id}/sync: fetch the peer snapshot now and cache
/// it. A peer that cannot be reached keeps its last snapshot, records the
///
/// error, and is marked stale by age.
#[instrument(skip_all, fields(peer_id = %id))]
#[utoipa::path(
    post,
    path = "/federation/peers/{id}/sync",
    operation_id = "federation_sync_peer",
    tag = "federation",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn sync_peer_endpoint(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    let peer = peer_of(&state, &id).await?;
    if !peer.enabled {
        return Err(ApiError::Conflict(format!("federation peer {} is disabled", peer.name)));
    }
    let token = peer_token(&state, &peer)?;
    sync_peer(&state.db, &peer.id, &peer.base_url, &token).await.map_err(peer_error)?;
    let refreshed = peer_of(&state, &id).await?;
    Ok(Json(peer_view(&refreshed)))
}

/// POST /federation/peers/{id}/{kind}/{external_id}/{action}: act on a
/// stack of the peer (deploy, stop, restart) or read its logs, under the
/// grant this panel holds there. Audited here with the signed-in user.
#[instrument(skip_all, fields(peer_id = %peer_id, kind = %kind, external_id = %external_id, action = %action))]
#[utoipa::path(
    post,
    path = "/federation/peers/{peer_id}/{kind}/{external_id}/{action}",
    operation_id = "federation_remote_action",
    tag = "federation",
    params(("peer_id" = String, Path), ("kind" = String, Path), ("external_id" = String, Path), ("action" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remote_action(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((peer_id, kind, external_id, action)): Path<(String, String, String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Execute, ResourceType::Server)?;
    if !matches!(kind.as_str(), "application" | "compose") {
        return Err(refused("kind", format!("kind must be application or compose: {kind:?}")));
    }
    if !matches!(action.as_str(), "deploy" | "stop" | "restart" | "logs") {
        return Err(refused(
            "action",
            format!("action must be deploy, stop, restart or logs: {action:?}"),
        ));
    }
    let peer = peer_of(&state, &peer_id).await?;
    if !peer.enabled {
        return Err(ApiError::Conflict(format!("federation peer {} is disabled", peer.name)));
    }
    let token = peer_token(&state, &peer)?;
    let client = PeerClient::new(&peer.base_url, &token);
    audit(&state, &actor_email(&state, &auth).await, "federation.remote", "federation_peer", &peer_id,
        serde_json::json!({"peer": peer.name, "kind": kind, "external_id": external_id, "action": action})).await;
    let answer = match action.as_str() {
        "deploy" => client.deploy(&kind, &external_id).await,
        "logs" => client.logs(&kind, &external_id).await,
        other => client.restart(&kind, &external_id, other).await,
    }
    .map_err(peer_error)?;
    Ok(Json(
        serde_json::json!({ "peer_id": peer_id, "kind": kind, "external_id": external_id, "action": action, "answer": answer }),
    ))
}

/// Request body of POST /federation/grants.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CreateGrantRequest {
    /// Display name of the peer this grant is for.
    pub name: String,
    /// Scopes to grant.
    pub scopes: Vec<String>,
    /// Lifetime in seconds, 60 to 31536000. None never expires.
    pub expires_in_secs: Option<i64>,
}

/// Answer of a grant issue: the token exists here once.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GrantIssued {
    /// Grant id.
    pub id: String,
    /// The token to hand to the peer, shown once.
    pub token: String,
    /// Scopes granted.
    pub scopes: Vec<String>,
    /// Expiry, seconds since the epoch, where set.
    pub expires_at: Option<i64>,
}

/// POST /federation/grants: issue a scoped grant a peer panel uses here.
/// The token is answered once; only its hash is kept.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/federation/grants",
    operation_id = "federation_create_grant",
    tag = "federation",
    request_body = CreateGrantRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn create_grant(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CreateGrantRequest>,
) -> Result<Json<GrantIssued>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let scopes = parse_scopes(&body.scopes, "scopes")?;
    let expires_at = match body.expires_in_secs {
        Some(ttl) => {
            if !(60..=31_536_000).contains(&ttl) {
                return Err(refused(
                    "expires_in_secs",
                    format!("expires_in_secs must be from 60 to 31536000: {ttl}"),
                ));
            }
            Some(now() + ttl)
        }
        None => None,
    };
    let token = oxploy_auth::generate_api_key("ofg").map_err(|e| {
        ApiError::Internal(format!("the federation grant token could not be made: {e}"))
    })?;
    let row = federation_grant::ActiveModel {
        id: Set(generate_id()),
        name: Set(body.name.trim().to_owned()),
        token_hash: Set(oxploy_auth::hash_api_key(&token)),
        scopes: Set(scopes_json(&scopes)),
        revoked: Set(false),
        last_used_at: Set(None),
        expires_at: Set(expires_at),
        created_at: Set(now()),
        updated_at: Set(now()),
    };
    let created = row.insert(&state.db).await?;
    Ok(Json(GrantIssued {
        id: created.id,
        token,
        scopes: scopes.iter().map(|s| s.as_str().to_owned()).collect(),
        expires_at,
    }))
}

/// GET /federation/grants: grants this panel issued, tokens never included.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/federation/grants",
    operation_id = "federation_list_grants",
    tag = "federation",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_grants(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Server)?;
    let grants = federation_grant::Entity::find().all(&state.db).await?;
    Ok(Json(serde_json::json!({
        "grants": grants.iter().map(|g| serde_json::json!({
            "id": g.id, "name": g.name, "scopes": g.scopes, "revoked": g.revoked,
            "last_used_at": g.last_used_at, "expires_at": g.expires_at, "created_at": g.created_at,
        })).collect::<Vec<_>>()
    })))
}

/// Request body of POST /federation/grants/{id}/revoke.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RevokeGrantRequest {
    /// Has to be true.
    pub confirm: bool,
}

/// POST /federation/grants/{id}/revoke: a revoked grant stops its peer at
/// once, because every inbound call re-reads this row.
#[instrument(skip_all, fields(grant_id = %id))]
#[utoipa::path(
    post,
    path = "/federation/grants/{id}/revoke",
    operation_id = "federation_revoke_grant",
    tag = "federation",
    params(("id" = String, Path)),
    request_body = RevokeGrantRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn revoke_grant(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RevokeGrantRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    if !body.confirm {
        return Err(refused("confirm", "must be true: the grant stops working at once".to_owned()));
    }
    let mut active: federation_grant::ActiveModel = federation_grant::Entity::find_by_id(&id)
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("federation grant {id} not found")))?
        .into();
    active.revoked = Set(true);
    active.updated_at = Set(now());
    active.update(&state.db).await?;
    audit(
        &state,
        &actor_email(&state, &auth).await,
        "federation.grant.revoke",
        "federation_grant",
        &id,
        serde_json::json!({}),
    )
    .await;
    Ok(Json(serde_json::json!({ "id": id, "revoked": true })))
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let mut parts = value.splitn(2, ' ');
    let scheme = parts.next()?;
    let token = parts.next()?.trim();
    if scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() { Some(token) } else { None }
}

/// Authenticate an inbound federation call: the grant named by the bearer
/// token, live, unexpired, carrying the scope. Reads the row every call.
async fn grant_for(
    state: &AppState,
    headers: &HeaderMap,
    scope: FederationScope,
) -> Result<federation_grant::Model, ApiError> {
    let Some(token) = bearer_token(headers) else {
        return Err(ApiError::Unauthorized);
    };
    let grants = federation_grant::Entity::find()
        .filter(federation_grant::Column::Revoked.eq(false))
        .all(&state.db)
        .await?;
    for grant in grants {
        if !oxploy_auth::verify_api_key(token, &grant.token_hash).unwrap_or(false) {
            continue;
        }
        if grant.expires_at.is_some_and(|expires| now() >= expires) {
            return Err(ApiError::Unauthorized);
        }
        let parsed = FederationGrant { scopes: scopes_of(&grant.scopes), revoked: grant.revoked };
        if !parsed.allows(scope) {
            return Err(ApiError::Forbidden(format!(
                "this federation grant does not carry the {} scope",
                scope.as_str()
            )));
        }
        let mut active: federation_grant::ActiveModel = grant.clone().into();
        active.last_used_at = Set(Some(now()));
        let _ = active.update(&state.db).await;
        return Ok(grant);
    }
    Err(ApiError::Unauthorized)
}

/// GET /federation/agent/snapshot: what a peer panel caches of this panel
/// (scope read). No session: the grant token is the credential.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/federation/agent/snapshot",
    operation_id = "federation_agent_snapshot",
    tag = "federation",
    responses((status = OK, body = Object)),
)]
pub async fn agent_snapshot(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    grant_for(&state, &headers, FederationScope::Read).await?;
    let projects = project::Entity::find().all(&state.db).await?;
    let applications = application::Entity::find().all(&state.db).await?;
    let composes = compose::Entity::find().all(&state.db).await?;
    Ok(Json(serde_json::json!({
        "synced_at": now(),
        "projects": projects.iter().map(|p| serde_json::json!({"id": p.project_id, "name": p.name})).collect::<Vec<_>>(),
        "applications": applications.iter().map(|a| serde_json::json!({
            "id": a.application_id, "name": a.name, "app_name": a.app_name,
            "status": format!("{:?}", a.application_status).to_ascii_lowercase(),
            "server_id": a.server_id,
        })).collect::<Vec<_>>(),
        "composes": composes.iter().map(|c| serde_json::json!({
            "id": c.compose_id, "name": c.name, "app_name": c.app_name,
            "server_id": c.server_id,
        })).collect::<Vec<_>>(),
    })))
}

async fn app_stop_start(
    state: &AppState,
    app: &application::Model,
    stop: bool,
) -> Result<(), ApiError> {
    let ctx = state.resolve_server(app.server_id.as_deref()).await?;
    let outcome = async {
        let service_name = oxploy_infra::docker::swarm_service_name(&app.app_name);
        if ctx.docker().inspect_service(&service_name).await.is_ok() {
            let replicas = if stop { 0 } else { u64::try_from(app.replicas.max(1)).unwrap_or(1) };
            return ctx
                .docker()
                .scale_service(&service_name, replicas)
                .await
                .map_err(ApiError::from);
        }
        let verb = if stop { "stop" } else { "start" };
        let script = format!(
            "docker ps -aq --filter name={} | xargs -r docker {verb}",
            shell_quote(&app.app_name)
        );
        let out = ctx.executor().exec(&script).await?;
        if out.exit_code != 0 {
            return Err(ApiError::Upstream(format!(
                "the application could not be {} (exit {}): {}",
                verb,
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

async fn compose_stop_start(
    state: &AppState,
    stack: &compose::Model,
    stop: bool,
) -> Result<(), ApiError> {
    let ctx = state.resolve_server(stack.server_id.as_deref()).await?;
    let outcome = async {
        let verb = if stop { "stop" } else { "start" };
        let script = format!(
            "docker ps -aq --filter label=com.docker.compose.project={} | xargs -r docker {verb}",
            shell_quote(&stack.app_name)
        );
        let out = ctx.executor().exec(&script).await?;
        if out.exit_code != 0 {
            return Err(ApiError::Upstream(format!(
                "the compose stack could not be {} (exit {}): {}",
                verb,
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

async fn stack_logs(state: &AppState, kind: &str, id: &str) -> Result<serde_json::Value, ApiError> {
    if kind == "application" {
        let app = find_application_by_id(&state.db, id)
            .await?
            .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
        let ctx = state.resolve_server(app.server_id.as_deref()).await?;
        let script = format!(
            "docker service logs --tail 200 {} 2>/dev/null || docker logs --tail 200 {} 2>&1",
            shell_quote(&oxploy_infra::docker::swarm_service_name(&app.app_name)),
            shell_quote(&app.app_name)
        );
        let out = ctx.executor().exec(&script).await;
        ctx.close().await;
        let out = out?;
        return Ok(serde_json::json!({ "logs": out.stdout }));
    }
    let stack = find_compose_by_id(&state.db, id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
    let ctx = state.resolve_server(stack.server_id.as_deref()).await?;
    let script = format!(
        "docker ps -aq --filter label=com.docker.compose.project={} | head -n 20 | xargs -r docker logs --tail 100 2>&1",
        shell_quote(&stack.app_name)
    );
    let out = ctx.executor().exec(&script).await;
    ctx.close().await;
    let out = out?;
    Ok(serde_json::json!({ "logs": out.stdout }))
}

/// POST /federation/agent/{kind}/{id}/{action}: deploy, stop, restart or
/// logs on this panel under a peer grant. Audited here as the grant.
#[instrument(skip_all, fields(kind = %kind, external_id = %id, action = %action))]
#[utoipa::path(
    post,
    path = "/federation/agent/{kind}/{id}/{action}",
    operation_id = "federation_agent_action",
    tag = "federation",
    params(("kind" = String, Path), ("id" = String, Path), ("action" = String, Path)),
    responses((status = OK, body = Object)),
)]
pub async fn agent_action(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((kind, id, action)): Path<(String, String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let scope = match action.as_str() {
        "deploy" => FederationScope::Deploy,
        "stop" | "restart" => FederationScope::Restart,
        "logs" => FederationScope::Logs,
        other => {
            return Err(refused(
                "action",
                format!("action must be deploy, stop, restart or logs: {other:?}"),
            ));
        }
    };
    let grant = grant_for(&state, &headers, scope).await?;
    let actor_email = format!("federation-grant:{}", grant.id);
    audit(
        &state,
        &actor_email,
        "federation.agent",
        &kind,
        &id,
        serde_json::json!({"action": action, "grant": grant.name}),
    )
    .await;
    match (kind.as_str(), action.as_str()) {
        ("application", "deploy") => {
            let app = find_application_by_id(&state.db, &id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
            let actor = oxploy_jobs::queue::Actor::ApiKey(format!("federation-grant:{}", grant.id));
            let enqueued =
                crate::routers::application::enqueue_application_deploy(&state, &app, actor)
                    .await?;
            Ok(Json(
                serde_json::json!({ "ok": true, "job_id": enqueued.first_job_id(), "deployment_id": enqueued.deployment_id }),
            ))
        }
        ("compose", "deploy") => {
            let stack = find_compose_by_id(&state.db, &id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
            let actor = oxploy_jobs::queue::Actor::ApiKey(format!("federation-grant:{}", grant.id));
            let (deployment_id, job_id) =
                crate::routers::compose::start_compose_deploy(&state, &stack, false, actor).await?;
            Ok(Json(
                serde_json::json!({ "ok": true, "job_id": job_id, "deployment_id": deployment_id }),
            ))
        }
        ("application", "stop") => {
            let app = find_application_by_id(&state.db, &id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
            app_stop_start(&state, &app, true).await?;
            Ok(Json(serde_json::json!({ "ok": true })))
        }
        ("application", "restart") => {
            let app = find_application_by_id(&state.db, &id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("application {id} not found")))?;
            app_stop_start(&state, &app, true).await?;
            app_stop_start(&state, &app, false).await?;
            Ok(Json(serde_json::json!({ "ok": true })))
        }
        ("compose", "stop") => {
            let stack = find_compose_by_id(&state.db, &id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
            compose_stop_start(&state, &stack, true).await?;
            Ok(Json(serde_json::json!({ "ok": true })))
        }
        ("compose", "restart") => {
            let stack = find_compose_by_id(&state.db, &id)
                .await?
                .ok_or_else(|| ApiError::NotFound(format!("compose {id} not found")))?;
            compose_stop_start(&state, &stack, true).await?;
            compose_stop_start(&state, &stack, false).await?;
            Ok(Json(serde_json::json!({ "ok": true })))
        }
        ("application" | "compose", "logs") => Ok(Json(stack_logs(&state, &kind, &id).await?)),
        _ => Err(refused("kind", format!("kind must be application or compose: {kind:?}"))),
    }
}

/// Request body of POST /servers/{id}/federation/promote-bundle.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct PromoteBundleRequest {
    /// Has to be true: the bundle is a signed export of this server.
    pub confirm: bool,
}

/// POST /servers/{id}/federation/promote-bundle: export this server,
/// sanitized (no key material, no tokens), signed with this panel's key,
/// for import into a new panel (MSH-010). The promoted server then runs on
///
/// its own panel with its apps pointed at it by the import.
#[instrument(skip_all, fields(server_id = %id))]
#[utoipa::path(
    post,
    path = "/servers/{id}/federation/promote-bundle",
    operation_id = "federation_promote_bundle",
    tag = "federation",
    params(("id" = String, Path)),
    request_body = PromoteBundleRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn promote_bundle(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PromoteBundleRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Server)?;
    if !body.confirm {
        return Err(refused(
            "confirm",
            "must be true: this exports a signed bundle of the server".to_owned(),
        ));
    }
    let server_row = find_server_by_id(&state.db, &id)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("server {id} not found")))?;
    let payload = serde_json::json!({
        "server": {
            "name": server_row.name,
            "description": server_row.description,
            "ip_address": server_row.ip_address,
            "port": server_row.port,
            "username": server_row.username,
            "app_name": server_row.app_name,
            "runtime_target": server_row.runtime_target,
            "proxy_type": server_row.proxy_type,
            "transport": server_row.transport,
            "mesh_ip": server_row.mesh_ip,
            "mesh_public_key": server_row.mesh_public_key,
            "is_worker": server_row.is_worker,
        }
    });
    audit(
        &state,
        &actor_email(&state, &auth).await,
        "federation.promote.export",
        "server",
        &id,
        serde_json::json!({}),
    )
    .await;
    let bundle = sign_promotion_bundle(payload, state.config.secret.as_bytes());
    Ok(Json(serde_json::to_value(bundle).map_err(|e| ApiError::Internal(e.to_string()))?))
}

/// Request body of POST /federation/promote/import.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct PromoteImportRequest {
    /// The signed bundle from the exporting panel.
    pub bundle: serde_json::Value,
}

/// POST /federation/promote/import: verify a promotion bundle with this
/// panel's key and create the promoted server from it. A tampered or
/// foreign bundle is refused before anything is written.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/federation/promote/import",
    operation_id = "federation_promote_import",
    tag = "federation",
    request_body = PromoteImportRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn promote_import(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<PromoteImportRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_permission(Action::Create, ResourceType::Server)?;
    let bundle: PromotionBundle = serde_json::from_value(body.bundle.clone()).map_err(|_| {
        refused("bundle", "the bundle is not a promotion bundle of this format".to_owned())
    })?;
    if !verify_promotion_bundle(&bundle, state.config.secret.as_bytes()) {
        return Err(refused("bundle", "the promotion bundle signature does not match this panel: it was tampered with, or signed by another panel".to_owned()));
    }
    let Some(organization_id) = auth.organization_id() else {
        return Err(refused(
            "organization_id",
            "the signed-in user belongs to no organization to attach the promoted server to"
                .to_owned(),
        ));
    };
    let server_value = bundle.payload.get("server").cloned().unwrap_or(serde_json::Value::Null);
    let text = |field: &str| {
        server_value.get(field).and_then(|v| v.as_str()).unwrap_or_default().to_owned()
    };
    let number = |field: &str, fallback: i64| {
        server_value.get(field).and_then(|v| v.as_i64()).unwrap_or(fallback)
    };
    let name = text("name");
    let ip_address = text("ip_address");
    if name.trim().is_empty() || ip_address.trim().is_empty() {
        return Err(refused(
            "bundle",
            "the bundle payload names no server (name, ip_address)".to_owned(),
        ));
    }
    let created = create_server(
        &state.db,
        name,
        ip_address,
        i32::try_from(number("port", 22)).unwrap_or(22),
        text("username"),
        text("app_name"),
        organization_id,
    )
    .await?;
    let mut active: server::ActiveModel = created.clone().into();
    let optional_text =
        |field: &str| server_value.get(field).and_then(|v| v.as_str()).map(str::to_owned);
    if let Some(value) = optional_text("runtime_target") {
        active.runtime_target = Set(value);
    }
    if let Some(value) = optional_text("proxy_type") {
        active.proxy_type = Set(value);
    }
    if let Some(value) = optional_text("transport") {
        active.transport = Set(value);
    }
    if let Some(value) = optional_text("mesh_ip") {
        active.mesh_ip = Set(Some(value));
    }
    if let Some(value) = optional_text("mesh_public_key") {
        active.mesh_public_key = Set(Some(value));
    }
    if server_value.get("is_worker").and_then(|v| v.as_bool()).unwrap_or(false) {
        active.is_worker = Set(true);
    }
    let imported = active.update(&state.db).await?;
    audit(
        &state,
        &actor_email(&state, &auth).await,
        "federation.promote.import",
        "server",
        &imported.server_id,
        serde_json::json!({}),
    )
    .await;
    Ok(Json(
        serde_json::json!({ "server_id": imported.server_id, "name": imported.name, "promoted": true }),
    ))
}
