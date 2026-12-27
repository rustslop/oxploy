//! WebAuthn passkey endpoints: register, sign in, list, rename, and remove (IAM-021, P14.S08).

#![allow(missing_docs)]

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::Utc;
use garde::Validate;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect, Set, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use oxploy_auth::passkey::{
    CreationChallengeResponse, Passkey, PasskeyAuthentication, PasskeyRegistration,
    PublicKeyCredential, RegisterPublicKeyCredential, RequestChallengeResponse, Webauthn,
    build_webauthn, deserialize_passkey, encode_credential_id, passkey_metadata, serialize_passkey,
    user_id_to_uuid,
};
use oxploy_infra::db::entities::{account, passkey, passkey_challenge, user};
use oxploy_infra::db::services::auth as auth_service;

use crate::error::ApiError;
use crate::extractors::{AuthUser, ClientIp};
use crate::routers::admin::{create_full_session, record_auth_audit, user_agent};
use crate::routers::auth::{LoginResponse, ensure_not_banned, reject_non_sso_sign_in};
use crate::routers::second_factor::{must_enroll, session_cookie};
use crate::routers::settings::is_passkey_enabled;
use crate::state::AppState;

/// How long a registration or sign-in challenge may be finished after it was issued.
const CHALLENGE_TTL_SECS: i64 = 300;
const KIND_REGISTER: &str = "register";
const KIND_AUTH: &str = "authenticate";

/// Public passkey status response for the login page.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PasskeyStatusResponse {
    pub enabled: bool,
}

/// Passkey metadata returned by list, register, and rename endpoints.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct PasskeyResponse {
    pub id: String,
    pub name: Option<String>,
    pub credential_id: String,
    pub device_type: String,
    pub backed_up: bool,
    pub transports: Option<String>,
    pub created_at: Option<String>,
    pub aaguid: Option<String>,
}

impl From<passkey::Model> for PasskeyResponse {
    fn from(m: passkey::Model) -> Self {
        Self {
            id: m.id,
            name: m.name,
            credential_id: m.credential_id,
            device_type: m.device_type,
            backed_up: m.backed_up,
            transports: m.transports,
            created_at: m.created_at.map(|dt| dt.format("%Y-%m-%dT%H:%M:%SZ").to_string()),
            aaguid: m.aaguid,
        }
    }
}

/// Response from `POST /auth/passkey/register/start`.
#[derive(Debug, Serialize)]
pub struct RegisterStartResponse {
    pub challenge_id: String,
    pub options: CreationChallengeResponse,
}

/// Request body for `POST /auth/passkey/register/finish`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisterFinishRequest {
    pub challenge_id: String,
    pub name: Option<String>,
    pub credential: RegisterPublicKeyCredential,
}

/// Request body for `POST /auth/passkey/login/start`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct LoginStartRequest {
    #[garde(email, length(min = 1, max = 255))]
    pub email: String,
}

/// Response from `POST /auth/passkey/login/start`.
#[derive(Debug, Serialize)]
pub struct LoginStartResponse {
    pub challenge_id: String,
    pub options: RequestChallengeResponse,
}

/// Request body for `POST /auth/passkey/login/finish`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginFinishRequest {
    pub challenge_id: String,
    pub credential: PublicKeyCredential,
}

/// Request body for `PATCH /users/me/passkeys/{id}`.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RenamePasskeyRequest {
    #[garde(length(min = 1, max = 255))]
    pub name: String,
}

async fn require_passkeys_enabled(state: &AppState) -> Result<(), ApiError> {
    if !is_passkey_enabled(&state.db).await? {
        return Err(ApiError::Forbidden("passkeys are disabled on this instance".into()));
    }
    Ok(())
}

fn webauthn_for_state(state: &AppState) -> Result<Webauthn, ApiError> {
    build_webauthn(state.config.admin_url(), "Oxploy").map_err(ApiError::Internal)
}

async fn store_challenge(
    state: &AppState,
    kind: &str,
    user_id: Option<String>,
    state_json: String,
) -> Result<String, ApiError> {
    let now = Utc::now().naive_utc();
    let challenge_id = ulid::Ulid::new().to_string();

    passkey_challenge::Entity::delete_many()
        .filter(passkey_challenge::Column::ExpiresAt.lt(now))
        .exec(&state.db)
        .await?;

    passkey_challenge::ActiveModel {
        id: Set(challenge_id.clone()),
        kind: Set(kind.to_owned()),
        user_id: Set(user_id),
        state_json: Set(state_json),
        expires_at: Set(now + chrono::Duration::seconds(CHALLENGE_TTL_SECS)),
        created_at: Set(now),
    }
    .insert(&state.db)
    .await?;
    Ok(challenge_id)
}

/// Take a challenge out of the store so that it can be used once only: the
/// row is locked and deleted in one transaction, so two requests finishing
/// the same challenge cannot both read it.
async fn consume_challenge(
    state: &AppState,
    challenge_id: &str,
) -> Result<passkey_challenge::Model, ApiError> {
    let txn = state.db.begin().await?;
    let row = passkey_challenge::Entity::find_by_id(challenge_id)
        .lock_exclusive()
        .one(&txn)
        .await?
        .ok_or_else(|| ApiError::BadRequest("invalid or expired passkey challenge".into()))?;
    passkey_challenge::Entity::delete_by_id(challenge_id).exec(&txn).await?;
    txn.commit().await?;

    if row.expires_at < Utc::now().naive_utc() {
        return Err(ApiError::BadRequest("passkey challenge has expired".into()));
    }
    Ok(row)
}

async fn passkeys_of(
    db: &sea_orm::DatabaseConnection,
    user_id: &str,
) -> Result<Vec<Passkey>, ApiError> {
    let rows = passkey::Entity::find().filter(passkey::Column::UserId.eq(user_id)).all(db).await?;
    Ok(rows.iter().filter_map(|r| deserialize_passkey(&r.public_key).ok()).collect())
}

/// Public check whether passkeys are enabled on this instance.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/auth/passkey/status",
    operation_id = "passkey_passkey_status",
    tag = "passkey",
    responses((status = OK, body = PasskeyStatusResponse)),
)]
pub async fn passkey_status(
    State(state): State<AppState>,
) -> Result<Json<PasskeyStatusResponse>, ApiError> {
    let enabled = is_passkey_enabled(&state.db).await?;
    Ok(Json(PasskeyStatusResponse { enabled }))
}

/// Begin WebAuthn passkey registration for the authenticated user.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/passkey/register/start",
    operation_id = "passkey_register_start",
    tag = "passkey",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn register_start(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<RegisterStartResponse>, ApiError> {
    require_passkeys_enabled(&state).await?;
    let webauthn = webauthn_for_state(&state)?;

    let user_id = auth.user_id();
    let user_model =
        user::Entity::find_by_id(&user_id).one(&state.db).await?.ok_or(ApiError::Unauthorized)?;

    let exclude_ids: Vec<_> = passkeys_of(&state.db, &user_id)
        .await?
        .into_iter()
        .map(|pk| pk.cred_id().clone())
        .collect();

    let full_name = format!("{} {}", user_model.first_name.trim(), user_model.last_name.trim());
    let display_name =
        if full_name.trim().is_empty() { &user_model.email } else { full_name.trim() };

    let (options, reg_state) = webauthn
        .start_passkey_registration(
            user_id_to_uuid(&user_model.id),
            &user_model.email,
            display_name,
            if exclude_ids.is_empty() { None } else { Some(exclude_ids) },
        )
        .map_err(|err| {
            ApiError::Internal(format!("failed to start passkey registration: {err}"))
        })?;

    let state_json = serde_json::to_string(&reg_state).map_err(|err| {
        ApiError::Internal(format!("failed to serialize registration state: {err}"))
    })?;

    let challenge_id = store_challenge(&state, KIND_REGISTER, Some(user_id), state_json).await?;

    Ok(Json(RegisterStartResponse { challenge_id, options }))
}

/// Finish WebAuthn passkey registration and persist the new credential.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/passkey/register/finish",
    operation_id = "passkey_register_finish",
    tag = "passkey",
    request_body = Object,
    responses((status = CREATED, body = PasskeyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn register_finish(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<RegisterFinishRequest>,
) -> Result<(StatusCode, Json<PasskeyResponse>), ApiError> {
    require_passkeys_enabled(&state).await?;
    let webauthn = webauthn_for_state(&state)?;

    let user_id = auth.user_id();
    let challenge = consume_challenge(&state, &body.challenge_id).await?;
    if challenge.kind != KIND_REGISTER || challenge.user_id.as_deref() != Some(user_id.as_str()) {
        return Err(ApiError::BadRequest("passkey challenge does not match this user".into()));
    }

    let reg_state: PasskeyRegistration = serde_json::from_str(&challenge.state_json)
        .map_err(|err| ApiError::Internal(format!("corrupt registration state: {err}")))?;

    let pk = webauthn
        .finish_passkey_registration(&body.credential, &reg_state)
        .map_err(|err| ApiError::BadRequest(format!("passkey registration failed: {err}")))?;

    let credential_id = encode_credential_id(pk.cred_id().as_ref());
    let taken = passkey::Entity::find()
        .filter(passkey::Column::CredentialId.eq(&credential_id))
        .count(&state.db)
        .await?;
    if taken > 0 {
        return Err(ApiError::Conflict("this passkey is already registered to an account".into()));
    }

    let metadata = passkey_metadata(&pk);
    let public_key = serialize_passkey(&pk).map_err(ApiError::Internal)?;
    let name = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| "Passkey".to_owned(), |s| s.chars().take(255).collect::<String>());

    let id = ulid::Ulid::new().to_string();
    let created = passkey::ActiveModel {
        id: Set(id.clone()),
        name: Set(Some(name)),
        public_key: Set(public_key),
        user_id: Set(user_id.clone()),
        credential_id: Set(credential_id),
        counter: Set(i32::try_from(metadata.counter).unwrap_or(i32::MAX)),
        device_type: Set(metadata.device_type.to_owned()),
        backed_up: Set(metadata.backed_up),
        transports: Set(metadata.transports),
        created_at: Set(Some(Utc::now().naive_utc())),
        aaguid: Set(metadata.aaguid),
    }
    .insert(&state.db)
    .await?;

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&user_id),
        "",
        "",
        "auth.passkey.register",
        "passkey",
        Some(&id),
        None,
        None,
    )
    .await;

    Ok((StatusCode::CREATED, Json(PasskeyResponse::from(created))))
}

/// Begin WebAuthn passkey sign-in for the account of `email`.
///
/// An account that does not exist and an account without a usable passkey
/// get the same challenge as each other, one that lists no credential and can
/// never be finished, so the answer does not say which emails are registered.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/passkey/login/start",
    operation_id = "passkey_login_start",
    tag = "passkey",
    request_body = LoginStartRequest,
    responses((status = OK, body = Object)),
)]
pub async fn login_start(
    State(state): State<AppState>,
    Json(body): Json<LoginStartRequest>,
) -> Result<Json<LoginStartResponse>, ApiError> {
    body.validate()?;
    require_passkeys_enabled(&state).await?;
    reject_non_sso_sign_in(&state, "passkey").await?;
    let webauthn = webauthn_for_state(&state)?;

    let (user_id, passkeys) =
        match auth_service::find_user_by_email(&state.db, body.email.trim()).await? {
            Some(user_model) => {
                let passkeys = passkeys_of(&state.db, &user_model.id).await?;
                (user_model.id, passkeys)
            }
            None => (String::new(), Vec::new()),
        };
    let user_id = (!passkeys.is_empty()).then_some(user_id);

    let (options, auth_state) = webauthn
        .start_passkey_authentication(&passkeys)
        .map_err(|err| ApiError::Internal(format!("failed to start passkey login: {err}")))?;

    let state_json = serde_json::to_string(&auth_state)
        .map_err(|err| ApiError::Internal(format!("failed to serialize auth state: {err}")))?;

    let challenge_id = store_challenge(&state, KIND_AUTH, user_id, state_json).await?;

    Ok(Json(LoginStartResponse { challenge_id, options }))
}

/// Finish WebAuthn passkey sign-in and issue a session cookie.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/passkey/login/finish",
    operation_id = "passkey_login_finish",
    tag = "passkey",
    request_body = Object,
    responses((status = OK, body = LoginResponse)),
)]
pub async fn login_finish(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Json(body): Json<LoginFinishRequest>,
) -> Result<(HeaderMap, Json<LoginResponse>), ApiError> {
    require_passkeys_enabled(&state).await?;
    reject_non_sso_sign_in(&state, "passkey").await?;
    let webauthn = webauthn_for_state(&state)?;

    let challenge = consume_challenge(&state, &body.challenge_id).await?;
    let user_id = challenge.user_id.ok_or(ApiError::Unauthorized)?;
    if challenge.kind != KIND_AUTH {
        return Err(ApiError::BadRequest("invalid passkey challenge kind".into()));
    }

    let auth_state: PasskeyAuthentication = serde_json::from_str(&challenge.state_json)
        .map_err(|err| ApiError::Internal(format!("corrupt auth state: {err}")))?;
    let auth_result = webauthn
        .finish_passkey_authentication(&body.credential, &auth_state)
        .map_err(|_| ApiError::Unauthorized)?;

    let credential_id = encode_credential_id(auth_result.cred_id().as_ref());
    let row = passkey::Entity::find()
        .filter(passkey::Column::UserId.eq(&user_id))
        .filter(passkey::Column::CredentialId.eq(&credential_id))
        .one(&state.db)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    if auth_result.needs_update() {
        let mut pk = deserialize_passkey(&row.public_key).map_err(ApiError::Internal)?;
        if pk.update_credential(&auth_result) == Some(true) {
            let mut active: passkey::ActiveModel = row.clone().into();
            active.public_key = Set(serialize_passkey(&pk).map_err(ApiError::Internal)?);
            active.counter = Set(i32::try_from(auth_result.counter()).unwrap_or(i32::MAX));
            active.backed_up = Set(auth_result.backup_state());
            active.update(&state.db).await?;
        }
    }

    let user_model = user::Entity::find_by_id(&row.user_id)
        .one(&state.db)
        .await?
        .ok_or(ApiError::Unauthorized)?;

    ensure_not_banned(&user_model)?;

    let (token, _expires_at) = create_full_session(
        &state.db,
        &user_model.id,
        ClientIp(ip).text(),
        user_agent(&headers),
        None,
        None,
    )
    .await?;

    record_auth_audit(
        &state.db,
        None,
        Some(&user_model.id),
        &user_model.email,
        &user_model.role,
        "auth.passkey.login",
        "user",
        Some(&user_model.id),
        None,
        None,
    )
    .await;

    let mut out = HeaderMap::new();
    out.insert(axum::http::header::SET_COOKIE, session_cookie(&token)?);
    Ok((
        out,
        Json(LoginResponse {
            mfa_required: false,
            force_password_reset: user_model.force_password_reset,
            mfa_enrollment_required: must_enroll(&state.db, &user_model).await?,
        }),
    ))
}

/// List the passkeys registered to the authenticated user.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/users/me/passkeys",
    operation_id = "passkey_list_passkeys",
    tag = "passkey",
    responses((status = OK, body = Vec<PasskeyResponse>)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_passkeys(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Vec<PasskeyResponse>>, ApiError> {
    let rows = passkey::Entity::find()
        .filter(passkey::Column::UserId.eq(auth.user_id()))
        .order_by_desc(passkey::Column::CreatedAt)
        .all(&state.db)
        .await?;

    Ok(Json(rows.into_iter().map(PasskeyResponse::from).collect()))
}

/// Rename one of the authenticated user's passkeys.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/users/me/passkeys/{id}",
    operation_id = "passkey_rename_passkey",
    tag = "passkey",
    params(("id" = String, Path)),
    request_body = RenamePasskeyRequest,
    responses((status = OK, body = PasskeyResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn rename_passkey(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RenamePasskeyRequest>,
) -> Result<Json<PasskeyResponse>, ApiError> {
    require_passkeys_enabled(&state).await?;
    body.validate()?;

    let trimmed = body.name.trim();
    if trimmed.is_empty() {
        return Err(ApiError::BadRequest("passkey name cannot be empty".into()));
    }

    let existing = passkey::Entity::find_by_id(&id)
        .filter(passkey::Column::UserId.eq(auth.user_id()))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("passkey not found".into()))?;

    let mut active: passkey::ActiveModel = existing.into();
    active.name = Set(Some(trimmed.to_owned()));
    let updated = active.update(&state.db).await?;

    Ok(Json(PasskeyResponse::from(updated)))
}

/// Remove one of the authenticated user's passkeys.
///
/// Refused with `409 Conflict` while the passkey is the user's last way in:
/// no other passkey, no account with a password, and no linked provider.
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/users/me/passkeys/{id}",
    operation_id = "passkey_delete_passkey",
    tag = "passkey",
    params(("id" = String, Path)),
    responses((status = OK)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_passkey(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_passkeys_enabled(&state).await?;
    let user_id = auth.user_id();

    let existing = passkey::Entity::find_by_id(&id)
        .filter(passkey::Column::UserId.eq(&user_id))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("passkey not found".into()))?;

    let passkey_count = passkey::Entity::find()
        .filter(passkey::Column::UserId.eq(&user_id))
        .count(&state.db)
        .await?;

    if passkey_count <= 1 {
        let password_account =
            auth_service::find_credentials_account_by_user(&state.db, &user_id).await?;
        let has_password = password_account
            .as_ref()
            .is_some_and(|a| a.password.as_deref().is_some_and(|p| !p.trim().is_empty()));
        let account_rows = account::Entity::find()
            .filter(account::Column::UserId.eq(&user_id))
            .count(&state.db)
            .await?;
        let has_linked_provider = account_rows > u64::from(password_account.is_some());

        if !has_password && !has_linked_provider {
            return Err(ApiError::Conflict(
                "cannot remove your last sign-in method; add a password, a linked provider, or another passkey first"
                    .into(),
            ));
        }
    }

    passkey::Entity::delete_by_id(&existing.id).exec(&state.db).await?;

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&user_id),
        "",
        "",
        "auth.passkey.delete",
        "passkey",
        Some(&existing.id),
        None,
        None,
    )
    .await;

    Ok(StatusCode::NO_CONTENT)
}
