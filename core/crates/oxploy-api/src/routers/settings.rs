//! Platform settings endpoints.

#![allow(missing_docs)]
use std::collections::HashMap;

use crate::error::{ApiError, traefik_required_error};
use crate::extractors::AuthUser;
use crate::routers::docker::ServerQuery;
use crate::state::AppState;
use axum::{
    Json,
    extract::{Query, State},
};
use garde::Validate;
use oxploy_domain::managed_dns::ManagedDns;
use oxploy_infra::db::entities::server_traffic;
use oxploy_infra::db::services::infra::page_offset;
use oxploy_jobs::proxy_routes::{access_log_on as site_logs_on, proxy_type_for_server};
use oxploy_jobs::traffic::{
    AccessLogChange, LOCAL_SERVER, access_log_on, has_access_log, reload_proxy, set_access_log,
    set_site_logs, traefik_config_path,
};
use oxploy_monitoring::traffic::IpMode;
use oxploy_proxy::ProxyType;
use sea_orm::{ConnectionTrait, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

/// Response for platform settings.
#[derive(Debug, Serialize, utoipa::ToSchema)]
#[schema(as = PlatformSettingsResponse)]
pub struct SettingsResponse {
    pub server_ip: Option<String>,
    pub host: Option<String>,
    pub https: bool,
    pub lets_encrypt_email: Option<String>,
    pub enable_docker_cleanup: bool,
    pub traefik_dashboard: Option<bool>,
    /// Instance timezone (IANA name) used by cron and display; defaults to
    /// UTC when unset (PLT-019).
    pub instance_timezone: String,
    /// Explicit admin opt-in allowing privileged custom Docker run options such
    /// as `--privileged`, `--device`, host namespaces, or dangerous capabilities
    /// (RUN-026).
    pub allow_privileged_container_options: bool,
    /// Restarts a resource may make on its own before the status poller stops
    /// it and tells the channels. `0` never stops it (RUN-033).
    pub max_restart_count: i32,
    /// Largest archive an application upload accepts, in MiB (SRC-006).
    pub max_upload_size_mb: i32,
    /// Number of rollback snapshots retained per application (APP-008).
    pub rollback_retention_count: i32,
    /// Nothing deploys to the host Oxploy itself runs on while this is on: an
    /// application, a compose or a database whose server is the local host is
    /// refused, and what is there already keeps running (SRV-024).
    pub remote_servers_only: bool,
    /// Whether public self-registration is enabled (IAM-026). When false, the
    /// first admin can still register and invitations still succeed.
    pub is_registration_enabled: bool,
    /// Whether WebAuthn passkeys are enabled instance-wide (IAM-021).
    pub is_passkey_enabled: bool,
    /// Optional list of IP addresses or CIDR ranges allowed to authenticate
    /// with API tokens (IAM-029). Empty means all addresses are allowed.
    pub api_allowed_ips: Vec<String>,
    /// Why the proxy does not route the panel as these settings have it, when
    /// its routes could not be written again. Left out when they were.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What became of the DNS record of the panel's host at the DNS provider
    /// whose zone covers it, when a request named `host` or `server_ip`
    /// (DOM-022, DNS-010): made, brought to the new address, used, left alone,
    /// or not made and why. Left out when the panel has no host, when no zone
    /// covers it, and on `GET /settings`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub managed_dns: Option<ManagedDns>,
}

/// Request body for updating platform settings.
#[derive(Debug, Deserialize, Validate, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
#[schema(as = PlatformSettingsRequest)]
pub struct UpdateSettingsRequest {
    #[garde(skip)]
    pub registry_url: Option<String>,
    #[garde(skip)]
    pub docker_socket: Option<String>,
    #[garde(skip)]
    pub data_dir: Option<String>,
    #[garde(skip)]
    pub traefik_dashboard: Option<bool>,
    #[garde(skip)]
    pub server_ip: Option<String>,
    #[garde(skip)]
    pub host: Option<String>,
    #[garde(skip)]
    pub https: Option<bool>,
    #[garde(email)]
    pub lets_encrypt_email: Option<String>,
    #[garde(skip)]
    pub enable_docker_cleanup: Option<bool>,
    /// IANA timezone name used by cron and display; validated against the
    /// IANA database so an invalid name is rejected, never stored (PLT-019).
    #[garde(skip)]
    pub instance_timezone: Option<String>,
    /// Explicit admin opt-in allowing privileged custom Docker run options such
    /// as `--privileged` (RUN-026).
    #[garde(skip)]
    #[serde(alias = "allow_privileged_containers")]
    pub allow_privileged_container_options: Option<bool>,
    /// Restarts a resource may make on its own before the poller stops it
    /// (RUN-033). Negative is a 422; `0` turns the limit off.
    #[garde(skip)]
    pub max_restart_count: Option<i32>,
    /// Largest archive an application upload accepts, in MiB; `1` to
    /// `oxploy_infra::upload::MAX_UPLOAD_SIZE_MB_CAP` (SRC-006).
    #[garde(skip)]
    pub max_upload_size_mb: Option<i32>,
    /// Number of rollback snapshots retained per application; `1` to
    /// `oxploy_domain::rollback::MAX_ROLLBACK_RETENTION_COUNT` (APP-008).
    #[garde(skip)]
    pub rollback_retention_count: Option<i32>,
    /// Refuse every deploy to the local host while on (SRV-024).
    #[garde(skip)]
    pub remote_servers_only: Option<bool>,
    /// Toggle public self-registration (IAM-026).
    #[garde(skip)]
    pub is_registration_enabled: Option<bool>,
    /// Toggle WebAuthn passkeys instance-wide (IAM-021).
    #[garde(skip)]
    pub is_passkey_enabled: Option<bool>,
    /// Replace the API token IP allow-list (IAM-029). Each entry must be an
    /// IPv4/IPv6 address or CIDR range; an empty list clears the restriction.
    #[garde(skip)]
    pub api_allowed_ips: Option<Vec<String>>,
}

/// Extract stored `api_allowed_ips` JSON column as `Vec<String>`.
fn parse_stored_api_allowed_ips(saved: Option<&serde_json::Value>) -> Vec<String> {
    saved.and_then(|v| serde_json::from_value::<Vec<String>>(v.clone()).ok()).unwrap_or_default()
}

/// Get platform settings.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings",
    operation_id = "settings_get_settings",
    tag = "settings",
    responses((status = OK, body = SettingsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_settings(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<SettingsResponse>, ApiError> {
    auth.require_admin_read()?;
    crate::tenancy::require_operator(&auth, &state.db).await?;

    let model = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await
        .unwrap_or(None);

    match model {
        Some(m) => Ok(Json(SettingsResponse {
            server_ip: m.server_ip,
            host: m.host,
            https: m.https,
            lets_encrypt_email: m.lets_encrypt_email,
            enable_docker_cleanup: m.enable_docker_cleanup,
            traefik_dashboard: Some(m.traefik_dashboard),
            instance_timezone: effective_instance_timezone(m.instance_timezone.as_deref()),
            allow_privileged_container_options: m.allow_privileged_container_options,
            max_restart_count: m.max_restart_count,
            max_upload_size_mb: m.max_upload_size_mb,
            rollback_retention_count: m.rollback_retention_count,
            remote_servers_only: m.remote_servers_only,
            is_registration_enabled: m.is_registration_enabled,
            is_passkey_enabled: m.is_passkey_enabled,
            api_allowed_ips: parse_stored_api_allowed_ips(m.api_allowed_ips.as_ref()),
            error: None,
            managed_dns: None,
        })),
        None => Ok(Json(SettingsResponse {
            server_ip: None,
            host: None,
            https: false,
            lets_encrypt_email: None,
            enable_docker_cleanup: false,
            traefik_dashboard: None,
            instance_timezone: oxploy_jobs::timezone::DEFAULT_INSTANCE_TIMEZONE.to_owned(),
            allow_privileged_container_options: false,
            max_restart_count: oxploy_domain::status::DEFAULT_MAX_RESTART_COUNT,
            max_upload_size_mb: oxploy_infra::upload::DEFAULT_MAX_UPLOAD_SIZE_MB,
            rollback_retention_count: oxploy_domain::rollback::DEFAULT_ROLLBACK_RETENTION_COUNT,
            remote_servers_only: false,
            is_registration_enabled: true,
            is_passkey_enabled: true,
            api_allowed_ips: Vec::new(),
            error: None,
            managed_dns: None,
        })),
    }
}

/// Effective instance timezone name for responses: the stored value, or the
/// UTC default when the column is NULL/blank (PLT-019).
fn effective_instance_timezone(stored: Option<&str>) -> String {
    stored
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(oxploy_jobs::timezone::DEFAULT_INSTANCE_TIMEZONE)
        .to_owned()
}

/// Update platform settings.
#[instrument(skip_all)]
#[utoipa::path(
    patch,
    path = "/settings",
    operation_id = "settings_update_settings",
    tag = "settings",
    request_body = UpdateSettingsRequest,
    responses((status = OK, body = SettingsResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateSettingsRequest>,
) -> Result<Json<SettingsResponse>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;

    body.validate()?;

    // Validate the timezone before touching the row: an invalid name must be
    // a 422, never a stored value the scheduler silently ignores (PLT-019).
    let instance_timezone = body
        .instance_timezone
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| {
            oxploy_jobs::timezone::parse_timezone(name).map(|_| name.to_owned()).map_err(|reason| {
                ApiError::Validation {
                    fields: std::iter::once(("instance_timezone".to_owned(), vec![reason]))
                        .into_iter()
                        .collect(),
                }
            })
        })
        .transpose()?;

    if body.max_restart_count.is_some_and(|limit| limit < 0) {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "max_restart_count".to_owned(),
                vec!["must be 0 or more; 0 turns the restart limit off".to_owned()],
            ))
            .collect(),
        });
    }

    if body
        .max_upload_size_mb
        .is_some_and(|size| !(1..=oxploy_infra::upload::MAX_UPLOAD_SIZE_MB_CAP).contains(&size))
    {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "max_upload_size_mb".to_owned(),
                vec![format!(
                    "must be between 1 and {} MiB",
                    oxploy_infra::upload::MAX_UPLOAD_SIZE_MB_CAP
                )],
            ))
            .collect(),
        });
    }

    if body.rollback_retention_count.is_some_and(|count| {
        !(1..=oxploy_domain::rollback::MAX_ROLLBACK_RETENTION_COUNT).contains(&count)
    }) {
        return Err(ApiError::Validation {
            fields: std::iter::once((
                "rollback_retention_count".to_owned(),
                vec![format!(
                    "must be between 1 and {}",
                    oxploy_domain::rollback::MAX_ROLLBACK_RETENTION_COUNT
                )],
            ))
            .collect(),
        });
    }

    let validated_api_allowed_ips = body
        .api_allowed_ips
        .as_deref()
        .map(|entries| {
            oxploy_domain::permissions::validate_ip_allowlist(entries).map_err(|reason| {
                ApiError::Validation {
                    fields: std::iter::once(("api_allowed_ips".to_owned(), vec![reason])).collect(),
                }
            })
        })
        .transpose()?;

    let panel_host = match body.host.as_deref() {
        Some(raw) => Some(super::panel_domain::checked_host(raw)?),
        None => None,
    };
    let panel_changed = panel_host.is_some() || body.https.is_some() || body.server_ip.is_some();

    // Upsert: a fresh instance has no settings row yet, but an admin must be
    // able to save settings without waiting for another flow to create it
    // (same singleton handling as toggle_dashboard).
    let existing =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let creating = existing.is_none();
    let serving = oxploy_jobs::proxy_routes::panel_serving_of(existing.as_ref());
    if panel_changed {
        super::panel_domain::require_caddy_certificate(
            &state.db,
            body.https.unwrap_or(serving.https),
            serving.certificate_type,
            serving.certificate_id.as_deref(),
            "https",
            "name one with certificate_id in POST /settings/panel-domain, or serve the panel over plain HTTP (https false)",
        )
        .await?;
    }
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = match existing {
        Some(model) => model.into(),
        None => oxploy_infra::db::entities::web_server_settings::ActiveModel {
            id: Set("default".to_owned()),
            ..Default::default()
        },
    };
    let server_ip_named = body.server_ip.is_some();
    if let Some(server_ip) = body.server_ip {
        active.server_ip = Set(Some(server_ip));
    }
    if let Some(host) = panel_host.as_deref() {
        active.host = Set(Some(host.to_owned()));
        active.panel_domains = Set(Some(serde_json::json!(
            super::panel_domain::addresses_with_host(serving.addresses, host)
        )));
    }
    if let Some(https) = body.https {
        active.https = Set(https);
    }
    if let Some(lets_encrypt_email) = body.lets_encrypt_email {
        active.lets_encrypt_email = Set(Some(lets_encrypt_email));
    }
    if let Some(enable_docker_cleanup) = body.enable_docker_cleanup {
        active.enable_docker_cleanup = Set(enable_docker_cleanup);
    }
    if let Some(traefik_dashboard) = body.traefik_dashboard {
        active.traefik_dashboard = Set(traefik_dashboard);
    }
    let timezone_in_request = instance_timezone.is_some();
    let cleanup_in_request = body.enable_docker_cleanup.is_some();
    if let Some(instance_timezone) = instance_timezone {
        active.instance_timezone = Set(Some(instance_timezone));
    }
    if let Some(allow_privileged) = body.allow_privileged_container_options {
        active.allow_privileged_container_options = Set(allow_privileged);
    }
    if let Some(max_restart_count) = body.max_restart_count {
        active.max_restart_count = Set(max_restart_count);
    }
    if let Some(max_upload_size_mb) = body.max_upload_size_mb {
        active.max_upload_size_mb = Set(max_upload_size_mb);
    }
    if let Some(rollback_retention_count) = body.rollback_retention_count {
        active.rollback_retention_count = Set(rollback_retention_count);
    }
    if let Some(remote_servers_only) = body.remote_servers_only {
        active.remote_servers_only = Set(remote_servers_only);
    }
    if let Some(is_registration_enabled) = body.is_registration_enabled {
        active.is_registration_enabled = Set(is_registration_enabled);
    }
    if let Some(is_passkey_enabled) = body.is_passkey_enabled {
        active.is_passkey_enabled = Set(is_passkey_enabled);
    }
    if let Some(allowed_ips) = validated_api_allowed_ips {
        active.api_allowed_ips =
            Set(if allowed_ips.is_empty() { None } else { Some(serde_json::json!(allowed_ips)) });
    }

    let updated = if creating {
        use sea_orm::ActiveModelTrait;
        active.insert(&state.db).await?
    } else {
        oxploy_infra::db::services::core::update_web_server_settings(&state.db, active).await?
    };

    // A zone just persisted must reach the live crons in this same request:
    // schedule responses resolve the new zone per request, so leaving the
    // crons on the old registration would diverge displayed and actual fire
    // times until the 15-minute DST watchdog sweeps (final audit fix). The
    // cleanup flag is saved here too, and the same pass retires or registers
    // the `cleanup:{server}` crons as it now stands, so a cleanup turned off
    // does not fire once more before the next sweep (JOB-028).
    if timezone_in_request || cleanup_in_request {
        notify_scheduler_refresh(&state).await;
    }

    // The record is seen to once the row is written, so that it points at the
    // address the request just stored, and before the routes are, which make
    // the proxy ask for a certificate for the host (DOM-022). A request naming
    // `server_ip` alone has a record Oxploy made for the host the panel has
    // brought to the new address (DNS-010). As for a saved domain, the outcome
    // is reported and never fails the request.
    let managed_dns = match (panel_host.is_some() || server_ip_named, updated.host.as_deref()) {
        (true, Some(host)) => super::managed_dns::ensure_panel_record(&state, host).await,
        _ => None,
    };
    let error = if panel_changed {
        super::panel_domain::sync_panel_routes(&state)
            .await
            .err()
            .map(|e| super::panel_domain::reason(&e))
    } else {
        None
    };

    // The records of the saved domains on the local host follow the address
    // too (DNS-011), once the panel's routes are written again.
    if server_ip_named {
        super::managed_dns::follow_server_address(&state, None).await;
    }

    Ok(Json(SettingsResponse {
        server_ip: updated.server_ip,
        host: updated.host,
        https: updated.https,
        lets_encrypt_email: updated.lets_encrypt_email,
        enable_docker_cleanup: updated.enable_docker_cleanup,
        traefik_dashboard: Some(updated.traefik_dashboard),
        instance_timezone: effective_instance_timezone(updated.instance_timezone.as_deref()),
        allow_privileged_container_options: updated.allow_privileged_container_options,
        max_restart_count: updated.max_restart_count,
        max_upload_size_mb: updated.max_upload_size_mb,
        rollback_retention_count: updated.rollback_retention_count,
        remote_servers_only: updated.remote_servers_only,
        is_registration_enabled: updated.is_registration_enabled,
        is_passkey_enabled: updated.is_passkey_enabled,
        api_allowed_ips: parse_stored_api_allowed_ips(updated.api_allowed_ips.as_ref()),
        error,
        managed_dns,
    }))
}

/// Request body for configuring the API token IP allow-list (IAM-029).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ApiIpAllowlistRequest {
    /// IPv4/IPv6 addresses or CIDR ranges allowed to authenticate with API
    /// tokens. An empty list disables the IP restriction.
    #[garde(skip)]
    pub allowed_ips: Vec<String>,
}

/// Get the configured API token IP allow-list (admin read, IAM-029).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/api-ip-allowlist",
    operation_id = "settings_get_api_ip_allowlist",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_api_ip_allowlist(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin_read()?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let allowed = oxploy_infra::db::services::core::load_api_allowed_ips(&state.db).await?;
    Ok(Json(serde_json::json!({
        "allowed_ips": allowed,
        "api_allowed_ips": allowed,
    })))
}

/// Replace the API token IP allow-list (admin-only, IAM-029).
///
/// Validates every IP/CIDR entry before saving. An empty list clears the
/// restriction. If an operator locks out API clients with a bad list, the CLI
/// recovery command `oxploy clear-api-ip-allowlist` clears it directly in
/// Postgres.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/settings/api-ip-allowlist",
    operation_id = "settings_set_api_ip_allowlist",
    tag = "settings",
    request_body = ApiIpAllowlistRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_api_ip_allowlist(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ApiIpAllowlistRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    body.validate()?;

    let validated =
        oxploy_domain::permissions::validate_ip_allowlist(&body.allowed_ips).map_err(|reason| {
            ApiError::Validation {
                fields: std::iter::once(("allowed_ips".to_owned(), vec![reason])).collect(),
            }
        })?;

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
    active.api_allowed_ips =
        Set(if validated.is_empty() { None } else { Some(serde_json::json!(validated)) });
    active.updated_at = Set(chrono::Utc::now().naive_utc());
    if creating {
        active.insert(&state.db).await?;
    } else {
        active.update(&state.db).await?;
    }

    let detail = validated.join(",");
    crate::routers::admin::record_auth_audit(
        &state.db,
        None,
        Some(&auth.user_id()),
        "",
        "admin",
        "settings.api_ip_allowlist",
        "settings",
        Some("default"),
        None,
        Some(&detail),
    )
    .await;

    Ok(Json(serde_json::json!({
        "ok": true,
        "allowed_ips": validated,
        "api_allowed_ips": validated,
    })))
}

/// Request body for toggling public registration (IAM-026).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RegistrationToggleRequest {
    #[garde(skip)]
    pub enabled: bool,
}

/// Whether public self-registration is currently enabled (defaults to `true`
/// when no settings row exists yet).
pub(crate) async fn is_registration_enabled(
    db: &sea_orm::DatabaseConnection,
) -> Result<bool, ApiError> {
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(db, "default").await?;
    Ok(settings.is_none_or(|s| s.is_registration_enabled))
}

/// Get the current public registration setting (admin-only).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/registration",
    operation_id = "settings_get_registration_settings",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_registration_settings(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin_read()?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let enabled = is_registration_enabled(&state.db).await?;
    Ok(Json(serde_json::json!({
        "enabled": enabled,
        "is_registration_enabled": enabled,
    })))
}

/// Toggle public self-registration (admin-only, IAM-026).
///
/// When disabled, `POST /auth/register` returns `403 Forbidden` for public
/// signups while first-admin registration (`user_count == 0`) and valid
/// invitations still succeed.
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/settings/registration",
    operation_id = "settings_set_registration_settings",
    tag = "settings",
    request_body = RegistrationToggleRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_registration_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<RegistrationToggleRequest>,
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
    active.is_registration_enabled = Set(body.enabled);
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
        "settings.registration_enabled",
        "settings",
        Some("default"),
        None,
        Some(if body.enabled { "true" } else { "false" }),
    )
    .await;

    Ok(Json(serde_json::json!({
        "ok": true,
        "enabled": body.enabled,
        "is_registration_enabled": body.enabled,
    })))
}

/// Request body for toggling WebAuthn passkeys instance-wide (IAM-021).
#[derive(Debug, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct PasskeyToggleRequest {
    #[garde(skip)]
    pub enabled: bool,
}

/// Return whether WebAuthn passkeys are currently enabled (defaults to `true`
/// when no settings row exists yet).
pub(crate) async fn is_passkey_enabled(db: &sea_orm::DatabaseConnection) -> Result<bool, ApiError> {
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(db, "default").await?;
    Ok(settings.is_none_or(|s| s.is_passkey_enabled))
}

/// Get the current instance-wide passkey toggle (admin-only, IAM-021).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/passkeys",
    operation_id = "settings_get_passkey_settings",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_passkey_settings(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin_read()?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    let enabled = is_passkey_enabled(&state.db).await?;
    Ok(Json(serde_json::json!({
        "enabled": enabled,
        "is_passkey_enabled": enabled,
    })))
}

/// Toggle WebAuthn passkeys instance-wide (admin-only, IAM-021).
#[instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/settings/passkeys",
    operation_id = "settings_set_passkey_settings",
    tag = "settings",
    request_body = PasskeyToggleRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn set_passkey_settings(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<PasskeyToggleRequest>,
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
    active.is_passkey_enabled = Set(body.enabled);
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
        "settings.passkey_enabled",
        "settings",
        Some("default"),
        None,
        Some(if body.enabled { "true" } else { "false" }),
    )
    .await;

    Ok(Json(serde_json::json!({
        "ok": true,
        "enabled": body.enabled,
        "is_passkey_enabled": body.enabled,
    })))
}

/// Converge the live crons on the settings just saved (see
/// [`update_settings`] and [`update_docker_cleanup`]): one pass of the sweep
/// the DST watchdog runs, which re-registers the tz-aware crons under a zone
/// just saved and retires or registers the `cleanup:{server}` crons as the
/// cleanup flag now stands.
///
/// Mirrors the schedule CRUD's notify helpers: the settings row is already
/// saved, so a failed refresh only costs the old registration until the DST
/// watchdog's next sweep — it must never fail the request.
async fn notify_scheduler_refresh(state: &AppState) {
    if let Some(ref scheduler) = state.scheduler
        && let Err(e) = scheduler.refresh_tz_aware_crons().await
    {
        tracing::warn!(
            error = %e,
            "failed to converge the live crons on the saved settings — the DST watchdog will \
             retry"
        );
    }
}

/// Response listing supported build types.
///
/// `unsupported` is always empty: every build type has a builder. It stays in
/// the response for the clients that read it.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct BuildTypesResponse {
    pub supported: Vec<String>,
    pub unsupported: Vec<String>,
}

/// List the build types that have a builder.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/build-types",
    operation_id = "settings_list_build_types",
    tag = "settings",
    responses((status = OK, body = BuildTypesResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn list_build_types(auth: AuthUser) -> Result<Json<BuildTypesResponse>, ApiError> {
    use oxploy_domain::permissions::{Action, ResourceType};
    auth.require_permission(Action::Read, ResourceType::Settings)?;

    let supported = oxploy_jobs::build::supported_build_types()
        .iter()
        .map(|build_type| format!("{build_type:?}"))
        .collect();

    Ok(Json(BuildTypesResponse { supported, unsupported: Vec::new() }))
}

// ---------------------------------------------------------------------------
// Traefik configuration endpoints
// ---------------------------------------------------------------------------

/// Reload the Traefik container.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/reload-traefik",
    operation_id = "settings_reload_traefik",
    tag = "settings",
    params(ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn reload_traefik(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let restart_res = ctx.docker().restart_container(managed_proxy_container_name(), None).await;
    ctx.close().await;
    restart_res.map_err(traefik_required_error)?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "message": "Traefik reloaded"
    })))
}

/// Request body for toggling the Traefik dashboard.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ToggleDashboardRequest {
    pub enabled: bool,
}

/// Enable or disable the Traefik dashboard.
///
/// Persists the preference on the `web_server_settings.traefik_dashboard`
/// column, writes the flag into the Traefik static config (`api.dashboard`)
/// so a restart can actually flip it, then applies by restarting the Traefik
/// container (best-effort — absent Traefik must not lose the setting).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/toggle-dashboard",
    operation_id = "settings_toggle_dashboard",
    tag = "settings",
    request_body = ToggleDashboardRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn toggle_dashboard(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ToggleDashboardRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;

    use oxploy_infra::db::entities::web_server_settings;
    use oxploy_infra::db::services::core::find_web_server_settings;
    use sea_orm::ActiveModelTrait;
    let existing = find_web_server_settings(&state.db, "default")
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load settings: {e}")))?;

    if let Some(row) = existing {
        let mut active: web_server_settings::ActiveModel = row.into();
        active.traefik_dashboard = Set(body.enabled);
        active
            .update(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to persist dashboard state: {e}")))?;
    } else {
        // Singleton row does not exist yet — create it with the
        // conventional id "default" (the column has no server-side
        // default, and every settings handler looks the row up by it).
        let active = web_server_settings::ActiveModel {
            id: Set("default".to_owned()),
            traefik_dashboard: Set(body.enabled),
            ..Default::default()
        };
        active
            .insert(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("failed to persist dashboard state: {e}")))?;
    }

    // Apply step: the dashboard flag lives in Traefik's static config — write
    // it so the restart below actually flips the dashboard (no-op when no
    // static config exists yet, i.e. Traefik not installed).
    let static_config = crate::routers::proxy_sync::traefik_static_config(&state.config.data_dir);
    if let Err(e) = set_dashboard_flag(&static_config, body.enabled) {
        tracing::warn!(error = ?e, "dashboard saved but static config update failed");
    }
    // Restart the container so the static config is re-read. Best-effort —
    // if Traefik is not installed the persisted preference still stands.
    match state.resolve_server(None).await {
        Ok(ctx) => {
            if let Err(e) =
                ctx.docker().restart_container(managed_proxy_container_name(), None).await
            {
                tracing::warn!(error = %e, "dashboard saved but Traefik restart failed");
            }
            ctx.close().await;
        }
        Err(e) => {
            tracing::warn!(error = %e, "dashboard saved but local server resolution failed");
        }
    }

    Ok(Json(serde_json::json!({
        "status": "ok",
        "dashboard": body.enabled
    })))
}

/// Surgically set `api.dashboard` in the Traefik static config YAML.
///
/// Edits the raw YAML tree (same approach as the DNS-01 challenge writer) so
/// unknown/templated fields — entryPoints http3, providers, resolvers — are
/// preserved instead of being normalized away by the typed config model.
/// Missing file → no-op (nothing installed to configure).
///
/// Public: `oxploy-cli serve` re-applies the persisted
/// `web_server_settings.traefik_dashboard` column at boot (defer
/// R-dashboard-startup) so a toggle followed by a restart (or a fresh
/// static config regenerated by self-heal) cannot silently revert the
/// dashboard to the YAML default.
pub fn set_dashboard_flag(path: &std::path::Path, enabled: bool) -> Result<(), ApiError> {
    if !path.exists() {
        return Ok(());
    }
    let raw = std::fs::read_to_string(path)
        .map_err(|e| ApiError::Internal(format!("read traefik.yml: {e}")))?;
    let mut root: serde_yaml::Value = serde_yaml::from_str(&raw)
        .map_err(|e| ApiError::Internal(format!("parse traefik.yml: {e}")))?;

    if let serde_yaml::Value::Mapping(map) = &mut root {
        let api = map
            .entry(serde_yaml::Value::String("api".to_owned()))
            .or_insert_with(|| serde_yaml::Value::Mapping(serde_yaml::Mapping::new()));
        if let serde_yaml::Value::Mapping(api) = api {
            api.insert(
                serde_yaml::Value::String("dashboard".to_owned()),
                serde_yaml::Value::Bool(enabled),
            );
        } else {
            return Err(ApiError::Internal("api block in traefik.yml is not a mapping".into()));
        }
    } else {
        return Err(ApiError::Internal("traefik.yml is not a mapping".into()));
    }

    let yaml = serde_yaml::to_string(&root)
        .map_err(|e| ApiError::Internal(format!("serialize traefik.yml: {e}")))?;
    oxploy_traefik::writer::write_raw_config(path, yaml.as_bytes())
        .map_err(|e| ApiError::Internal(format!("write traefik.yml: {e}")))?;
    Ok(())
}

/// Read the main Traefik configuration file.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/traefik-config",
    operation_id = "settings_read_traefik_config",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    let config = writer
        .load_or_create_config("traefik.yml")
        .map_err(|e| ApiError::Internal(format!("failed to read traefik config: {e}")))?;
    let yaml = serde_yaml::to_string(&config)
        .map_err(|e| ApiError::Internal(format!("failed to serialize traefik config: {e}")))?;
    Ok(Json(serde_json::json!({ "config": yaml })))
}

/// Request body for updating a Traefik configuration.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateTraefikConfigRequest {
    pub config: String,
}

/// Update the main Traefik configuration file.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/traefik-config",
    operation_id = "settings_update_traefik_config",
    tag = "settings",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateTraefikConfigRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    writer
        .write_app_config_raw("traefik", &body.config)
        .map_err(|e| ApiError::Internal(format!("failed to write traefik config: {e}")))?;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// Read the oxploy-specific Traefik configuration file.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/webserver-traefik-config",
    operation_id = "settings_read_webserver_traefik_config",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_webserver_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    let config = writer
        .load_or_create_config("oxploy.yml")
        .map_err(|e| ApiError::Internal(format!("failed to read oxploy traefik config: {e}")))?;
    let yaml = serde_yaml::to_string(&config).map_err(|e| {
        ApiError::Internal(format!("failed to serialize oxploy traefik config: {e}"))
    })?;
    Ok(Json(serde_json::json!({ "config": yaml })))
}

/// Update the oxploy-specific Traefik configuration file.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/webserver-traefik-config",
    operation_id = "settings_update_webserver_traefik_config",
    tag = "settings",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_webserver_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateTraefikConfigRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    writer
        .write_app_config_raw("oxploy", &body.config)
        .map_err(|e| ApiError::Internal(format!("failed to write oxploy traefik config: {e}")))?;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// Read the middleware Traefik configuration file.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/middleware-traefik-config",
    operation_id = "settings_read_middleware_traefik_config",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_middleware_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    let config = writer
        .load_or_create_config("middlewares.yml")
        .map_err(|e| ApiError::Internal(format!("failed to read middleware config: {e}")))?;
    let yaml = serde_yaml::to_string(&config)
        .map_err(|e| ApiError::Internal(format!("failed to serialize middleware config: {e}")))?;
    Ok(Json(serde_json::json!({ "config": yaml })))
}

/// Update the middleware Traefik configuration file.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/middleware-traefik-config",
    operation_id = "settings_update_middleware_traefik_config",
    tag = "settings",
    request_body = Object,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_middleware_traefik_config(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateTraefikConfigRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let writer = oxploy_traefik::writer::ConfigWriter::new(&traefik_dir);
    writer
        .write_app_config_raw("middlewares", &body.config)
        .map_err(|e| ApiError::Internal(format!("failed to write middleware config: {e}")))?;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// Name of the proxy container this server manages (created by `oxploy setup`
/// and recreated by the dns-challenge / env-apply flows).
fn managed_proxy_container_name() -> &'static str {
    oxploy_traefik::TRAEFIK_CONTAINER_NAME
}

/// Read the Traefik environment variables.
///
/// Source of truth is the persisted `{data_dir}/traefik/traefik.env` file so
/// saved edits round-trip; the live container's env is only consulted when
/// the file does not exist yet (first run on an existing install).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/traefik-env",
    operation_id = "settings_read_traefik_env",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_traefik_env(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin_read()?;
    crate::tenancy::require_operator(&auth, &state.db).await?;
    if auth.token_scopes().is_some_and(|s| !s.allows_env_read()) {
        return Err(ApiError::Forbidden(
            "API token scope does not allow reading environment variables".into(),
        ));
    }

    let sensitive = auth.can_read_sensitive();
    let env_file = traefik_env_file_path(&state.config.data_dir);
    let env_vars = if env_file.exists() {
        crate::routers::proxy_sync::read_env_file_lines(&env_file)
    } else {
        let ctx = state.resolve_server(None).await?;
        let inspect_res = ctx.docker().inspect_container(managed_proxy_container_name()).await;
        ctx.close().await;
        let inspect = inspect_res.map_err(traefik_required_error)?;
        inspect.config.and_then(|c| c.env).unwrap_or_default()
    };

    if sensitive {
        Ok(Json(serde_json::json!({ "env": env_vars })))
    } else {
        Ok(Json(serde_json::json!({
            "env": oxploy_domain::permissions::mask_env_lines(&env_vars),
            "masked": true,
        })))
    }
}

/// Request body for writing Traefik environment variables.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct WriteTraefikEnvRequest {
    pub env: HashMap<String, String>,
}

/// Path of the persisted Traefik env file (one `KEY=value` per line) — the
/// source of truth for the settings editor and one of the two env files
/// (with dns-challenge.env) fed into the proxy container's process env on
/// recreation.
fn traefik_env_file_path(data_dir: &str) -> std::path::PathBuf {
    std::path::Path::new(data_dir).join("traefik").join("traefik.env")
}

fn keep_masked_traefik_env(
    env_file: &std::path::Path,
    env: &mut HashMap<String, String>,
) -> Result<(), ApiError> {
    let stored = if env_file.exists() {
        crate::routers::proxy_sync::read_env_file_lines(env_file)
    } else {
        Vec::new()
    };
    for (key, value) in env {
        if value != oxploy_domain::permissions::SECRET_MASK {
            continue;
        }
        let kept =
            stored.iter().filter_map(|line| line.split_once('=')).find(|(name, _)| name == key);
        let Some((_, kept)) = kept else {
            return Err(ApiError::BadRequest(format!(
                "no stored value of '{key}' to keep: send the value itself"
            )));
        };
        kept.clone_into(value);
    }
    Ok(())
}

/// Write the Traefik environment variables.
///
/// Persists the entries to `{data_dir}/traefik/traefik.env` (0600, atomic
/// write — same contract as the dns-challenge.env file), then — when the
/// managed proxy container exists — recreates it with the merged process env
/// (traefik.env + dns-challenge.env, credentials winning on conflicts) via
/// the same `container_spec_with_env` path the DNS-01 flow uses, so saved
/// values reach the Traefik process immediately. Without the container the
/// save stands and applies at container creation.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/traefik-env",
    operation_id = "settings_write_traefik_env",
    tag = "settings",
    request_body = WriteTraefikEnvRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn write_traefik_env(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<WriteTraefikEnvRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;

    let mut env = body.env;
    keep_masked_traefik_env(&traefik_env_file_path(&state.config.data_dir), &mut env)?;
    let mut keys: Vec<&String> = env.keys().collect();
    keys.sort();
    let mut file_body = String::new();
    for key in keys {
        let value = &env[key];
        // Never quoted/interpolated — one KEY=VALUE per line; reject anything
        // that could escape the line format instead of silently dropping it.
        if !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || key.is_empty() {
            return Err(ApiError::BadRequest(format!(
                "invalid env key '{key}': use ASCII letters, digits and underscores only"
            )));
        }
        if value.contains('\n') || value.contains('\r') || value.contains('\0') {
            return Err(ApiError::BadRequest(format!(
                "invalid value for env key '{key}': newlines and NUL bytes are not allowed"
            )));
        }
        file_body.push_str(key);
        file_body.push('=');
        file_body.push_str(value);
        file_body.push('\n');
    }

    let path = traefik_env_file_path(&state.config.data_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| ApiError::Internal(format!("create traefik dir: {e}")))?;
    }
    oxploy_traefik::writer::write_raw_config(&path, file_body.as_bytes())
        .map_err(|e| ApiError::Internal(format!("write traefik.env: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| ApiError::Internal(format!("chmod traefik.env: {e}")))?;
    }

    // Apply step: only when the managed proxy container exists — never
    // deploy Traefik uninvited. Best-effort like the DNS-01 flow: the save
    // stands even if the recreation fails. The recreated container's env is
    // merged from BOTH files (traefik.env + dns-challenge.env, credentials
    // winning) so an env save never drops the DNS-01 credentials.
    let container_exists = match state.resolve_server(None).await {
        Ok(ctx) => {
            let exists =
                ctx.docker().inspect_container(managed_proxy_container_name()).await.is_ok();
            ctx.close().await;
            exists
        }
        Err(_) => false,
    };
    let applied = if container_exists {
        let merged = crate::routers::proxy_sync::merged_proxy_process_env(&state.config.data_dir);
        match crate::routers::proxy_sync::recreate_traefik_container(&state, merged).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = ?e, "traefik.env saved but container recreation failed");
                false
            }
        }
    } else {
        false
    };

    Ok(Json(serde_json::json!({
        "status": "ok",
        "applied": applied,
        "message": if applied {
            "Traefik environment saved and applied to the running Traefik container"
        } else {
            "Traefik environment saved — applied when the Traefik container is created"
        }
    })))
}

/// Check if the Traefik dashboard port (8080) is enabled.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/traefik-dashboard-port",
    operation_id = "settings_have_traefik_dashboard_port_enabled",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn have_traefik_dashboard_port_enabled(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let Ok(ctx) = state.resolve_server(None).await else {
        return Ok(Json(serde_json::json!({ "enabled": false })));
    };
    let inspect_res = ctx.docker().inspect_container(managed_proxy_container_name()).await;
    ctx.close().await;
    match inspect_res {
        Ok(inspect) => {
            let enabled = inspect
                .host_config
                .and_then(|hc| hc.port_bindings)
                .is_some_and(|pb| pb.contains_key("8080/tcp"));
            Ok(Json(serde_json::json!({ "enabled": enabled })))
        }
        Err(_) => Ok(Json(serde_json::json!({ "enabled": false }))),
    }
}

/// Query parameters for reading a specific Traefik file.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ReadTraefikFileQuery {
    pub path: String,
}

/// Resolve a user-supplied Traefik file path (DIV-17) to a concrete file
/// under `{data_dir}/traefik`.
///
/// Path-aware: extension-less names keep the legacy dynamic-config UX
/// (`my-app` -> `dynamic/my-app.yml`, matching the ConfigWriter rules);
/// any name with an extension resolves exactly as given, so the STATIC
/// `traefik.yml` is reachable through the same route. Traversal
/// (absolute paths, `..`, NUL) is rejected and the result is verified to
/// stay inside the Traefik directory.
fn resolve_traefik_file(
    traefik_dir: &std::path::Path,
    path: &str,
) -> Result<std::path::PathBuf, ApiError> {
    if path.contains('\0')
        || std::path::Path::new(path).is_absolute()
        || std::path::Path::new(path)
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(ApiError::BadRequest(format!("path rejected (traversal or invalid): {path}")));
    }
    // Extension-less names are dynamic-config app names (legacy UX).
    let resolved_rel = if path.rsplit('/').next().is_some_and(|name| name.contains('.')) {
        std::path::PathBuf::from(path)
    } else {
        std::path::PathBuf::from("dynamic").join(format!("{path}.yml"))
    };
    let resolved = traefik_dir.join(resolved_rel);
    if !resolved.starts_with(traefik_dir) {
        return Err(ApiError::BadRequest("path escapes the traefik directory".into()));
    }
    Ok(resolved)
}

/// Read a specific Traefik configuration file.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/traefik-file",
    operation_id = "settings_read_traefik_file",
    tag = "settings",
    params(ReadTraefikFileQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_traefik_file(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ReadTraefikFileQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let path = resolve_traefik_file(&traefik_dir, &query.path)?;
    if !path.is_file() {
        return Err(ApiError::NotFound(format!("traefik file '{}' not found", query.path)));
    }
    let content = std::fs::read_to_string(&path)
        .map_err(|e| ApiError::Internal(format!("failed to read traefik file: {e}")))?;
    Ok(Json(serde_json::json!({ "config": content })))
}

/// Request body for updating a specific Traefik file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateTraefikFileRequest {
    pub path: String,
    pub content: String,
}

/// Write a specific Traefik configuration file (path-aware, DIV-17 — the
/// static `traefik.yml` is writable too, same resolution rules as the read).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/traefik-file",
    operation_id = "settings_update_traefik_file",
    tag = "settings",
    request_body = UpdateTraefikFileRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_traefik_file(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateTraefikFileRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let path = resolve_traefik_file(&traefik_dir, &body.path)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| ApiError::Internal(format!("create traefik dir: {e}")))?;
    }
    oxploy_traefik::writer::write_raw_config(&path, body.content.as_bytes())
        .map_err(|e| ApiError::Internal(format!("failed to write traefik file: {e}")))?;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// Delete a specific Traefik configuration file (DIV-16).
///
/// Same path-aware resolution + traversal guard as read/update. The static
/// `traefik.yml` is refused — deleting it would take the whole proxy down
/// (the boot self-heal would regenerate a default, silently dropping every
/// customization).
#[instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/settings/traefik-file",
    operation_id = "settings_delete_traefik_file",
    tag = "settings",
    params(ReadTraefikFileQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn delete_traefik_file(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<ReadTraefikFileQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let path = resolve_traefik_file(&traefik_dir, &query.path)?;
    if path == traefik_dir.join("traefik.yml") {
        return Err(ApiError::BadRequest(
            "refusing to delete the static traefik.yml — reset it via the editor instead".into(),
        ));
    }
    if !path.is_file() {
        return Err(ApiError::NotFound(format!("traefik file '{}' not found", query.path)));
    }
    std::fs::remove_file(&path)
        .map_err(|e| ApiError::Internal(format!("failed to delete traefik file: {e}")))?;
    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// List the contents of the Traefik configuration directory.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/traefik-directories",
    operation_id = "settings_read_directories",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_directories(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let mut files = Vec::new();
    if traefik_dir.is_dir()
        && let Ok(entries) = std::fs::read_dir(&traefik_dir)
    {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            files.push(serde_json::json!({
                "name": name,
                "is_directory": is_dir
            }));
        }
    }
    Ok(Json(serde_json::json!({ "files": files })))
}

// ---------------------------------------------------------------------------
// Enterprise feature status
// ---------------------------------------------------------------------------

/// Get enterprise feature status.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/enterprise",
    operation_id = "settings_get_enterprise_status",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_enterprise_status(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(serde_json::json!({
        "enabled": false,
        "licensed": false,
        "enterprise_resources": [
            "volume_backup",
            "deployment",
            "server",
            "registry",
            "certificate",
            "backup",
            "ssh_key",
            "audit_log",
            "custom_role"
        ]
    })))
}

// ---------------------------------------------------------------------------
// Version and update endpoints
// ---------------------------------------------------------------------------

/// Get the current Oxploy version.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/version",
    operation_id = "settings_get_oxploy_version",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_oxploy_version(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    Ok(Json(serde_json::json!({
        "version": env!("CARGO_PKG_VERSION")
    })))
}

// ---------------------------------------------------------------------------
// Health check endpoints
// ---------------------------------------------------------------------------

/// Health check — no authentication required. Verifies database connectivity.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/health",
    operation_id = "settings_health_check",
    tag = "settings",
    responses((status = OK, body = Object)),
)]
pub async fn health_check(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let db_ok = match state
        .db
        .query_one(sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT 1".to_owned(),
        ))
        .await
    {
        Ok(_) => true,
        Err(e) => {
            tracing::warn!(error = %e, "health check database query failed");
            false
        }
    };

    Ok(Json(serde_json::json!({
        "status": if db_ok { "ok" } else { "degraded" },
        "database": if db_ok { "connected" } else { "error" }
    })))
}

/// Check infrastructure health (Docker daemon).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/infrastructure-health",
    operation_id = "settings_check_infrastructure_health",
    tag = "settings",
    params(ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn check_infrastructure_health(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    match state.resolve_server(server.server_id.as_deref()).await {
        Ok(ctx) => {
            let ping_res = ctx.docker().ping().await;
            ctx.close().await;
            match ping_res {
                Ok(_) => Ok(Json(serde_json::json!({ "docker": "ok" }))),
                Err(e) => Ok(Json(serde_json::json!({ "docker": format!("error: {e}") }))),
            }
        }
        Err(e) => Ok(Json(serde_json::json!({ "docker": format!("error: {e}") }))),
    }
}

// ---------------------------------------------------------------------------
// GPU endpoints
// ---------------------------------------------------------------------------

/// Request body for GPU setup.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetupGpuRequest {
    pub server_id: Option<String>,
}

/// Initiate GPU setup for a server.
///
/// Intended contract: provision GPU passthrough on the target server.
/// Nothing behind this exists — the old body computed a container config
/// in-process (a pure function) and discarded it while answering `ok`.
/// `GET /settings/gpu/status` does the real host probe; per-app GPU
/// allocation lands with RUN-029. Answering `ok` without touching any
/// container, host or database would be a fake success, so this says `501`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/gpu/setup",
    operation_id = "settings_setup_gpu",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn setup_gpu(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;

    Err(ApiError::NotImplemented(
        "GPU setup is not implemented: no server-side passthrough provisioning exists yet (RUN-029); \
         GET /settings/gpu/status reports the host's real GPU state"
            .into(),
    ))
}

/// Check GPU availability and driver status.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/gpu/status",
    operation_id = "settings_check_gpu_status",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn check_gpu_status(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    crate::tenancy::require_operator(&auth, &state.db).await?;

    match oxploy_infra::gpu::gpu_info().await {
        Ok(info) => Ok(Json(serde_json::json!({
            "gpu_available": info.available,
            "model": info.model_name,
            "driver": info.driver_version,
            "cuda": info.cuda_version,
            "memory_bytes": info.total_memory_bytes,
            "gpu_count": info.gpu_count
        }))),
        Err(e) => Ok(Json(serde_json::json!({
            "gpu_available": false,
            "error": e.to_string()
        }))),
    }
}

// ---------------------------------------------------------------------------
// Traefik ports endpoints
// ---------------------------------------------------------------------------

/// Request body for updating Traefik ports.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateTraefikPortsRequest {
    pub ports: Vec<u32>,
}

/// Update the Traefik exposed ports (DIV-22 — this used to silently do
/// nothing).
///
/// Persists the host-side entry ports to `{data_dir}/traefik/ports.env`
/// (0600, atomic — same contract as traefik.env) and, when the managed
/// proxy container exists, recreates it with the new host bindings via the
/// same recreation path the env editor uses. The first port is the HTTP
/// entry (default 80), the second the HTTPS entry (default 443); extra
/// entries beyond the first two are ignored (upstream parity: two entries).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/traefik-ports",
    operation_id = "settings_update_traefik_ports",
    tag = "settings",
    request_body = UpdateTraefikPortsRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_traefik_ports(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateTraefikPortsRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;

    let http_port = body.ports.first().copied().unwrap_or(80);
    let https_port = body.ports.get(1).copied().unwrap_or(443);
    for port in [http_port, https_port] {
        if !(1..=65535).contains(&port) {
            return Err(ApiError::Validation {
                fields: [(
                    "ports".to_owned(),
                    vec![format!("port {port} out of range (accepted: 1-65535)")],
                )]
                .into(),
            });
        }
    }

    let path = std::path::Path::new(&state.config.data_dir).join("traefik").join("ports.env");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| ApiError::Internal(format!("create traefik dir: {e}")))?;
    }
    let file_body = format!(
        "OXPLOY_HTTP_PORT={http_port}
OXPLOY_HTTPS_PORT={https_port}
"
    );
    oxploy_traefik::writer::write_raw_config(&path, file_body.as_bytes())
        .map_err(|e| ApiError::Internal(format!("write ports.env: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| ApiError::Internal(format!("chmod ports.env: {e}")))?;
    }

    // Apply step: only when the managed proxy container exists — best-effort
    // like the env path; the persisted file applies at the next recreation.
    let container_exists = match state.resolve_server(None).await {
        Ok(ctx) => {
            let exists =
                ctx.docker().inspect_container(managed_proxy_container_name()).await.is_ok();
            ctx.close().await;
            exists
        }
        Err(_) => false,
    };
    let applied = if container_exists {
        let merged = crate::routers::proxy_sync::merged_proxy_process_env(&state.config.data_dir);
        match crate::routers::proxy_sync::recreate_traefik_container(&state, merged).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!(error = ?e, "ports saved but container recreation failed");
                false
            }
        }
    } else {
        false
    };

    Ok(Json(serde_json::json!({
        "status": "ok",
        "applied": applied,
        "ports": [http_port, https_port],
        "message": if applied {
            "Traefik ports saved and applied to the running Traefik container"
        } else {
            "Traefik ports saved — applied when the Traefik container is created"
        }
    })))
}

/// Get the host ports the proxy answers on: those bound in front of the HTTP
/// and HTTPS entrypoints of its container, else the saved pair (DIV-22), else
/// the ports of the entrypoints themselves (PRX-028).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/traefik-ports",
    operation_id = "settings_get_traefik_ports",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_traefik_ports(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let traefik_dir = std::path::Path::new(&state.config.data_dir).join("traefik");
    let entry = oxploy_traefik::setup::EntryPointPorts::read(&traefik_dir);
    let inspect = match state.resolve_server(None).await {
        Ok(ctx) => {
            let res = ctx.docker().inspect_container(managed_proxy_container_name()).await;
            ctx.close().await;
            res.ok()
        }
        Err(_) => None,
    };
    let published = inspect
        .as_ref()
        .and_then(|inspect| inspect.host_config.as_ref())
        .and_then(|hc| hc.port_bindings.as_ref())
        .and_then(|bindings| published_entry_ports(bindings, entry));
    // No container is bound on the entrypoints yet: the saved pair round-trips
    // through the editor until one is (DIV-22).
    let (http_port, https_port) = published
        .or_else(|| crate::routers::proxy_sync::persisted_proxy_ports(&state.config.data_dir))
        .unwrap_or((entry.web, entry.websecure));
    Ok(Json(serde_json::json!({
        "ports": [u32::from(http_port), u32::from(https_port)],
    })))
}

/// The host ports bound in front of the `web` and `websecure` entrypoints of
/// a container. Docker keys the bindings by container port, so a container
/// bound in front of other ports, as one made before they moved, gives
/// `None`.
fn published_entry_ports(
    bindings: &bollard::service::PortMap,
    entry: oxploy_traefik::setup::EntryPointPorts,
) -> Option<(u16, u16)> {
    let host_port = |container_port: u16| -> Option<u16> {
        bindings
            .get(format!("{container_port}/tcp").as_str())?
            .as_ref()?
            .first()?
            .host_port
            .as_deref()?
            .parse::<u16>()
            .ok()
    };
    Some((host_port(entry.web)?, host_port(entry.websecure)?))
}

// ---------------------------------------------------------------------------
// Cloud and request logging endpoints
// ---------------------------------------------------------------------------

/// Check if this instance is running in the cloud. No auth required.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/cloud",
    operation_id = "settings_is_cloud",
    tag = "settings",
    responses((status = OK, body = Object)),
)]
pub async fn is_cloud(State(_state): State<AppState>) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(serde_json::json!({ "isCloud": false })))
}

/// Get the release tag for update checks (upstream `getReleaseTag`,
/// settings.ts:581 — servers-monitoring task 14).
///
/// Self-hosted builds report the compile-time package version; a packaged
/// deployment channel overrides this via env.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/release-tag",
    operation_id = "settings_get_release_tag",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_release_tag(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let tag = std::env::var("OXPLOY_RELEASE_TAG")
        .unwrap_or_else(|_| format!("v{}", env!("CARGO_PKG_VERSION")));
    Ok(Json(serde_json::json!({ "releaseTag": tag })))
}

/// List the instance's egress IPs (upstream `getCloudIps`,
/// settings.ts:1096 — servers-monitoring task 14).
///
/// No cloud build exists: on self-hosted instances the list is empty, with
/// the env override as the escape hatch for packaged deployments. The
/// handler was never feature-gated — only this comment mentioned the old
/// cloud plan.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/cloud-ips",
    operation_id = "settings_get_cloud_ips",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_cloud_ips(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let ips: Vec<String> = std::env::var("OXPLOY_CLOUD_IPS").map_or_default(|v| {
        v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
    });
    Ok(Json(serde_json::json!({ "ips": ips })))
}

/// Request body for the global builds-concurrency limit.
#[derive(Debug, Deserialize, garde::Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateGlobalBuildsConcurrencyRequest {
    #[garde(range(min = 1, max = 64))]
    pub builds_concurrency: i32,
}

/// Get the global builds-concurrency limit (judge round 27 MEDIUM).
///
/// Read counterpart of [`update_builds_concurrency`] so the admin UI can
/// prefill the real value instead of defaulting and clobbering it. Same auth
/// level as the setter (admin-only).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/builds-concurrency",
    operation_id = "settings_get_builds_concurrency",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_builds_concurrency(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;

    use oxploy_infra::db::entities::web_server_settings;
    use sea_orm::EntityTrait;
    let row = web_server_settings::Entity::find()
        .one(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load settings: {e}")))?;
    // Mirror the setter's create-on-write default shape; absent row means
    // the setter has never run — report the same default the job layer
    // enforces when unset.
    let builds_concurrency = row.map_or(1, |r| r.builds_concurrency);
    Ok(Json(serde_json::json!({
        "buildsConcurrency": builds_concurrency,
    })))
}

/// Update the global builds-concurrency limit (servers-monitoring task 6).
///
/// Stored on `web_server_settings.buildsConcurrency` and used as the global
/// default at claim time by `oxploy_jobs::queue::claim`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/builds-concurrency",
    operation_id = "settings_update_builds_concurrency",
    tag = "settings",
    request_body = UpdateGlobalBuildsConcurrencyRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_builds_concurrency(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateGlobalBuildsConcurrencyRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    body.validate()?;

    use oxploy_infra::db::entities::web_server_settings;
    use oxploy_infra::db::services::core::find_web_server_settings;
    use sea_orm::ActiveModelTrait;
    let existing = find_web_server_settings(&state.db, "default")
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load settings: {e}")))?;

    let updated = if let Some(row) = existing {
        let mut active: web_server_settings::ActiveModel = row.into();
        active.builds_concurrency = sea_orm::Set(body.builds_concurrency);
        active.update(&state.db).await
    } else {
        // Singleton row does not exist yet — create it with the
        // conventional id "default" (the column has no server-side
        // default, and every settings handler looks the row up by it).
        let active = web_server_settings::ActiveModel {
            id: sea_orm::Set("default".to_owned()),
            builds_concurrency: sea_orm::Set(body.builds_concurrency),
            ..Default::default()
        };
        active.insert(&state.db).await
    }
    .map_err(|e| ApiError::Internal(format!("failed to persist builds concurrency: {e}")))?;

    Ok(Json(serde_json::json!({
        "buildsConcurrency": updated.builds_concurrency,
    })))
}

/// Request body for the global deployment queue length limit.
#[derive(Debug, Deserialize, garde::Validate)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateGlobalDeploymentQueueLimitRequest {
    #[garde(range(min = 1, max = 10_000))]
    pub deployment_queue_limit: i32,
}

/// Get the global deployment queue length limit (JOB-005).
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/deployment-queue-limit",
    operation_id = "settings_get_deployment_queue_limit",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_deployment_queue_limit(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;

    let limit = oxploy_jobs::concurrency::effective_queue_limit(&state.db, None)
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load settings: {e}")))?;
    Ok(Json(serde_json::json!({
        "deployment_queue_limit": limit,
    })))
}

/// Update the global deployment queue length limit (JOB-005).
///
/// Stored on `web_server_settings.deployment_queue_limit` and used as the
/// global default by `oxploy_jobs::queue::enqueue`.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/deployment-queue-limit",
    operation_id = "settings_update_deployment_queue_limit",
    tag = "settings",
    request_body = UpdateGlobalDeploymentQueueLimitRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_deployment_queue_limit(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateGlobalDeploymentQueueLimitRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    body.validate()?;

    use oxploy_infra::db::entities::web_server_settings;
    use oxploy_infra::db::services::core::find_web_server_settings;
    use sea_orm::ActiveModelTrait;
    let existing = find_web_server_settings(&state.db, "default")
        .await
        .map_err(|e| ApiError::Internal(format!("failed to load settings: {e}")))?;

    let updated = if let Some(row) = existing {
        let mut active: web_server_settings::ActiveModel = row.into();
        active.deployment_queue_limit = sea_orm::Set(body.deployment_queue_limit);
        active.update(&state.db).await
    } else {
        let active = web_server_settings::ActiveModel {
            id: sea_orm::Set("default".to_owned()),
            deployment_queue_limit: sea_orm::Set(body.deployment_queue_limit),
            ..Default::default()
        };
        active.insert(&state.db).await
    }
    .map_err(|e| ApiError::Internal(format!("failed to persist deployment queue limit: {e}")))?;

    Ok(Json(serde_json::json!({
        "deployment_queue_limit": updated.deployment_queue_limit,
    })))
}

/// Update the global deployment queue length limit with `PATCH` (JOB-005).
///
/// The update of `POST /settings/deployment-queue-limit`, under the other
/// method the route takes.
#[utoipa::path(
    patch,
    path = "/settings/deployment-queue-limit",
    operation_id = "settings_patch_deployment_queue_limit",
    tag = "settings",
    request_body = UpdateGlobalDeploymentQueueLimitRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn patch_deployment_queue_limit(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateGlobalDeploymentQueueLimitRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    update_deployment_queue_limit(auth, State(state), Json(body)).await
}

/// Schema mirror of `ProxyType` (`oxploy-proxy`).
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = ProxyType)]
pub enum ProxyTypeSchema {
    Traefik,
    Caddy,
    None,
}

/// Schema mirror of `AccessLogChange` (`oxploy-jobs`).
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = AccessLogChange)]
pub enum AccessLogChangeSchema {
    Added,
    Removed,
    Unchanged,
}

/// What the switch of the access log of the proxy on the host of the panel
/// answers: `GET /settings/requests/active` and `POST /settings/requests/toggle`
/// (OBS-026, OBS-030).
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct AccessLogSwitchResponse {
    /// Whether the proxy on the host of the panel writes the log
    /// `GET /monitoring/access-logs` reads: Traefik where its configuration
    /// has an `accessLog` block, by this switch, by the traffic analytics of
    /// the host, or by the admin; Caddy where its sites are written with
    /// their `log` directive, by this switch or by the traffic analytics of
    /// the host.
    pub enabled: bool,
    /// The proxy the host routes through; the switch is for Traefik and
    /// Caddy, and `none` has no configuration of Oxploy's.
    #[schema(value_type = ProxyTypeSchema)]
    pub proxy_type: ProxyType,
    /// Whether this switch is on, which turning the traffic analytics of the
    /// host off leaves the log in for.
    pub request_log_on: bool,
    /// What became of the access log in the configuration of the proxy of the
    /// host: the `accessLog` block of `traefik.yml` under Traefik, the `log`
    /// directive of the sites under Caddy; `GET` leaves it out.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<AccessLogChangeSchema>)]
    pub change: Option<AccessLogChange>,
    /// Whether Traefik was started again to read its configuration; `GET`
    /// leaves it out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy_restarted: Option<bool>,
    /// What did not go as asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// What a request did, or why the log is as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// The traffic settings saved for the host the panel runs on, where any are.
async fn local_traffic(state: &AppState) -> Result<Option<server_traffic::Model>, ApiError> {
    use sea_orm::EntityTrait;
    Ok(server_traffic::Entity::find_by_id(LOCAL_SERVER.to_owned()).one(&state.db).await?)
}

/// The `422` for a host the switch cannot configure (D-08): one that routes
/// through none.
fn refuse_no_proxy() -> ApiError {
    ApiError::Validation {
        fields: HashMap::from([(
            "enabled".to_owned(),
            vec![
                "this host routes through none: Oxploy writes no configuration of a proxy here, so there is no access log of its to turn on or off"
                    .to_owned(),
            ],
        )]),
    }
}

/// `GET /settings/requests/active`: whether the proxy on the host of the
/// panel writes an access log.
///
/// Traefik does where its configuration has an `accessLog` block, whoever put
/// it there. Caddy does where its sites are written with their `log`
/// directive, which is what is saved for the host, as every site is written
/// from it.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/requests/active",
    operation_id = "settings_have_activate_requests",
    tag = "settings",
    responses((status = OK, body = AccessLogSwitchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn have_activate_requests(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<AccessLogSwitchResponse>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let proxy_type = proxy_type_for_server(&state.db, None).await;
    let saved = local_traffic(&state).await?;
    let config = traefik_config_path(&state.config.data_dir);
    let enabled = match proxy_type {
        ProxyType::Traefik => match tokio::fs::read(&config).await {
            Ok(bytes) => has_access_log(&config, &bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(oxploy_infra::error::InfraError::Io(e).into()),
        },
        ProxyType::Caddy => site_logs_on(&state.db, None).await,
        ProxyType::None => false,
    };
    let message = (proxy_type == ProxyType::None).then(|| {
        "this host routes through none: Oxploy writes no configuration of a proxy here, so there is no access log"
            .to_owned()
    });
    Ok(Json(AccessLogSwitchResponse {
        enabled,
        proxy_type,
        request_log_on: saved.as_ref().is_some_and(|saved| saved.request_log_on),
        change: None,
        proxy_restarted: None,
        warning: None,
        message,
    }))
}

/// Request body for toggling request logging.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct ToggleRequestsRequest {
    pub enabled: bool,
}

/// `POST /settings/requests/toggle`: turn the access log of the proxy on the
/// host of the panel on or off.
///
/// Traefik gets the `accessLog` block into `traefik.yml` as
/// `PUT /servers/{id}/traffic` puts it ([`oxploy_jobs::traffic::set_access_log`]),
/// and is started again to read it. Caddy logs site by site (OBS-030), so
/// every site file is written again with its `log` directive or without it
/// ([`set_site_logs`]), and Caddy is asked to read them again; where it
/// refuses them, they are written back as they were and the switch is not
/// changed.
///
/// Turning the log off takes out a block Oxploy wrote, never one the admin
/// configured, and is refused with `409` while the traffic analytics of this
/// host count it; turning them off leaves the log in where this switch is on.
///
/// On a host that routes through Caddy the sites alone are written, which say
/// nothing of `traefik.yml` (OBS-037): `access_log_added` keeps what was
/// saved, and where the switch is turned off and a block of Oxploy's is in
/// that file, it is taken out as it is under Traefik, since nothing keeps the
/// log in from then on; no Traefik runs there to be started again. Where it
/// cannot be taken out, the switch is off all the same and `warning` says so.
#[instrument(skip_all, fields(enabled = body.enabled))]
#[utoipa::path(
    post,
    path = "/settings/requests/toggle",
    operation_id = "settings_toggle_requests",
    tag = "settings",
    request_body = ToggleRequestsRequest,
    responses((status = OK, body = AccessLogSwitchResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn toggle_requests(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<ToggleRequestsRequest>,
) -> Result<Json<AccessLogSwitchResponse>, ApiError> {
    use sea_orm::{EntityTrait, sea_query::OnConflict};

    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let proxy_type = proxy_type_for_server(&state.db, None).await;
    if proxy_type == ProxyType::None {
        return Err(refuse_no_proxy());
    }
    let saved = local_traffic(&state).await?;
    let was_added = saved.as_ref().is_some_and(|saved| saved.access_log_added);
    let analytics_on = saved.as_ref().is_some_and(|saved| saved.enabled);
    if !body.enabled && analytics_on {
        return Err(ApiError::Conflict(
            "the traffic analytics of this host count the access log: turn them off first (PUT /servers/local/traffic with enabled false), which takes the log out where this switch is not on"
                .to_owned(),
        ));
    }

    let ctx = state.resolve_server(None).await.map_err(|e| {
        ApiError::Upstream(format!("the host of the panel could not be reached: {e}"))
    })?;
    let said = |e: oxploy_infra::error::InfraError| {
        ApiError::Upstream(format!(
            "the access log of {proxy_type} could not be turned {} on the host of the panel: {e}",
            if body.enabled { "on" } else { "off" }
        ))
    };
    // What the log is: for Caddy what the saved settings say, as every site
    // is written from them; for Traefik what its configuration says.
    let was_on = if proxy_type == ProxyType::Caddy {
        site_logs_on(&state.db, None).await
    } else {
        access_log_on(&ctx, &state.config.data_dir).await.map_err(said)?
    };
    let written = if proxy_type == ProxyType::Caddy {
        // Every site file is written again as a whole, so where the log is
        // as asked already nothing is written, and Caddy is not asked to read
        // again.
        if was_on == body.enabled {
            Ok(AccessLogChange::Unchanged)
        } else {
            set_site_logs(&state.db, &ctx, &state.config.data_dir, body.enabled).await
        }
    } else {
        set_access_log(&state.db, &ctx, proxy_type, &state.config.data_dir, body.enabled, was_added)
            .await
    };
    let restart = match &written {
        Ok(AccessLogChange::Unchanged) => Ok(false),
        _ => reload_proxy(&ctx, proxy_type).await,
    };
    // Caddy keeps serving what it read when it refuses a file, but would
    // read the refused one when it next starts: the sites are written back
    // as they were, and the switch is not changed.
    if let (Ok(_), Err(e)) = (&written, &restart)
        && proxy_type == ProxyType::Caddy
    {
        let restored = set_site_logs(&state.db, &ctx, &state.config.data_dir, was_on).await;
        ctx.close().await;
        return Err(ApiError::Upstream(match restored {
            Ok(_) => format!(
                "Caddy did not take its site files again, so they were written back as they were and the access log was not turned {}: {e}",
                if body.enabled { "on" } else { "off" }
            ),
            Err(restored) => format!(
                "Caddy did not take its site files again ({e}), and they could not be written back as they were either: {restored}"
            ),
        }));
    }
    // On a host that routes through Caddy only the sites were written, which
    // say nothing of `traefik.yml`: the flag keeps what was saved. Where the
    // switch is turned off and a block of Oxploy's is in that file, it is
    // taken out as the toggle does under Traefik, since nothing keeps the log
    // in from then on (OBS-037); no Traefik runs there to be started again.
    let mut added_by_oxploy = was_added;
    let mut block_warning = None;
    if proxy_type == ProxyType::Caddy && !body.enabled && was_added {
        let still_in = |e: oxploy_infra::error::InfraError| {
            format!(
                "the switch is off, but the `accessLog` block Oxploy wrote could not be taken out of traefik.yml, so a Traefik started on the host of the panel writes a log nothing counts: {e}"
            )
        };
        match access_log_on(&ctx, &state.config.data_dir).await {
            // No `traefik.yml` on the host, or one without a block.
            Ok(false) => added_by_oxploy = false,
            Ok(true) => {
                match set_access_log(
                    &state.db,
                    &ctx,
                    ProxyType::Traefik,
                    &state.config.data_dir,
                    false,
                    true,
                )
                .await
                {
                    Ok(_) => added_by_oxploy = false,
                    Err(e) => block_warning = Some(still_in(e)),
                }
            }
            Err(e) => block_warning = Some(still_in(e)),
        }
    }
    ctx.close().await;
    let change = written.map_err(said)?;
    if proxy_type != ProxyType::Caddy {
        added_by_oxploy = match change {
            AccessLogChange::Added => true,
            AccessLogChange::Removed => false,
            AccessLogChange::Unchanged => was_added,
        };
    }

    server_traffic::Entity::insert(server_traffic::ActiveModel {
        server_id: Set(LOCAL_SERVER.to_owned()),
        enabled: Set(false),
        ip_mode: Set(IpMode::default().as_str().to_owned()),
        log_offset: Set(0),
        access_log_added: Set(added_by_oxploy),
        request_log_on: Set(body.enabled),
        collected_at: Set(None),
        ..Default::default()
    })
    .on_conflict(
        OnConflict::columns([server_traffic::Column::ServerId])
            .update_columns([
                server_traffic::Column::AccessLogAdded,
                server_traffic::Column::RequestLogOn,
            ])
            .to_owned(),
    )
    .exec(&state.db)
    .await?;

    let enabled = match change {
        AccessLogChange::Added => true,
        AccessLogChange::Removed => false,
        AccessLogChange::Unchanged => body.enabled || was_on,
    };
    let (proxy_restarted, warning) = match restart {
        Ok(restarted) => (restarted, block_warning),
        Err(e) => (
            false,
            Some(format!(
                "the configuration is saved, but Traefik could not be started again, so it reads it when it next starts: {e}"
            )),
        ),
    };
    let name = if proxy_type == ProxyType::Caddy { "Caddy" } else { "Traefik" };
    let (turned_on, on_in_config) = if proxy_type == ProxyType::Caddy {
        (
            "The access log of Caddy is on: its site files were written again with the log directive and Caddy read them again, so a request to an application shows in GET /monitoring/access-logs",
            "The access log of Caddy is on in its site files, which Caddy reads when it next starts",
        )
    } else {
        (
            "The access log of Traefik is on: Traefik was started again and writes it, so a request to an application shows in GET /monitoring/access-logs",
            "The access log of Traefik is on in traefik.yml, which Traefik writes from its next start",
        )
    };
    let message = Some(match (body.enabled, change, proxy_restarted) {
        (true, AccessLogChange::Added, true) => turned_on.to_owned(),
        (true, AccessLogChange::Added, false) => on_in_config.to_owned(),
        (true, _, _) => format!("The access log of {name} was on already"),
        (false, AccessLogChange::Removed, _) => format!("The access log of {name} is off"),
        (false, _, _) if was_on => {
            "The access log is still on: the accessLog block of traefik.yml is one the admin configured, which Oxploy leaves as it is"
                .to_owned()
        }
        (false, _, _) => format!("The access log of {name} was off already"),
    });
    Ok(Json(AccessLogSwitchResponse {
        enabled,
        proxy_type,
        request_log_on: body.enabled,
        change: Some(change),
        proxy_restarted: Some(proxy_restarted),
        warning,
        message,
    }))
}

// ---------------------------------------------------------------------------
// Stats and log cleanup endpoints
// ---------------------------------------------------------------------------

/// Query parameters for paginated stats/logs queries.
#[derive(Debug, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct StatsPaginationQuery {
    pub page: Option<u64>,
    pub per_page: Option<u64>,
}

/// Read access request logs with pagination.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/stats-logs",
    operation_id = "settings_read_stats_logs",
    tag = "settings",
    params(StatsPaginationQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_stats_logs(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<StatsPaginationQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let page = query.page.unwrap_or(1);
    let per_page = query.per_page.unwrap_or(50);

    let entries = super::monitoring::access_log_entries(&state).await?;
    let total = entries.len();
    let offset = usize::try_from(page_offset(page, per_page)).unwrap_or(usize::MAX);
    let page_entries: Vec<_> = entries.into_iter().skip(offset).take(per_page as usize).collect();

    let logs: Vec<serde_json::Value> =
        page_entries.iter().map(|e| serde_json::to_value(e).unwrap_or_default()).collect();

    Ok(Json(serde_json::json!({
        "logs": logs,
        "total": total,
        "page": page,
        "per_page": per_page
    })))
}

/// Read monitoring stats with pagination.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/stats",
    operation_id = "settings_read_stats",
    tag = "settings",
    params(StatsPaginationQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn read_stats(
    auth: AuthUser,
    State(state): State<AppState>,
    Query(query): Query<StatsPaginationQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let page = query.page.unwrap_or(1);
    let per_page = query.per_page.unwrap_or(50);

    let monitoring_dir = std::path::PathBuf::from(&state.config.data_dir).join("monitoring");
    let storage = oxploy_monitoring::storage::SampleStore::new(monitoring_dir);

    // Collect all app directories
    let mut all_samples: Vec<serde_json::Value> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(storage.base_dir()) {
        for entry in entries.flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir())
                && let Some(app_name) = entry.file_name().to_str()
            {
                let samples = storage.load(app_name);
                for sample in samples {
                    all_samples.push(serde_json::to_value(&sample).unwrap_or_default());
                }
            }
        }
    }

    let total = all_samples.len();
    let offset = usize::try_from(page_offset(page, per_page)).unwrap_or(usize::MAX);
    let page_samples: Vec<_> =
        all_samples.into_iter().skip(offset).take(per_page as usize).collect();

    Ok(Json(serde_json::json!({
        "stats": page_samples,
        "total": total,
        "page": page,
        "per_page": per_page
    })))
}

/// Request body for updating the log cleanup cron schedule.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateLogCleanupRequest {
    /// When the access log of this host is emptied, after traffic analytics
    /// read it. Empty turns the cleanup off.
    pub cron_expression: String,
}

/// Update the log cleanup cron schedule.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/log-cleanup",
    operation_id = "settings_update_log_cleanup",
    tag = "settings",
    request_body = UpdateLogCleanupRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_log_cleanup(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateLogCleanupRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let cron = body.cron_expression.trim();
    oxploy_jobs::scheduler::validate_cron_expression(cron)
        .map_err(|reason| crate::routers::field_validation_error("cron_expression", reason))?;
    let existing =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let creating = existing.is_none();
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = existing
        .map_or_else(
            || oxploy_infra::db::entities::web_server_settings::ActiveModel {
                id: sea_orm::Set("default".to_owned()),
                ..Default::default()
            },
            Into::into,
        );
    active.log_cleanup_cron = sea_orm::Set((!cron.is_empty()).then(|| cron.to_owned()));
    use sea_orm::ActiveModelTrait;
    if creating {
        active.insert(&state.db).await?;
    } else {
        active.update(&state.db).await?;
    }

    Ok(Json(serde_json::json!({ "status": "ok" })))
}

/// Get the current log cleanup cron status.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/log-cleanup",
    operation_id = "settings_get_log_cleanup_status",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_log_cleanup_status(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let kept = settings.and_then(|s| s.log_cleanup_cron).filter(|cron| !cron.trim().is_empty());
    let active = kept.is_some();
    let cron = kept.unwrap_or_else(|| "0 3 * * *".to_string());
    Ok(Json(serde_json::json!({
        "active": active,
        "cron": cron
    })))
}

/// The OpenAPI document of the API: the same one as `GET /api/openapi.json` and
/// `oxploy openapi`, for an administrator.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/openapi",
    operation_id = "settings_get_open_api_document",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_open_api_document(
    auth: AuthUser,
    State(_state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    auth.require_admin()?;
    let document = crate::docs::openapi_json()
        .map_err(|e| ApiError::Internal(format!("the OpenAPI document does not serialize: {e}")))?;
    Ok(Json(document))
}

// ---------------------------------------------------------------------------
// Docker cleanup operations
// ---------------------------------------------------------------------------

/// Reload the Oxploy server container.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/reload-server",
    operation_id = "settings_reload_server",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn reload_server(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    // Restart the container the panel runs in, as the panel update finds it
    // (P17.S28): a daemon that cannot be asked, or a restart that fails,
    // answers an error instead of the ok this route used to give whatever
    // happened.
    let panel = super::proxy_ops::own_container(&state).await?;
    let container_id = panel.id.clone().unwrap_or_default();
    let ctx = state.resolve_server(None).await?;
    let restarted = ctx.docker().restart_container(&container_id, None).await;
    ctx.close().await;
    restarted.map_err(|e| {
        ApiError::Upstream(format!(
            "the panel container {container_id} could not be restarted: {e}"
        ))
    })?;
    Ok(Json(
        serde_json::json!({"status": "ok", "message": "Server reload initiated", "container": container_id}),
    ))
}

/// The server of a cleanup that deletes data.
#[derive(Debug, Default, serde::Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[into_params(parameter_in = Query)]
pub struct ConfirmedServerQuery {
    /// Target server ID (absent, empty or `local` selects the local daemon).
    pub server_id: Option<String>,
    /// Has to be `true`: volumes that no container uses are deleted with their data.
    pub confirm: Option<bool>,
}

impl ConfirmedServerQuery {
    fn require_confirm(&self) -> Result<(), ApiError> {
        if self.confirm == Some(true) {
            Ok(())
        } else {
            Err(crate::routers::field_validation_error(
                "confirm",
                "send confirm=true: volumes that no container uses are deleted with their data"
                    .to_owned(),
            ))
        }
    }
}

/// Remove unused Docker images while preserving retained rollback images.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/clean-unused-images",
    operation_id = "settings_clean_unused_images",
    tag = "settings",
    params(ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_unused_images(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let prune_res =
        oxploy_jobs::cleanup::prune_unused_images_preserving_rollbacks(&state.db, ctx.docker())
            .await;
    ctx.close().await;
    let result =
        prune_res.map_err(|e| ApiError::Upstream(format!("Failed to prune images: {e}")))?;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "images_removed": result.images_removed,
        "space_reclaimed_bytes": result.space_reclaimed_bytes
    })))
}

/// Remove unused Docker volumes.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/clean-unused-volumes",
    operation_id = "settings_clean_unused_volumes",
    tag = "settings",
    params(ConfirmedServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_unused_volumes(
    auth: AuthUser,
    Query(server): Query<ConfirmedServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    server.require_confirm()?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let prune_res = ctx.docker().prune_volumes().await;
    ctx.close().await;
    let result =
        prune_res.map_err(|e| ApiError::Upstream(format!("Failed to prune volumes: {e}")))?;
    let reclaimed = result.space_reclaimed.unwrap_or(0);
    Ok(Json(serde_json::json!({"status": "ok", "space_reclaimed_bytes": reclaimed})))
}

/// Remove stopped Docker containers.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/clean-stopped-containers",
    operation_id = "settings_clean_stopped_containers",
    tag = "settings",
    params(ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_stopped_containers(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let prune_res = ctx.docker().prune_containers().await;
    ctx.close().await;
    let result =
        prune_res.map_err(|e| ApiError::Upstream(format!("Failed to prune containers: {e}")))?;
    let reclaimed = result.space_reclaimed.unwrap_or(0);
    Ok(Json(serde_json::json!({"status": "ok", "space_reclaimed_bytes": reclaimed})))
}

/// Clean the Docker builder cache.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/clean-docker-builder",
    operation_id = "settings_clean_docker_builder",
    tag = "settings",
    params(ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_docker_builder(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let prune_res = ctx.docker().prune_build_cache().await;
    ctx.close().await;
    let result =
        prune_res.map_err(|e| ApiError::Upstream(format!("Failed to prune build cache: {e}")))?;
    let reclaimed = result.space_reclaimed.unwrap_or(0);
    Ok(Json(serde_json::json!({"status": "ok", "space_reclaimed_bytes": reclaimed})))
}

/// Full Docker system prune.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/clean-docker-prune",
    operation_id = "settings_clean_docker_prune",
    tag = "settings",
    params(ConfirmedServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_docker_prune(
    auth: AuthUser,
    Query(server): Query<ConfirmedServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    server.require_confirm()?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let mut total_reclaimed: i64 = 0;
    if let Ok(r) =
        oxploy_jobs::cleanup::prune_unused_images_preserving_rollbacks(&state.db, ctx.docker())
            .await
    {
        total_reclaimed += r.space_reclaimed_bytes;
    }
    if let Ok(r) = ctx.docker().prune_containers().await {
        total_reclaimed += r.space_reclaimed.unwrap_or(0);
    }
    if let Ok(r) = ctx.docker().prune_volumes().await {
        total_reclaimed += r.space_reclaimed.unwrap_or(0);
    }
    if let Ok(r) = ctx.docker().prune_build_cache().await {
        total_reclaimed += r.space_reclaimed.unwrap_or(0);
    }
    ctx.close().await;
    Ok(Json(serde_json::json!({
        "status": "ok",
        "space_reclaimed_bytes": total_reclaimed
    })))
}

/// Run all cleanup operations.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/clean-all",
    operation_id = "settings_clean_all",
    tag = "settings",
    params(ConfirmedServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_all(
    auth: AuthUser,
    Query(server): Query<ConfirmedServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    server.require_confirm()?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let mut results = serde_json::Map::new();

    match oxploy_jobs::cleanup::prune_unused_images_preserving_rollbacks(&state.db, ctx.docker())
        .await
    {
        Ok(r) => {
            results.insert("images_reclaimed".into(), serde_json::json!(r.space_reclaimed_bytes));
        }
        Err(e) => {
            results.insert("images_error".into(), serde_json::json!(e.to_string()));
        }
    }
    match ctx.docker().prune_containers().await {
        Ok(r) => {
            results.insert(
                "containers_reclaimed".into(),
                serde_json::json!(r.space_reclaimed.unwrap_or(0)),
            );
        }
        Err(e) => {
            results.insert("containers_error".into(), serde_json::json!(e.to_string()));
        }
    }
    match ctx.docker().prune_volumes().await {
        Ok(r) => {
            results.insert(
                "volumes_reclaimed".into(),
                serde_json::json!(r.space_reclaimed.unwrap_or(0)),
            );
        }
        Err(e) => {
            results.insert("volumes_error".into(), serde_json::json!(e.to_string()));
        }
    }
    match ctx.docker().prune_build_cache().await {
        Ok(r) => {
            results.insert(
                "build_cache_reclaimed".into(),
                serde_json::json!(r.space_reclaimed.unwrap_or(0)),
            );
        }
        Err(e) => {
            results.insert("build_cache_error".into(), serde_json::json!(e.to_string()));
        }
    }
    ctx.close().await;

    // Clean monitoring data.
    let monitoring_dir = std::path::Path::new(&state.config.data_dir).join("monitoring");
    if monitoring_dir.is_dir() {
        let _ = std::fs::remove_dir_all(&monitoring_dir);
        let _ = std::fs::create_dir_all(&monitoring_dir);
        results.insert("monitoring_cleaned".into(), serde_json::json!(true));
    }
    // The readings of the containers are monitoring data too (OBS-009).
    match state.container_history.clear() {
        Ok(()) => {
            results.insert("monitoring_history_cleaned".into(), serde_json::json!(true));
        }
        Err(e) => {
            results.insert("monitoring_history_error".into(), serde_json::json!(e.to_string()));
        }
    }

    results.insert("status".into(), serde_json::json!("ok"));
    Ok(Json(serde_json::Value::Object(results)))
}

/// Delete all monitoring data.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/clean-monitoring",
    operation_id = "settings_clean_monitoring",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_monitoring(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let monitoring_dir = std::path::Path::new(&state.config.data_dir).join("monitoring");
    if monitoring_dir.is_dir() {
        let _ = std::fs::remove_dir_all(&monitoring_dir);
        let _ = std::fs::create_dir_all(&monitoring_dir);
    }
    // The readings of the containers are monitoring data too (OBS-009).
    state.container_history.clear().map_err(|e| {
        ApiError::Internal(format!("the history of the containers could not be cleaned: {e}"))
    })?;
    Ok(Json(serde_json::json!({"status": "ok", "message": "Monitoring data cleaned"})))
}

/// What `POST /settings/clean-deployment-queue` answers.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct CleanDeploymentQueueResponse {
    pub status: String,
    pub cancelled: usize,
    pub message: String,
}

/// Cancel every deployment job that is still queued, on every server. One a
/// worker is running is left alone.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/clean-deployment-queue",
    operation_id = "settings_clean_all_deployment_queue",
    tag = "settings",
    responses((status = OK, body = CleanDeploymentQueueResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_all_deployment_queue(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<CleanDeploymentQueueResponse>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let queue = super::deployment::deployment_queue(oxploy_jobs::queue::JobFilter::default());
    let cancelled = oxploy_jobs::queue::cancel_queued(&state.db, queue).await?.len();
    Ok(Json(CleanDeploymentQueueResponse {
        status: "ok".to_owned(),
        cancelled,
        message: format!("Cancelled {cancelled} queued deployments"),
    }))
}

/// Get Docker disk usage statistics.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/docker-disk-usage",
    operation_id = "settings_get_docker_disk_usage",
    tag = "settings",
    params(ServerQuery),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_docker_disk_usage(
    auth: AuthUser,
    Query(server): Query<ServerQuery>,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let ctx = state.resolve_server(server.server_id.as_deref()).await?;
    let info_res = ctx.docker().inspect_system().await;
    ctx.close().await;
    let info =
        info_res.map_err(|e| ApiError::Internal(format!("Failed to inspect system: {e}")))?;
    let json = serde_json::to_value(&info)
        .map_err(|e| ApiError::Internal(format!("Failed to serialize: {e}")))?;
    Ok(Json(json))
}

/// Update Docker cleanup cron setting.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateCleanupRequest {
    pub enabled: bool,
}

/// Save the cleanup flag and converge the `cleanup:{server}` crons on it.
///
/// The crons are converged in this same request: left to the DST watchdog, a
/// cleanup turned off at 23:45 still fired at 23:50 and one turned on was
/// registered only by the next sweep, up to 15 minutes later (JOB-028).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/update-docker-cleanup",
    operation_id = "settings_update_docker_cleanup",
    tag = "settings",
    request_body = UpdateCleanupRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_docker_cleanup(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateCleanupRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let existing = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .ok_or_else(|| ApiError::NotFound("Settings not found".into()))?;
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = existing.into();
    active.enable_docker_cleanup = Set(body.enabled);
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update: {e}")))?;
    notify_scheduler_refresh(&state).await;
    Ok(Json(serde_json::json!({"status": "ok", "enabled": body.enabled})))
}

/// Save the global SSH private key.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct SaveSshKeyRequest {
    pub private_key: String,
}

#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/save-ssh-key",
    operation_id = "settings_save_ssh_private_key",
    tag = "settings",
    request_body = SaveSshKeyRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn save_ssh_private_key(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<SaveSshKeyRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let existing = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .ok_or_else(|| ApiError::NotFound("Settings not found".into()))?;
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = existing.into();
    // Seal the global SSH private key at rest (P15.S03); a reader opens it
    // with `crypto::decrypt_value`, which passes legacy plaintext rows
    // through unchanged. With no data key the key is stored as it is.
    let sealed_private_key =
        crate::crypto::encrypt_value(state.encryption_key.as_deref(), &body.private_key)
            .map_err(|e| ApiError::Internal(e.to_string()))?;
    active.ssh_private_key = Set(Some(sealed_private_key));
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update: {e}")))?;
    Ok(Json(serde_json::json!({"status": "ok"})))
}

/// Remove the global SSH private key.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/clean-ssh-key",
    operation_id = "settings_clean_ssh_private_key",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn clean_ssh_private_key(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let existing = oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default")
        .await?
        .ok_or_else(|| ApiError::NotFound("Settings not found".into()))?;
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = existing.into();
    active.ssh_private_key = Set(None);
    use sea_orm::ActiveModelTrait;
    active
        .update(&state.db)
        .await
        .map_err(|e| ApiError::Internal(format!("Failed to update: {e}")))?;
    Ok(Json(serde_json::json!({"status": "ok"})))
}

/// Assign domain to the server (host, LE email, HTTPS, certificate type).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct AssignDomainRequest {
    pub host: String,
    pub lets_encrypt_email: Option<String>,
    /// `letsencrypt`, `none` or `custom`: what an address of the panel is
    /// served with over HTTPS (DOM-020). Stored with the domain; `none`
    /// names no certificate, so the panel is served over plain HTTP.
    pub certificate_type: Option<String>,
    /// The uploaded certificate an address of the panel is served with over
    /// HTTPS, by the id of its row (DOM-021). It goes with certificate type
    /// `custom`, which Caddy serves only to a site that names one.
    pub certificate_id: Option<String>,
    pub https: Option<bool>,
}

/// `POST /settings/assign-domain`: move the panel to a domain (DOM-014).
///
/// This is the path [`super::panel_domain::set_panel_domain`] takes (DOM-017):
/// the proxy routes the panel there and at the addresses it answered at
/// before, and a DNS provider whose zone covers the host gets its record. The
/// certificate type and the uploaded certificate the request names are stored
/// and served (DOM-020, DOM-021).
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/assign-domain",
    operation_id = "settings_assign_domain_server",
    tag = "settings",
    request_body = AssignDomainRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn assign_domain_server(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<AssignDomainRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let moved = super::panel_domain::move_panel_domain(
        &state,
        super::panel_domain::MovePanelDomainRequest {
            host: body.host,
            https: body.https,
            certificate_type: body.certificate_type,
            certificate_id: body.certificate_id,
            create_dns_record: true,
        },
    )
    .await?;
    if let Some(email) = body.lets_encrypt_email
        && let Some(settings) =
            oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?
    {
        let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel =
            settings.into();
        active.lets_encrypt_email = Set(Some(email));
        use sea_orm::ActiveModelTrait;
        active
            .update(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to update: {e}")))?;
    }
    let mut answer = serde_json::to_value(&moved)
        .map_err(|e| ApiError::Internal(format!("failed to serialize the answer: {e}")))?;
    if let Some(object) = answer.as_object_mut() {
        object.insert("status".to_owned(), serde_json::Value::String("ok".to_owned()));
    }
    Ok(Json(answer))
}

/// Update the server IP address.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateServerIpRequest {
    pub server_ip: String,
}

/// Store the server's address and write the panel's routes again from it.
///
/// The answer says in `error` when the proxy could not be made to read them,
/// and in `managed_dns` what became of the record Oxploy tracks for the host
/// of the panel, which follows the new address (DNS-010). The records of the
/// saved domains on the local host follow it too (DNS-011), outside the
/// request when there are many, and are logged and not answered.
#[instrument(skip_all)]
#[utoipa::path(
    post,
    path = "/settings/server-ip",
    operation_id = "settings_update_server_ip",
    tag = "settings",
    request_body = UpdateServerIpRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_server_ip(
    auth: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<UpdateServerIpRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let existing =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    // Upsert, as `update_settings` does: a fresh install has no
    // settings row yet, and POST /settings/server-ip is how its
    // address is first stored (live on `panel_routes`: it answered
    // 404 and the panel file was never written).
    let creating = existing.is_none();
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = match existing {
        Some(model) => model.into(),
        None => oxploy_infra::db::entities::web_server_settings::ActiveModel {
            id: Set("default".to_owned()),
            ..Default::default()
        },
    };
    active.server_ip = Set(Some(body.server_ip));
    use sea_orm::ActiveModelTrait;
    let updated = if creating {
        active
            .insert(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to update: {e}")))?
    } else {
        active
            .update(&state.db)
            .await
            .map_err(|e| ApiError::Internal(format!("Failed to update: {e}")))?
    };
    // The record is seen to once the row is written and before the routes
    // are, as in `update_settings`.
    let managed_dns = match updated.host.as_deref() {
        Some(host) => super::managed_dns::ensure_panel_record(&state, host).await,
        None => None,
    };
    let error = super::panel_domain::sync_panel_routes(&state)
        .await
        .err()
        .map(|e| super::panel_domain::reason(&e));
    // The records of the saved domains on the local host follow the address
    // too (DNS-011), as in `update_settings`.
    super::managed_dns::follow_server_address(&state, None).await;
    let mut answer = serde_json::json!({"status": "ok"});
    if let Some(error) = error
        && let Some(object) = answer.as_object_mut()
    {
        object.insert("error".to_owned(), serde_json::Value::String(error));
    }
    if let Some(managed_dns) = managed_dns
        && let Some(object) = answer.as_object_mut()
    {
        object.insert(
            "managed_dns".to_owned(),
            serde_json::to_value(managed_dns)
                .map_err(|e| ApiError::Internal(format!("failed to serialize the answer: {e}")))?,
        );
    }
    Ok(Json(answer))
}

/// Get the configured server IP address.
#[instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/settings/server-ip",
    operation_id = "settings_get_server_ip",
    tag = "settings",
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_server_ip(
    auth: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    crate::tenancy::require_instance_admin(&auth, &state.db).await?;
    let settings =
        oxploy_infra::db::services::core::find_web_server_settings(&state.db, "default").await?;
    let ip = settings.and_then(|s| s.server_ip);
    Ok(Json(serde_json::json!({"server_ip": ip})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_update_log_cleanup_request_deserialize() {
        let json = r#"{"cron_expression": "0 3 * * *"}"#;
        let req: UpdateLogCleanupRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.cron_expression, "0 3 * * *");
    }

    #[test]
    fn test_update_log_cleanup_request_custom_cron() {
        let json = r#"{"cron_expression": "*/30 * * * *"}"#;
        let req: UpdateLogCleanupRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.cron_expression, "*/30 * * * *");
    }

    #[test]
    fn test_toggle_requests_request_deserialize() {
        let json = r#"{"enabled": true}"#;
        let req: ToggleRequestsRequest = serde_json::from_str(json).unwrap();
        assert!(req.enabled);
    }

    #[test]
    fn test_toggle_requests_request_disabled() {
        let json = r#"{"enabled": false}"#;
        let req: ToggleRequestsRequest = serde_json::from_str(json).unwrap();
        assert!(!req.enabled);
    }

    #[test]
    fn test_setup_gpu_request_deserialize() {
        let json = r#"{"server_id": "server-123"}"#;
        let req: SetupGpuRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.server_id, Some("server-123".to_string()));
    }

    #[test]
    fn test_setup_gpu_request_no_server() {
        let json = r#"{}"#;
        let req: SetupGpuRequest = serde_json::from_str(json).unwrap();
        assert!(req.server_id.is_none());
    }

    #[test]
    fn test_update_traefik_ports_request_deserialize() {
        let json = r#"{"ports": [80, 443, 8080]}"#;
        let req: UpdateTraefikPortsRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.ports, vec![80, 443, 8080]);
    }

    #[test]
    fn test_update_traefik_ports_request_empty() {
        let json = r#"{"ports": []}"#;
        let req: UpdateTraefikPortsRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.ports, [] as [u32; 0]);
    }

    #[test]
    fn test_stats_pagination_query_defaults() {
        let json = r#"{}"#;
        let query: StatsPaginationQuery = serde_json::from_str(json).unwrap();
        assert!(query.page.is_none());
        assert!(query.per_page.is_none());
    }

    #[test]
    fn test_stats_pagination_query_with_values() {
        let json = r#"{"page": 2, "per_page": 100}"#;
        let query: StatsPaginationQuery = serde_json::from_str(json).unwrap();
        assert_eq!(query.page, Some(2));
        assert_eq!(query.per_page, Some(100));
    }

    #[test]
    fn test_write_traefik_env_request_deserialize() {
        let json = r#"{"env": {"TRAEFIK_LOG_LEVEL": "DEBUG", "TRAEFIK_API": "true"}}"#;
        let req: WriteTraefikEnvRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.env.get("TRAEFIK_LOG_LEVEL"), Some(&"DEBUG".to_string()));
        assert_eq!(req.env.get("TRAEFIK_API"), Some(&"true".to_string()));
    }

    #[test]
    fn test_update_log_cleanup_cron_persistence_serialization() {
        // Verify the cron expression is a valid string
        let req = UpdateLogCleanupRequest { cron_expression: "0 */6 * * *".to_string() };
        assert_eq!(req.cron_expression, "0 */6 * * *");
    }

    #[test]
    fn test_settings_response_serialization() {
        let resp = SettingsResponse {
            server_ip: Some("192.168.1.1".to_string()),
            host: Some("example.com".to_string()),
            https: true,
            lets_encrypt_email: Some("admin@example.com".to_string()),
            enable_docker_cleanup: true,
            traefik_dashboard: Some(true),
            instance_timezone: "Asia/Tokyo".to_string(),
            allow_privileged_container_options: false,
            max_restart_count: oxploy_domain::status::DEFAULT_MAX_RESTART_COUNT,
            max_upload_size_mb: oxploy_infra::upload::DEFAULT_MAX_UPLOAD_SIZE_MB,
            rollback_retention_count: oxploy_domain::rollback::DEFAULT_ROLLBACK_RETENTION_COUNT,
            remote_servers_only: false,
            is_registration_enabled: true,
            is_passkey_enabled: true,
            api_allowed_ips: Vec::new(),
            error: None,
            managed_dns: None,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["server_ip"], "192.168.1.1");
        assert_eq!(json["host"], "example.com");
        assert_eq!(json["https"], true);
        assert_eq!(json["lets_encrypt_email"], "admin@example.com");
        assert_eq!(json["enable_docker_cleanup"], true);
        assert_eq!(json["instance_timezone"], "Asia/Tokyo");
    }

    #[test]
    fn test_settings_response_defaults() {
        let resp = SettingsResponse {
            server_ip: None,
            host: None,
            https: false,
            lets_encrypt_email: None,
            enable_docker_cleanup: false,
            traefik_dashboard: None,
            instance_timezone: "UTC".to_string(),
            allow_privileged_container_options: false,
            max_restart_count: oxploy_domain::status::DEFAULT_MAX_RESTART_COUNT,
            max_upload_size_mb: oxploy_infra::upload::DEFAULT_MAX_UPLOAD_SIZE_MB,
            rollback_retention_count: oxploy_domain::rollback::DEFAULT_ROLLBACK_RETENTION_COUNT,
            remote_servers_only: false,
            is_registration_enabled: true,
            is_passkey_enabled: true,
            api_allowed_ips: Vec::new(),
            error: None,
            managed_dns: None,
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert!(json["server_ip"].is_null());
        assert!(json["host"].is_null());
        assert!(!json["https"].as_bool().unwrap());
    }

    #[test]
    fn test_update_settings_request_deserialize() {
        let json = r#"{"server_ip":"10.0.0.1","host":"oxploy.test","https":true}"#;
        let req: UpdateSettingsRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.server_ip, Some("10.0.0.1".to_string()));
        assert_eq!(req.host, Some("oxploy.test".to_string()));
        assert_eq!(req.https, Some(true));
        assert!(req.lets_encrypt_email.is_none());
    }

    #[test]
    fn test_toggle_dashboard_request_deserialize() {
        let json = r#"{"enabled": true}"#;
        let req: ToggleDashboardRequest = serde_json::from_str(json).unwrap();
        assert!(req.enabled);
    }

    #[test]
    fn test_update_traefik_config_request_deserialize() {
        let json = r#"{"config": "api:\n  dashboard: true"}"#;
        let req: UpdateTraefikConfigRequest = serde_json::from_str(json).unwrap();
        assert!(req.config.contains("dashboard"));
    }

    #[test]
    fn test_read_traefik_file_query_deserialize() {
        let json = r#"{"path": "dynamic/myapp.yml"}"#;
        let req: ReadTraefikFileQuery = serde_json::from_str(json).unwrap();
        assert_eq!(req.path, "dynamic/myapp.yml");
    }

    #[test]
    fn test_update_traefik_file_request_deserialize() {
        let json = r#"{"path": "dynamic/app.yml", "content": "http:\n  routers: {}"}"#;
        let req: UpdateTraefikFileRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.path, "dynamic/app.yml");
        assert!(req.content.contains("routers"));
    }

    #[test]
    fn test_build_types_response_serialization() {
        let resp = BuildTypesResponse {
            supported: vec!["Dockerfile".to_string()],
            unsupported: vec!["HerokuBuildpacks".to_string()],
        };
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["supported"][0], "Dockerfile");
        assert_eq!(json["unsupported"][0], "HerokuBuildpacks");
    }

    #[test]
    fn test_assign_domain_request_deserialize() {
        let json = r#"{"host":"oxploy.example.com","lets_encrypt_email":"admin@example.com","https":true}"#;
        let req: AssignDomainRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.host, "oxploy.example.com");
        assert_eq!(req.lets_encrypt_email, Some("admin@example.com".to_string()));
        assert_eq!(req.https, Some(true));
    }

    #[test]
    fn test_assign_domain_request_minimal() {
        let json = r#"{"host":"oxploy.test"}"#;
        let req: AssignDomainRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.host, "oxploy.test");
        assert!(req.lets_encrypt_email.is_none());
        assert!(req.https.is_none());
    }

    #[test]
    fn test_update_server_ip_request_deserialize() {
        let json = r#"{"server_ip": "203.0.113.50"}"#;
        let req: UpdateServerIpRequest = serde_json::from_str(json).unwrap();
        assert_eq!(req.server_ip, "203.0.113.50");
    }

    #[test]
    fn test_save_ssh_key_request_deserialize() {
        let json = r#"{"private_key": "-----BEGIN OPENSSH PRIVATE KEY-----\ntest\n-----END OPENSSH PRIVATE KEY-----"}"#;
        let req: SaveSshKeyRequest = serde_json::from_str(json).unwrap();
        assert!(req.private_key.contains("BEGIN OPENSSH"));
    }

    #[test]
    fn test_update_cleanup_request_deserialize() {
        let json = r#"{"enabled": true}"#;
        let req: UpdateCleanupRequest = serde_json::from_str(json).unwrap();
        assert!(req.enabled);
    }

    #[test]
    fn test_write_traefik_env_request_empty() {
        let json = r#"{"env": {}}"#;
        let req: WriteTraefikEnvRequest = serde_json::from_str(json).unwrap();
        assert!(req.env.is_empty());
    }

    // ---- traefik.env round-trip + merged proxy env ----

    use crate::routers::proxy_sync::{
        env_lines_to_map, generic_proxy_env, merged_proxy_env_from, read_env_file_lines,
    };

    #[test]
    fn traefik_env_file_round_trips_saved_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("traefik.env");
        std::fs::write(
            &path,
            b"TRAEFIK_LOG_LEVEL=DEBUG\n\n# comment\nTRAEFIK_API_DASHBOARD=true\n",
        )
        .unwrap();

        let lines = read_env_file_lines(&path);
        assert_eq!(lines, vec!["TRAEFIK_LOG_LEVEL=DEBUG", "TRAEFIK_API_DASHBOARD=true"]);
        let map = env_lines_to_map(&lines);
        assert_eq!(map.get("TRAEFIK_LOG_LEVEL").map(String::as_str), Some("DEBUG"));
        assert_eq!(map.get("TRAEFIK_API_DASHBOARD").map(String::as_str), Some("true"));
    }

    #[test]
    fn generic_proxy_env_reads_data_dir_traefik_env() {
        let tmp = tempfile::tempdir().unwrap();
        let traefik_dir = tmp.path().join("traefik");
        std::fs::create_dir_all(&traefik_dir).unwrap();
        std::fs::write(traefik_dir.join("traefik.env"), b"MY_KEY=my-value\n").unwrap();

        let env = generic_proxy_env(tmp.path().to_str().unwrap());
        assert_eq!(env.get("MY_KEY").map(String::as_str), Some("my-value"));
        // Missing file must degrade to an empty map, never panic.
        assert!(generic_proxy_env("/nonexistent-oxploy-data").is_empty());
    }

    #[test]
    fn merged_proxy_env_feeds_both_files_with_dns_credentials_winning() {
        let tmp = tempfile::tempdir().unwrap();
        let traefik_dir = tmp.path().join("traefik");
        std::fs::create_dir_all(&traefik_dir).unwrap();
        std::fs::write(
            traefik_dir.join("traefik.env"),
            b"TRAEFIK_LOG_LEVEL=DEBUG\nCF_DNS_API_TOKEN=stale-admin-token\n",
        )
        .unwrap();
        let dns_file = tmp.path().join("dns-challenge.env");
        std::fs::write(&dns_file, b"CF_DNS_API_TOKEN=fresh-credential\n").unwrap();

        let merged = merged_proxy_env_from(tmp.path().to_str().unwrap(), &dns_file);
        assert_eq!(merged.get("TRAEFIK_LOG_LEVEL").map(String::as_str), Some("DEBUG"));
        // Credential file wins on conflicts — clobbering it would break cert issuance.
        assert_eq!(merged.get("CF_DNS_API_TOKEN").map(String::as_str), Some("fresh-credential"));
    }

    /// Container-spec level proof of env delivery: the merged map — read
    /// from BOTH traefik.env AND the dns-challenge credential file, exactly
    /// what the POST /settings/traefik-env apply step and the DNS-01 flow
    /// pass to `container_spec_with_env` — lands in the container spec's env
    /// with the traefik.env entries AND the credentials present.
    #[test]
    fn container_spec_carries_merged_proxy_env() {
        let tmp = tempfile::tempdir().unwrap();
        let traefik_dir = tmp.path().join("traefik");
        std::fs::create_dir_all(&traefik_dir).unwrap();
        std::fs::write(
            traefik_dir.join("traefik.env"),
            b"OXPLOY_PROOF_KEY=proof-value\nTRAEFIK_LOG_LEVEL=DEBUG\n",
        )
        .unwrap();
        let dns_file = tmp.path().join("dns-challenge.env");
        std::fs::write(&dns_file, b"CF_DNS_API_TOKEN=cred-token\n").unwrap();

        let merged = merged_proxy_env_from(tmp.path().to_str().unwrap(), &dns_file);
        let spec = oxploy_traefik::TraefikProxy::default().container_spec_with_env(
            std::path::Path::new("/etc/oxploy/traefik"),
            "oxploy-network",
            merged,
        );
        // traefik.env entry...
        assert_eq!(spec.env.get("OXPLOY_PROOF_KEY").map(String::as_str), Some("proof-value"));
        assert_eq!(spec.env.get("TRAEFIK_LOG_LEVEL").map(String::as_str), Some("DEBUG"));
        // ...AND the dns-challenge credential.
        assert_eq!(spec.env.get("CF_DNS_API_TOKEN").map(String::as_str), Some("cred-token"));
        assert_eq!(spec.name, oxploy_traefik::TRAEFIK_CONTAINER_NAME);
    }

    // ---- dashboard static-config flag ----

    #[test]
    fn set_dashboard_flag_flips_api_dashboard_and_preserves_other_fields() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("traefik.yml");
        std::fs::write(
            &path,
            "providers:\n  file:\n    directory: /etc/oxploy/traefik/dynamic\n\napi:\n  insecure: true\n\nentryPoints:\n  web:\n    address: \":80\"\n",
        )
        .unwrap();

        set_dashboard_flag(&path, true).unwrap();
        let after_on: serde_yaml::Value =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after_on["api"]["dashboard"], serde_yaml::Value::Bool(true));
        // Templated/unknown fields survive the surgical edit.
        assert_eq!(after_on["api"]["insecure"], serde_yaml::Value::Bool(true));
        assert_eq!(after_on["entryPoints"]["web"]["address"], ":80");
        assert_eq!(after_on["providers"]["file"]["directory"], "/etc/oxploy/traefik/dynamic");

        set_dashboard_flag(&path, false).unwrap();
        let after_off: serde_yaml::Value =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after_off["api"]["dashboard"], serde_yaml::Value::Bool(false));
    }

    #[test]
    fn set_dashboard_flag_creates_api_block_when_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("traefik.yml");
        std::fs::write(&path, "providers:\n  file:\n    directory: /d\n").unwrap();

        set_dashboard_flag(&path, true).unwrap();
        let after: serde_yaml::Value =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after["api"]["dashboard"], serde_yaml::Value::Bool(true));
    }

    #[test]
    fn set_dashboard_flag_is_noop_without_file() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("missing.yml");
        // Must not error and must not create the file.
        set_dashboard_flag(&path, true).unwrap();
        assert!(!path.exists());
    }
}
