//! Step-up confirmation: a session proves again with its password or a 2FA
//! code before it destroys something (IAM-035).

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::second_factor::{Secret, attempt_succeeded, begin_attempt, check_password};
use crate::state::AppState;
use axum::{Json, extract::State};
use garde::Validate;
use oxploy_auth::step_up::StepUpGrant;
use oxploy_domain::step_up::STEP_UP_GRANT_SECS;
use oxploy_infra::db::entities::step_up_grant;
use oxploy_infra::db::services::auth as auth_service;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::Deserialize;
use tracing::instrument;

/// What `POST /auth/step-up` is sent: a password or a 2FA code.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct StepUpRequest {
    /// The password of the signed-in user.
    #[garde(length(min = 1, max = 128))]
    pub password: Option<String>,
    /// A current TOTP code of the signed-in user.
    #[garde(length(min = 6, max = 8))]
    pub code: Option<String>,
}

/// Confirm the signed-in user again and answer a grant.
///
/// The proof is the password or a 2FA code, and the grant lets the
/// destructive requests of the user through for a few minutes. An account
/// with neither, such as one that signs in with a passkey only, cannot
/// confirm.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/auth/step-up",
    operation_id = "step_up_step_up",
    tag = "step_up",
    request_body = StepUpRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn step_up(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<StepUpRequest>,
) -> Result<Json<StepUpGrant>, ApiError> {
    body.validate()?;
    let user_id = auth.user_id();

    let proved = if let Some(password) = body.password.as_deref() {
        let account = auth_service::find_credentials_account_by_user(&state.db, &user_id)
            .await?
            .ok_or(ApiError::Unauthorized)?;
        match account.password {
            Some(hash) => check_password(&user_id, password, &hash)?,
            None => false,
        }
    } else if let Some(code) = body.code.as_deref() {
        let factor = auth_service::find_two_factor_by_user(&state.db, &user_id)
            .await?
            .ok_or(ApiError::Unauthorized)?;
        // Open the sealed TOTP seed first (legacy plaintext passes through).
        begin_attempt(Secret::Code, &user_id)?;
        let valid = crate::crypto::decrypt_value(state.encryption_key.as_deref(), &factor.secret)
            .is_ok_and(|secret| oxploy_auth::verify_totp(&secret, code).unwrap_or(false));
        if valid {
            attempt_succeeded(Secret::Code, &user_id);
        }
        valid
    } else {
        return Err(ApiError::Forbidden(
            "send a password or a 2FA code to confirm with".to_owned(),
        ));
    };
    if !proved {
        return Err(ApiError::Forbidden("the password or the 2FA code is wrong".to_owned()));
    }

    let now = chrono::Utc::now().naive_utc();
    // The grants that ran out are dropped as a new one is made.
    step_up_grant::Entity::delete_many()
        .filter(step_up_grant::Column::ExpiresAt.lt(now))
        .exec(&state.db)
        .await?;
    let grant = oxploy_auth::step_up::generate_grant()
        .map_err(|e| ApiError::Internal(format!("failed to generate a step-up grant: {e}")))?;
    step_up_grant::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        user_id: Set(user_id),
        token_hash: Set(oxploy_auth::step_up::hash_grant(&grant)),
        expires_at: Set(now + chrono::TimeDelta::seconds(STEP_UP_GRANT_SECS)),
        created_at: Set(now),
    }
    .insert(&state.db)
    .await?;

    Ok(Json(StepUpGrant { grant, expires_in: STEP_UP_GRANT_SECS }))
}

/// Request body for the instance-wide step-up toggle.
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct StepUpToggleRequest {
    /// Whether destructive requests need the confirmation from now on.
    #[garde(skip)]
    pub enabled: bool,
}

/// Whether destructive requests need a step-up confirmation: `false` until an
/// administrator turns it on.
pub(crate) async fn is_step_up_required(
    db: &sea_orm::DatabaseConnection,
) -> Result<bool, ApiError> {
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(db, "default").await?;
    Ok(settings.is_some_and(|s| s.is_step_up_required))
}

/// Return whether the step-up confirmation is on.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/step-up",
    operation_id = "step_up_get_step_up_settings",
    tag = "step_up",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_step_up_settings(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin_read()?;
    let enabled = is_step_up_required(&state.db).await?;
    Ok(Json(serde_json::json!({
        "enabled": enabled,
        "is_step_up_required": enabled,
    })))
}

/// Turn the step-up confirmation on or off (administrator only).
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/settings/step-up",
    operation_id = "step_up_set_step_up_settings",
    tag = "step_up",
    request_body = StepUpToggleRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_step_up_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<StepUpToggleRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    body.validate()?;

    use oxploy_infra::db::entities::web_server_settings;
    use sea_orm::ActiveModelTrait;

    let existing =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let creating = existing.is_none();
    let mut active: web_server_settings::ActiveModel = match existing {
        Some(model) => model.into(),
        None => {
            web_server_settings::ActiveModel { id: Set("default".to_owned()), ..Default::default() }
        }
    };
    active.is_step_up_required = Set(body.enabled);
    if creating {
        active.insert(&state.db).await?;
    } else {
        active.update(&state.db).await?;
    }

    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "settings.step_up_required",
        "settings",
        Some("default"),
        None,
        Some(if body.enabled { "true" } else { "false" }),
    )
    .await;

    Ok(Json(serde_json::json!({
        "ok": true,
        "enabled": body.enabled,
        "is_step_up_required": body.enabled,
    })))
}
