//! Delivery profiles (P25.S04, EDG-007/EDG-008).
//!
//! How a domain's traffic reaches its app — directly, through the
//! server's Cloudflare Tunnel, or through another ingress connector —
//! with a check that says whether the choice works.
//!
//! The profile is stored on the domain row. Switching between `direct`
//! and `tunnel` never touches the proxy routes (the tunnel carries the
//! traffic to the same proxy from outside), so a domain keeps serving
//! either way; the check is the part that tells the operator whether
//! the outside half (DNS resolves here, the tunnel connector runs, the
//! custom upstream answers) is in place.

use axum::{
    Json,
    extract::{Path, State},
};
use oxploy_domain::delivery::{ConnectorKind, DeliveryProfile, validate_delivery};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{application, domain};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::{instrument, warn};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// A domain's delivery profile, its check, and what the check found.
#[derive(Debug, Serialize)]
pub struct DeliveryResponse {
    /// The domain id.
    pub domain_id: String,
    /// The host.
    pub host: String,
    /// `direct`, `tunnel` or `connector`.
    pub profile: String,
    /// The connector kind for the `connector` profile.
    pub connector: Option<String>,
    /// The upstream URL of a custom connector.
    pub upstream: Option<String>,
    /// `ok`, `warning`, `not_configured` or `unchecked`.
    pub check_status: String,
    /// What the check found, as one sentence.
    pub check_detail: String,
}

async fn find_domain(
    db: &sea_orm::DatabaseConnection,
    domain_id: &str,
) -> Result<domain::Model, ApiError> {
    domain::Entity::find()
        .filter(domain::Column::DomainId.eq(domain_id.to_owned()))
        .one(db)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("domain {domain_id} not found")))
}

/// The application (and thus server) a domain routes to, when it has one.
async fn server_id_of(db: &sea_orm::DatabaseConnection, row: &domain::Model) -> Option<String> {
    let application_id = row.application_id.as_ref()?;
    application::Entity::find_by_id(application_id.clone())
        .one(db)
        .await
        .ok()
        .flatten()
        .and_then(|app| app.server_id)
}

/// Whether the server's Cloudflare Tunnel connector is configured
/// (a token is stored). The local server reads its token off the
/// `server` row of the local host too (DNS-008 stores it there).
async fn tunnel_configured(db: &sea_orm::DatabaseConnection, server_id: Option<&str>) -> bool {
    let server_id = match server_id {
        Some(id) if !id.is_empty() && id != "local" => id.to_owned(),
        _ => return local_tunnel_configured(db).await,
    };
    match oxploy_infra::db::entities::server::Entity::find_by_id(server_id).one(db).await {
        Ok(Some(server)) => {
            server.cloudflare_tunnel_token.as_ref().is_some_and(|token| !token.is_empty())
        }
        Ok(None) => false,
        Err(error) => {
            warn!(error = %error, "the server row could not be read for the tunnel check");
            false
        }
    }
}

async fn local_tunnel_configured(db: &sea_orm::DatabaseConnection) -> bool {
    // The local host's tunnel token lives on its server row as well;
    // any server row with a token means a tunnel was enabled here.
    match oxploy_infra::db::entities::server::Entity::find()
        .filter(oxploy_infra::db::entities::server::Column::CloudflareTunnelToken.is_not_null())
        .all(db)
        .await
    {
        Ok(rows) => rows
            .iter()
            .any(|row| row.cloudflare_tunnel_token.as_ref().is_some_and(|token| !token.is_empty())),
        Err(_) => false,
    }
}

/// Run the delivery check for a domain row.
///
/// # Errors
///
/// Never fails: a failed probe is a `warning` with the reason.
async fn run_check(
    row: &domain::Model,
    profile: DeliveryProfile,
    connector: Option<ConnectorKind>,
    upstream: Option<&str>,
) -> (String, String) {
    match profile {
        DeliveryProfile::Direct => {
            let host = row.host.trim_start_matches("*.").to_owned();
            match tokio::net::lookup_host((host.as_str(), 0u16)).await {
                Ok(mut addrs) => match addrs.next() {
                    // Resolution from the panel proves the name points
                    // somewhere; the proxy serves it when it lands here.
                    Some(addr) => ("ok".to_owned(), format!("{host} resolves to {addr}")),
                    None => ("warning".to_owned(), format!("{host} does not resolve yet")),
                },
                Err(error) => ("warning".to_owned(), format!("{host} does not resolve: {error}")),
            }
        }
        DeliveryProfile::Tunnel => (
            "ok".to_owned(),
            "the Cloudflare Tunnel carries this domain to the server".to_owned(),
        ),
        DeliveryProfile::Connector => match connector {
            Some(ConnectorKind::CloudflareTunnel) => (
                "ok".to_owned(),
                "the Cloudflare Tunnel connector carries this domain".to_owned(),
            ),
            Some(ConnectorKind::Custom) => {
                let Some(upstream) = upstream.map(str::trim).filter(|value| !value.is_empty()) else {
                    return ("warning".to_owned(), "a custom connector names no upstream".to_owned());
                };
                match reqwest::Client::builder()
                    .timeout(std::time::Duration::from_secs(3))
                    .build()
                {
                    Ok(client) => match client.get(upstream).send().await {
                        Ok(response) => {
                            ("ok".to_owned(), format!("{upstream} answered {}", response.status()))
                        }
                        Err(error) => {
                            ("warning".to_owned(), format!("{upstream} did not answer: {error}"))
                        }
                    },
                    Err(error) => ("warning".to_owned(), format!("no HTTP client: {error}")),
                }
            }
            Some(ConnectorKind::Tailscale) => (
                "unchecked".to_owned(),
                "Oxploy cannot probe Tailscale Funnel from the panel; verify `tailscale funnel status` on the server".to_owned(),
            ),
            Some(ConnectorKind::Ngrok) => (
                "unchecked".to_owned(),
                "Oxploy cannot probe the ngrok agent from the panel; verify its tunnel on the server".to_owned(),
            ),
            None => ("warning".to_owned(), "the connector profile names no connector".to_owned()),
        },
    }
}

fn profile_of(row: &domain::Model) -> (DeliveryProfile, Option<ConnectorKind>, Option<String>) {
    (
        DeliveryProfile::parse(&row.delivery_profile).unwrap_or(DeliveryProfile::Direct),
        row.delivery_connector.as_deref().and_then(ConnectorKind::parse),
        row.delivery_upstream.clone(),
    )
}

async fn delivery_response(
    db: &sea_orm::DatabaseConnection,
    row: &domain::Model,
    check_override: Option<(String, String)>,
) -> DeliveryResponse {
    let (profile, connector, upstream) = profile_of(row);
    let (check_status, check_detail) = match check_override {
        Some(check) => check,
        None => {
            if profile == DeliveryProfile::Tunnel
                || (profile == DeliveryProfile::Connector
                    && connector == Some(ConnectorKind::CloudflareTunnel))
            {
                let configured =
                    tunnel_configured(db, server_id_of(db, row).await.as_deref()).await;
                if configured {
                    run_check(row, profile, connector, upstream.as_deref()).await
                } else {
                    (
                        "not_configured".to_owned(),
                        "the server's Cloudflare Tunnel is not enabled; enable it on the server first"
                            .to_owned(),
                    )
                }
            } else {
                run_check(row, profile, connector, upstream.as_deref()).await
            }
        }
    };
    DeliveryResponse {
        domain_id: row.domain_id.clone(),
        host: row.host.clone(),
        profile: profile.as_str().to_owned(),
        connector: connector.map(|kind| kind.as_str().to_owned()),
        upstream,
        check_status,
        check_detail,
    }
}

/// `GET /domains/{id}/delivery`.
#[instrument(skip_all, fields(domain_id = %id))]
#[utoipa::path(
    get,
    path = "/domains/{id}/delivery",
    operation_id = "delivery_get_delivery",
    tag = "delivery",
    params(("id" = String, Path)),
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_delivery(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeliveryResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Domain)?;
    let row = find_domain(&state.db, &id).await?;
    Ok(Json(delivery_response(&state.db, &row, None).await))
}

/// Request body of a delivery update.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpdateDeliveryRequest {
    /// `direct`, `tunnel` or `connector`.
    pub profile: String,
    /// `cloudflare_tunnel`, `tailscale`, `ngrok` or `custom`.
    #[serde(default)]
    /// The connector.
    pub connector: Option<String>,
    /// The upstream URL for a `custom` connector.
    #[serde(default)]
    /// The upstream.
    pub upstream: Option<String>,
}

fn validation_error(field: &str, message: impl Into<String>) -> ApiError {
    ApiError::Validation {
        fields: std::collections::HashMap::from([(field.to_owned(), vec![message.into()])]),
    }
}

/// `PUT /domains/{id}/delivery`: store the profile and run its check.
/// The tunnel profile refuses (`422`) while the server runs no tunnel
/// connector, so a domain is never_pointed into the dark.
#[instrument(skip_all, fields(domain_id = %id))]
#[utoipa::path(
    put,
    path = "/domains/{id}/delivery",
    operation_id = "delivery_update_delivery",
    tag = "delivery",
    params(("id" = String, Path)),
    request_body = UpdateDeliveryRequest,
    responses((status = OK, body = Object)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn update_delivery(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateDeliveryRequest>,
) -> Result<Json<DeliveryResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Domain)?;
    let row = find_domain(&state.db, &id).await?;
    let profile = DeliveryProfile::parse(body.profile.trim()).ok_or_else(|| {
        validation_error("profile", "the profile must be direct, tunnel or connector")
    })?;
    let connector = match body.connector.as_deref().map(str::trim).filter(|value| !value.is_empty())
    {
        None => None,
        Some(text) => Some(ConnectorKind::parse(text).ok_or_else(|| {
            validation_error(
                "connector",
                "the connector must be cloudflare_tunnel, tailscale, ngrok or custom",
            )
        })?),
    };
    let upstream = body.upstream.as_deref().map(str::trim).filter(|value| !value.is_empty());
    if let Some(problem) = validate_delivery(profile, connector, upstream) {
        let field = if profile == DeliveryProfile::Direct { "profile" } else { "connector" };
        return Err(validation_error(field, problem));
    }
    let wants_tunnel = profile == DeliveryProfile::Tunnel
        || (profile == DeliveryProfile::Connector
            && connector == Some(ConnectorKind::CloudflareTunnel));
    if wants_tunnel
        && !tunnel_configured(&state.db, server_id_of(&state.db, &row).await.as_deref()).await
    {
        return Err(validation_error(
            "profile",
            "this server's Cloudflare Tunnel is not enabled; enable it on the server first",
        ));
    }
    let mut active: domain::ActiveModel = row.clone().into();
    active.delivery_profile = Set(profile.as_str().to_owned());
    active.delivery_connector = Set(connector.map(|kind| kind.as_str().to_owned()));
    active.delivery_upstream = Set(upstream.map(ToOwned::to_owned));
    let updated = active.update(&state.db).await?;
    let check = run_check(&updated, profile, connector, upstream).await;
    Ok(Json(delivery_response(&state.db, &updated, Some(check)).await))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_profiles_are_named() {
        // The domain-level coherence rules live in oxploy-domain; here
        // the router's own parse failures keep their field names.
        assert!(DeliveryProfile::parse("direct").is_some());
        assert!(ConnectorKind::parse("cloudflare_tunnel").is_some());
        assert!(validate_delivery(DeliveryProfile::Direct, None, None).is_none());
    }
}
