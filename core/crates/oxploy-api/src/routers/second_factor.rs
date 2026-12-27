//! The second factor of an account and the instance rule that asks for one.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Json, extract::State};
use garde::Validate;
use oxploy_auth::{AccountLockout, PENDING_SIGN_IN_SECS, PendingSignIn};
use oxploy_infra::db::entities::{user, web_server_settings};
use oxploy_infra::db::services::auth as auth_service;
use sea_orm::{
    ActiveModelTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Set, Statement,
};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::admin::{create_full_session, record_auth_audit, user_agent};
use crate::state::AppState;

const PENDING_COOKIE: &str = "__Host-oxploy_2fa";

/// Who the instance requires to hold a second factor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum MfaRequirement {
    /// Nobody has to enrol.
    Off,
    /// Instance administrators.
    Admins,
    /// Every account.
    Everyone,
}

impl MfaRequirement {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Admins => "admins",
            Self::Everyone => "everyone",
        }
    }

    pub(crate) fn applies_to(self, role: &str) -> bool {
        match self {
            Self::Off => false,
            Self::Admins => role == "admin",
            Self::Everyone => true,
        }
    }
}

pub(crate) async fn mfa_requirement(db: &DatabaseConnection) -> Result<MfaRequirement, DbErr> {
    let row = db
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT mfa_requirement FROM web_server_settings WHERE id = 'default'",
        ))
        .await?;
    let stored: Option<String> = row.map(|row| row.try_get("", "mfa_requirement")).transpose()?;
    Ok(match stored.as_deref() {
        None | Some("off") => MfaRequirement::Off,
        Some("admins") => MfaRequirement::Admins,
        Some(_) => MfaRequirement::Everyone,
    })
}

pub(crate) async fn must_enroll(
    db: &DatabaseConnection,
    user: &user::Model,
) -> Result<bool, DbErr> {
    if user.two_factor_enabled == Some(true) {
        return Ok(false);
    }
    Ok(mfa_requirement(db).await?.applies_to(&user.role))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    Password,
    OAuth,
    Sso,
}

impl Method {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::OAuth => "oauth",
            Self::Sso => "sso",
        }
    }
}

pub(crate) enum SignIn {
    Session(HeaderValue),
    SecondFactor(HeaderValue),
}

pub(crate) async fn complete_sign_in(
    state: &AppState,
    headers: &HeaderMap,
    ip: Option<String>,
    user: &user::Model,
    method: Method,
    organization_id: Option<String>,
) -> Result<SignIn, ApiError> {
    if user.two_factor_enabled == Some(true)
        && auth_service::find_two_factor_by_user(&state.db, &user.id).await?.is_some()
    {
        let pending = PendingSignIn::new(user.id.clone(), method.as_str(), organization_id);
        let token = oxploy_auth::sign_pending(&pending);
        return Ok(SignIn::SecondFactor(cookie(
            PENDING_COOKIE,
            &token,
            PENDING_SIGN_IN_SECS,
            "Lax",
        )?));
    }
    let (token, _expires_at) =
        create_full_session(&state.db, &user.id, ip, user_agent(headers), None, organization_id)
            .await?;
    Ok(SignIn::Session(session_cookie(&token)?))
}

pub(crate) fn session_cookie(token: &str) -> Result<HeaderValue, ApiError> {
    header_value(&oxploy_auth::create_session_cookie(token).to_string())
}

pub(crate) fn pending_sign_in(headers: &HeaderMap) -> Option<PendingSignIn> {
    oxploy_auth::verify_pending(cookie_value(headers, PENDING_COOKIE)?).ok()
}

pub(crate) fn clear_pending_cookie() -> Result<HeaderValue, ApiError> {
    cookie(PENDING_COOKIE, "", 0, "Lax")
}

fn header_value(value: &str) -> Result<HeaderValue, ApiError> {
    value.parse().map_err(|_| ApiError::Internal("cookie parse".into()))
}

fn cookie(name: &str, value: &str, max_age: i64, same_site: &str) -> Result<HeaderValue, ApiError> {
    header_value(&format!(
        "{name}={value}; Path=/; Max-Age={max_age}; Secure; HttpOnly; SameSite={same_site}"
    ))
}

fn cookie_value<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(name)?.strip_prefix('='))
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Flow {
    Redirect,
    SamlPost,
}

impl Flow {
    fn cookie_name(self, nonce: &str) -> String {
        let tag: String = nonce.chars().take(16).collect();
        match self {
            Self::Redirect => format!("__Host-oxploy_flow_{tag}"),
            Self::SamlPost => format!("__Host-oxploy_saml_{tag}"),
        }
    }

    const fn same_site(self) -> &'static str {
        match self {
            Self::Redirect => "Lax",
            Self::SamlPost => "None",
        }
    }

    pub(crate) fn start(self, nonce: &str) -> Result<HeaderValue, ApiError> {
        cookie(
            &self.cookie_name(nonce),
            nonce,
            oxploy_auth::sso_state::STATE_MAX_AGE_SECS,
            self.same_site(),
        )
    }

    pub(crate) fn verify(self, headers: &HeaderMap, nonce: &str) -> Result<(), ApiError> {
        if cookie_value(headers, &self.cookie_name(nonce)) == Some(nonce) {
            Ok(())
        } else {
            Err(ApiError::BadRequest("this sign-in was not started in this browser".into()))
        }
    }

    pub(crate) fn finish(self, nonce: &str) -> Result<HeaderValue, ApiError> {
        cookie(&self.cookie_name(nonce), "", 0, self.same_site())
    }
}

static ATTEMPTS: LazyLock<Mutex<HashMap<String, AccountLockout>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone, Copy)]
pub(crate) enum Secret {
    Password,
    Code,
}

fn attempt_key(secret: Secret, user_id: &str) -> String {
    match secret {
        Secret::Password => format!("password:{user_id}"),
        Secret::Code => format!("code:{user_id}"),
    }
}

pub(crate) fn begin_attempt(secret: Secret, user_id: &str) -> Result<(), ApiError> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let allowed = {
        let mut attempts = ATTEMPTS.lock().unwrap_or_else(PoisonError::into_inner);
        let lockout = attempts.entry(attempt_key(secret, user_id)).or_default();
        let allowed = lockout.check(now).is_ok();
        if allowed {
            lockout.record_failure(now);
        }
        drop(attempts);
        allowed
    };
    if allowed {
        Ok(())
    } else {
        Err(ApiError::TooManyRequests("too many wrong attempts, try again in 15 minutes".into()))
    }
}

pub(crate) fn attempt_succeeded(secret: Secret, user_id: &str) {
    ATTEMPTS.lock().unwrap_or_else(PoisonError::into_inner).remove(&attempt_key(secret, user_id));
}

pub(crate) fn check_password(user_id: &str, password: &str, hash: &str) -> Result<bool, ApiError> {
    begin_attempt(Secret::Password, user_id)?;
    let valid = oxploy_auth::verify_password(password, hash).unwrap_or(false);
    if valid {
        attempt_succeeded(Secret::Password, user_id);
    }
    Ok(valid)
}

pub(crate) fn second_factor_response(
    state: &AppState,
    headers: &HeaderMap,
    pending: HeaderValue,
) -> Response {
    let browser = headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|accept| accept.contains("text/html"));
    let mut response = if browser {
        Redirect::to(&format!(
            "{}/#/?second_factor=1",
            state.config.admin_url().trim_end_matches('/')
        ))
        .into_response()
    } else {
        Json(serde_json::json!({"ok": true, "mfa_required": true})).into_response()
    };
    response.headers_mut().append(header::SET_COOKIE, pending);
    response
}

/// The second-factor rule of the instance.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct MfaSettingsRequest {
    /// Who has to hold a second factor.
    #[garde(skip)]
    /// Who has to use a second factor.
    pub requirement: MfaRequirement,
}

/// The second-factor rule of the instance.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct MfaSettingsResponse {
    /// Who has to use a second factor.
    pub requirement: MfaRequirement,
}

/// Who has to hold a second factor.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/mfa",
    operation_id = "second_factor_get_mfa_settings",
    tag = "second_factor",
    responses((status = OK, body = MfaSettingsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_mfa_settings(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<MfaSettingsResponse>, ApiError> {
    auth.require_admin_read()?;
    Ok(Json(MfaSettingsResponse { requirement: mfa_requirement(&state.db).await? }))
}

/// Set who has to hold a second factor (instance administrator only).
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/settings/mfa",
    operation_id = "second_factor_set_mfa_settings",
    tag = "second_factor",
    request_body = MfaSettingsRequest,
    responses((status = OK, body = MfaSettingsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_mfa_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<MfaSettingsRequest>,
) -> Result<Json<MfaSettingsResponse>, ApiError> {
    auth.require_platform_admin()?;
    if body.requirement != MfaRequirement::Off {
        let caller = auth_service::find_user_by_id(&state.db, &auth.user_id())
            .await?
            .ok_or(ApiError::Unauthorized)?;
        if caller.two_factor_enabled != Some(true) {
            return Err(ApiError::Conflict(
                "enrol a second factor on your own account before requiring one".into(),
            ));
        }
    }
    if oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .is_none()
    {
        web_server_settings::ActiveModel { id: Set("default".to_owned()), ..Default::default() }
            .insert(&state.db)
            .await?;
    }
    state
        .db
        .execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "UPDATE web_server_settings SET mfa_requirement = $1 WHERE id = 'default'",
            [body.requirement.as_str().into()],
        ))
        .await?;
    record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "settings.mfa_requirement",
        "settings",
        Some("default"),
        None,
        Some(body.requirement.as_str()),
    )
    .await;
    Ok(Json(MfaSettingsResponse { requirement: body.requirement }))
}
