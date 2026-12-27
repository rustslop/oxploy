//! Sign-in of the CLI approved in a browser (IAM-036).
//!
//! On the shape of the OAuth 2.0 device authorization grant (RFC 8628):
//! `oxploy login` starts a request and holds a device code nobody else sees.
//! The person follows the user code into a signed-in browser and approves or
//! denies it. The CLI polls, an approved request hands it an API key exactly
//! once, and a request nobody answers runs out.

use crate::error::ApiError;
use crate::extractors::{AuthUser, ClientIp};
use crate::routers::api_key::{
    CreateApiKeyRequest, TokenScopeSchema, issue_api_key, parse_requested_scopes,
};
use crate::state::AppState;
use axum::{
    Json,
    extract::{Query, State},
};
use garde::Validate;
use oxploy_domain::permissions::{Action, TokenScope, TokenScopes};
use oxploy_infra::db::entities::cli_login_request;
use sea_orm::prelude::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, QueryOrder, Set, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// How many seconds a request waits for its answer before it runs out.
pub const REQUEST_SECS: i64 = 600;

/// The seconds the CLI is told to wait between two polls.
pub const INTERVAL_SECS: i64 = 5;

/// The days an approved key lasts when the CLI asked for no other term.
pub const DEFAULT_KEY_DAYS: i32 = 30;

/// The most days an approved key may last.
const MAX_KEY_DAYS: i32 = 3650;

/// The page of the admin UI where a request is approved or denied.
const APPROVAL_PATH: &str = "cli-login";

/// The statuses of a request, as they are stored.
const PENDING: &str = "pending";
const APPROVED: &str = "approved";
const DENIED: &str = "denied";
const CONSUMED: &str = "consumed";

/// What `POST /auth/cli/start` is sent.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct CliStartRequest {
    /// What asks to sign in, shown to whoever approves it: for example
    /// `oxploy on laptop`.
    #[garde(length(min = 1, max = 100))]
    pub device_name: String,
    /// What the approved key may do (`read`, `read:sensitive`, `write`,
    /// `deploy`, `root`); `read` when left out (IAM-012).
    #[garde(skip)]
    pub scopes: Option<Vec<TokenScope>>,
    /// How many days the approved key lasts; 30 when left out.
    #[garde(skip)]
    pub expires_in_days: Option<i32>,
}

/// What `POST /auth/cli/start` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CliStartResponse {
    /// The secret the CLI polls with.
    pub device_code: String,
    /// The short code the person follows or types.
    pub user_code: String,
    /// The page of the admin UI that asks to approve, with the code in it.
    pub verification_url: String,
    /// Seconds before the request runs out.
    pub expires_in: i64,
    /// Seconds to wait between two polls.
    pub interval: i64,
}

/// What `POST /auth/cli/poll` is sent.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct CliPollRequest {
    /// The device code the start answered.
    #[garde(length(min = 1, max = 512))]
    pub device_code: String,
}

/// What `POST /auth/cli/poll` answers.
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CliPollResponse {
    /// Nobody has answered yet.
    Pending,
    /// Approved: the key of the request, shown this once.
    Approved {
        /// The id of the key.
        key_id: String,
        /// The key itself.
        key: String,
        /// The name of the key.
        name: Option<String>,
        /// What the key may do.
        scopes: Vec<TokenScope>,
        /// When the key runs out.
        expires_at: Option<String>,
    },
}

/// The user code of the request to read, approve or deny.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct CliUserCodeRequest {
    /// The code the person typed or followed.
    #[garde(length(min = 1, max = 24))]
    pub user_code: String,
}

/// What a user code is asking for, as `GET /auth/cli/request` answers it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CliRequestResponse {
    /// The code as it is shown.
    pub user_code: String,
    /// What asks to sign in.
    pub device_name: String,
    /// What the approved key may do.
    #[schema(value_type = Vec<TokenScopeSchema>)]
    pub scopes: Vec<TokenScope>,
    /// How many days the approved key lasts.
    pub expires_in_days: Option<i32>,
    /// Where the request came from.
    pub client_ip: Option<String>,
    /// When the request was made.
    pub created_at: String,
    /// When it runs out.
    pub expires_at: String,
}

fn now() -> chrono::NaiveDateTime {
    chrono::Utc::now().naive_utc()
}

/// Start a sign-in request. The requests that ran out are dropped here.
#[instrument(skip_all, fields(device_name = %body.device_name))]
#[utoipa::path(
    post,
    path = "/auth/cli/start",
    operation_id = "cli_login_start",
    tag = "cli_login",
    request_body = Object,
    responses((status = OK, body = CliStartResponse)),
)]
pub async fn start(
    ClientIp(ip): ClientIp,
    State(state): State<AppState>,
    Json(body): Json<CliStartRequest>,
) -> Result<Json<CliStartResponse>, ApiError> {
    body.validate()?;
    if let Some(days) = body.expires_in_days
        && !(1..=MAX_KEY_DAYS).contains(&days)
    {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "expires_in_days".to_owned(),
                vec![format!("must be between 1 and {MAX_KEY_DAYS}")],
            ))
            .collect(),
        });
    }
    let scopes = parse_requested_scopes(body.scopes.clone())?;
    let device_code = oxploy_auth::cli_login::generate_device_code()
        .map_err(|e| ApiError::Internal(format!("failed to generate a device code: {e}")))?;
    let raw_user_code = oxploy_auth::cli_login::generate_user_code()
        .map_err(|e| ApiError::Internal(format!("failed to generate a user code: {e}")))?;
    let user_code = oxploy_auth::cli_login::normalize_user_code(&raw_user_code);
    let made = now();

    cli_login_request::Entity::delete_many()
        .filter(cli_login_request::Column::ExpiresAt.lt(made))
        .exec(&state.db)
        .await?;
    cli_login_request::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        user_code: Set(user_code.clone()),
        device_code_hash: Set(oxploy_auth::cli_login::hash_device_code(&device_code)),
        device_name: Set(body.device_name),
        scopes: Set(serde_json::to_value(scopes.as_slice())
            .map_err(|e| ApiError::Internal(format!("failed to serialize scopes: {e}")))?),
        expires_in_days: Set(body.expires_in_days.or(Some(DEFAULT_KEY_DAYS))),
        status: Set(PENDING.to_owned()),
        approved_by: Set(None),
        api_key_id: Set(None),
        client_ip: Set(ip.map(|ip| ip.to_string())),
        created_at: Set(made),
        expires_at: Set(made + chrono::TimeDelta::seconds(REQUEST_SECS)),
    }
    .insert(&state.db)
    .await
    .map_err(|e| ApiError::Internal(format!("failed to store the sign-in request: {e}")))?;

    Ok(Json(CliStartResponse {
        device_code,
        user_code: oxploy_auth::cli_login::format_user_code(&user_code),
        verification_url: approval_url(state.config.admin_url(), &user_code),
        expires_in: REQUEST_SECS,
        interval: INTERVAL_SECS,
    }))
}

/// The page of the admin UI that asks to approve `user_code`.
fn approval_url(admin_url: &str, user_code: &str) -> String {
    let base = admin_url.trim_end_matches('/');
    format!("{base}/{APPROVAL_PATH}?user_code={user_code}")
}

/// The request that is waiting with `user_code`, typed as the person typed it.
async fn pending_request(
    db: &sea_orm::DatabaseConnection,
    raw_user_code: &str,
) -> Result<cli_login_request::Model, ApiError> {
    cli_login_request::Entity::find()
        .filter(
            cli_login_request::Column::UserCode
                .eq(oxploy_auth::cli_login::normalize_user_code(raw_user_code)),
        )
        .filter(cli_login_request::Column::Status.eq(PENDING))
        .filter(cli_login_request::Column::ExpiresAt.gt(now()))
        .order_by_desc(cli_login_request::Column::CreatedAt)
        .one(db)
        .await?
        .ok_or_else(|| {
            ApiError::NotFound("no sign-in request is waiting with that code".to_owned())
        })
}

/// The refusal of a request that ran out, was already collected, or never was.
fn ran_out() -> ApiError {
    ApiError::BadRequest(
        "the sign-in request has run out or was already collected: run oxploy login again"
            .to_owned(),
    )
}

/// Answer the CLI that polls with its device code: that nobody has answered,
/// or with the key, once, when the request was approved.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/cli/poll",
    operation_id = "cli_login_poll",
    tag = "cli_login",
    request_body = CliPollRequest,
    responses((status = OK, body = Object)),
)]
pub async fn poll(
    State(state): State<AppState>,
    Json(body): Json<CliPollRequest>,
) -> Result<Json<CliPollResponse>, ApiError> {
    body.validate()?;
    let request = cli_login_request::Entity::find()
        .filter(
            cli_login_request::Column::DeviceCodeHash
                .eq(oxploy_auth::cli_login::hash_device_code(body.device_code.trim())),
        )
        .one(&state.db)
        .await?
        .ok_or_else(ran_out)?;

    match request.status.as_str() {
        _ if request.expires_at <= now() => Err(ran_out()),
        PENDING => Ok(Json(CliPollResponse::Pending)),
        APPROVED => collect(&state.db, request).await.map(Json),
        DENIED => Err(ApiError::Forbidden("the sign-in was denied in the browser".to_owned())),
        _ => Err(ran_out()),
    }
}

/// Hand over the key of an approved request, and mark it collected, in one
/// transaction: a second poll finds it collected and gets nothing.
async fn collect(
    db: &sea_orm::DatabaseConnection,
    request: cli_login_request::Model,
) -> Result<CliPollResponse, ApiError> {
    let txn = db.begin().await?;
    let claimed = cli_login_request::Entity::update_many()
        .col_expr(cli_login_request::Column::Status, Expr::value(CONSUMED))
        .filter(cli_login_request::Column::Id.eq(request.id.as_str()))
        .filter(cli_login_request::Column::Status.eq(APPROVED))
        .exec(&txn)
        .await?
        .rows_affected;
    if claimed != 1 {
        return Err(ran_out());
    }
    let Some(approver) = request.approved_by.clone() else {
        return Err(ApiError::Internal("an approved sign-in request has no approver".to_owned()));
    };
    let scopes = TokenScopes::parse_json(&request.scopes)
        .map_err(|e| ApiError::Internal(format!("a sign-in request holds invalid scopes: {e}")))?
        .into_vec();
    let issued = issue_api_key(
        &txn,
        &approver,
        &CreateApiKeyRequest {
            name: Some(format!("CLI: {}", request.device_name)),
            rate_limit_max: None,
            rate_limit_time_window: None,
            expires_in_days: request.expires_in_days,
            scopes: Some(scopes),
            project_ids: None,
            service_ids: None,
        },
    )
    .await?;
    cli_login_request::Entity::update_many()
        .col_expr(cli_login_request::Column::ApiKeyId, Expr::value(issued.id.clone()))
        .filter(cli_login_request::Column::Id.eq(request.id.as_str()))
        .exec(&txn)
        .await?;
    txn.commit().await?;

    Ok(CliPollResponse::Approved {
        key_id: issued.id,
        key: issued.key,
        name: issued.name,
        scopes: issued.scopes,
        expires_at: issued.expires_at,
    })
}

/// What the user code asks for, so the person can see before they approve.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/auth/cli/request",
    operation_id = "cli_login_request",
    tag = "cli_login",
    params(CliUserCodeRequest),
    responses((status = OK, body = CliRequestResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn request(
    _auth: AuthUser,
    State(state): State<AppState>,
    Query(body): Query<CliUserCodeRequest>,
) -> Result<Json<CliRequestResponse>, ApiError> {
    body.validate()?;
    let found = pending_request(&state.db, &body.user_code).await?;
    Ok(Json(CliRequestResponse {
        user_code: oxploy_auth::cli_login::format_user_code(&found.user_code),
        device_name: found.device_name,
        scopes: TokenScopes::parse_json(&found.scopes)
            .map_err(|e| {
                ApiError::Internal(format!("a sign-in request holds invalid scopes: {e}"))
            })?
            .into_vec(),
        expires_in_days: found.expires_in_days,
        client_ip: found.client_ip,
        created_at: found.created_at.to_string(),
        expires_at: found.expires_at.to_string(),
    }))
}

/// Approve the request of `user_code`: the CLI that polls with the matching
/// device code gets a key of the signed-in user.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/cli/approve",
    operation_id = "cli_login_approve",
    tag = "cli_login",
    request_body = CliUserCodeRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn approve(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CliUserCodeRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_root_if_api_key()?;
    crate::routers::api_key::require_api_key_permission(&auth, Action::Create)?;
    body.validate()?;
    let found = pending_request(&state.db, &body.user_code).await?;

    let approved = cli_login_request::Entity::update_many()
        .col_expr(cli_login_request::Column::Status, Expr::value(APPROVED))
        .col_expr(cli_login_request::Column::ApprovedBy, Expr::value(auth.user_id()))
        .filter(cli_login_request::Column::Id.eq(found.id.as_str()))
        .filter(cli_login_request::Column::Status.eq(PENDING))
        .exec(&state.db)
        .await?
        .rows_affected;
    if approved != 1 {
        return Err(ApiError::NotFound("no sign-in request is waiting with that code".to_owned()));
    }
    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "user",
        "auth.cli_login_approve",
        "cli_login_request",
        Some(&found.id),
        Some(&found.device_name),
        found.client_ip.as_deref(),
    )
    .await;

    Ok(Json(serde_json::json!({ "ok": true })))
}

/// Deny the request of `user_code`: the CLI is told and stops.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/cli/deny",
    operation_id = "cli_login_deny",
    tag = "cli_login",
    request_body = CliUserCodeRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn deny(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<CliUserCodeRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.validate()?;
    let found = pending_request(&state.db, &body.user_code).await?;

    let denied = cli_login_request::Entity::update_many()
        .col_expr(cli_login_request::Column::Status, Expr::value(DENIED))
        .filter(cli_login_request::Column::Id.eq(found.id.as_str()))
        .filter(cli_login_request::Column::Status.eq(PENDING))
        .exec(&state.db)
        .await?
        .rows_affected;
    if denied != 1 {
        return Err(ApiError::NotFound("no sign-in request is waiting with that code".to_owned()));
    }
    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "user",
        "auth.cli_login_deny",
        "cli_login_request",
        Some(&found.id),
        Some(&found.device_name),
        None,
    )
    .await;

    Ok(Json(serde_json::json!({ "ok": true })))
}
