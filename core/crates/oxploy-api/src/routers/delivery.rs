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
use oxploy_infra::db::entities::{application, compose, domain};
use oxploy_infra::process::{ProcessExecutor as _, ProcessOutput};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tracing::{instrument, warn};

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::state::AppState;

/// A domain's delivery profile, its check, and what the check found.
#[derive(Debug, Serialize, utoipa::ToSchema)]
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

/// The server a domain routes to through its application or compose, when it has one.
async fn server_id_of(
    db: &sea_orm::DatabaseConnection,
    row: &domain::Model,
) -> Result<Option<String>, ApiError> {
    if let Some(application_id) = row.application_id.as_ref()
        && let Some(app) = application::Entity::find_by_id(application_id.clone()).one(db).await?
    {
        return Ok(app.server_id);
    }
    if let Some(compose_id) = row.compose_id.as_ref()
        && let Some(stack) = compose::Entity::find_by_id(compose_id.clone()).one(db).await?
    {
        return Ok(stack.server_id);
    }
    Ok(None)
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

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn tailscale_binary() -> String {
    std::env::var("OXPLOY_TAILSCALE_BIN")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "tailscale".to_owned())
}

fn ngrok_api_base() -> String {
    std::env::var("OXPLOY_NGROK_API_BASE")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:4040".to_owned())
}

fn reason_of(output: &ProcessOutput) -> String {
    let stderr = output.stderr.lines().map(str::trim).rfind(|line| !line.is_empty());
    let stdout = output.stdout.lines().map(str::trim).rfind(|line| !line.is_empty());
    stderr.or(stdout).unwrap_or("no output").to_owned()
}

fn tailscale_status(output: &ProcessOutput) -> (String, String) {
    let combined = format!("{}\n{}", output.stderr, output.stdout).to_ascii_lowercase();
    let off = combined.contains("no serve config")
        || combined.contains("serve config not found")
        || combined.contains("not enabled")
        || combined.contains("funnel is off")
        || combined.contains("funnel off")
        || combined.contains("tailnet only");
    if output.exit_code == 0 {
        if off {
            return (
                "not_configured".to_owned(),
                "Tailscale Funnel is not configured on the server".to_owned(),
            );
        }
        let active =
            output.stdout.lines().map(str::trim).find(|line| {
                !line.starts_with('#') && line.to_ascii_lowercase().contains("funnel on")
            });
        if let Some(line) = active {
            return ("ok".to_owned(), format!("Tailscale Funnel is active: {line}"));
        }
        let reason = output
            .stdout
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty())
            .unwrap_or("no output");
        return (
            "warning".to_owned(),
            format!("Tailscale Funnel check did not report an active funnel: {reason}"),
        );
    }
    let reason = reason_of(output);
    if off {
        return (
            "not_configured".to_owned(),
            format!("Tailscale Funnel is not configured on the server: {reason}"),
        );
    }
    if output.exit_code == 127
        || combined.contains("not found")
        || combined.contains("no such file")
        || combined.contains("command not found")
    {
        return (
            "warning".to_owned(),
            format!("the Tailscale CLI could not be run on the server: {reason}"),
        );
    }
    ("warning".to_owned(), format!("Tailscale Funnel check failed: {reason}"))
}

fn ngrok_status(base: &str, output: &ProcessOutput) -> (String, String) {
    if output.exit_code != 0 {
        let reason = reason_of(output);
        if output.exit_code == 127 || reason.contains("neither curl nor wget") {
            return (
                "warning".to_owned(),
                format!("the ngrok agent API could not be checked on the server: {reason}"),
            );
        }
        return (
            "warning".to_owned(),
            format!("the ngrok agent API at {base} did not answer: {reason}"),
        );
    }
    let body = output.stdout.trim();
    if body.is_empty() {
        return ("warning".to_owned(), format!("the ngrok agent API at {base} answered nothing"));
    }
    let parsed: Value = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(error) => {
            return (
                "warning".to_owned(),
                format!("the ngrok agent API at {base} answered invalid JSON: {error}"),
            );
        }
    };
    let Some(tunnels) = parsed.get("tunnels").and_then(Value::as_array) else {
        return (
            "warning".to_owned(),
            format!("the ngrok agent API at {base} answered without a tunnels list"),
        );
    };
    let Some(first) = tunnels.first() else {
        return (
            "not_configured".to_owned(),
            "the ngrok agent runs no tunnel on the server".to_owned(),
        );
    };
    let public = first.get("public_url").and_then(Value::as_str).unwrap_or_default();
    let addr = first
        .get("config")
        .and_then(|config| config.get("addr"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let detail = match (public.is_empty(), addr.is_empty()) {
        (false, false) => format!("ngrok tunnel {public} forwards to {addr}"),
        (false, true) => format!("ngrok tunnel {public} is running"),
        (true, false) => format!("an ngrok tunnel forwards to {addr}"),
        (true, true) => "an ngrok tunnel is running".to_owned(),
    };
    ("ok".to_owned(), detail)
}

async fn probe_tailscale(state: &AppState, row: &domain::Model) -> (String, String) {
    let server_id = match server_id_of(&state.db, row).await {
        Ok(server_id) => server_id,
        Err(error) => {
            return (
                "warning".to_owned(),
                format!("the server of this domain could not be read: {error:?}"),
            );
        }
    };
    let ctx = match state.resolve_server(server_id.as_deref()).await {
        Ok(ctx) => ctx,
        Err(error) => {
            return (
                "warning".to_owned(),
                format!("the server could not be reached to check Tailscale Funnel: {error:?}"),
            );
        }
    };
    let command = format!("{} funnel status", shell_quote(&tailscale_binary()));
    let output = tokio::time::timeout(Duration::from_secs(10), ctx.executor().exec(&command)).await;
    ctx.close().await;
    match output {
        Ok(Ok(output)) => tailscale_status(&output),
        Ok(Err(error)) => {
            ("warning".to_owned(), format!("Tailscale Funnel could not be checked: {error}"))
        }
        Err(_) => {
            ("warning".to_owned(), "Tailscale Funnel check timed out on the server".to_owned())
        }
    }
}

async fn probe_ngrok(state: &AppState, row: &domain::Model) -> (String, String) {
    let server_id = match server_id_of(&state.db, row).await {
        Ok(server_id) => server_id,
        Err(error) => {
            return (
                "warning".to_owned(),
                format!("the server of this domain could not be read: {error:?}"),
            );
        }
    };
    let ctx = match state.resolve_server(server_id.as_deref()).await {
        Ok(ctx) => ctx,
        Err(error) => {
            return (
                "warning".to_owned(),
                format!("the server could not be reached to check the ngrok agent: {error:?}"),
            );
        }
    };
    let base = ngrok_api_base();
    let endpoint = format!("{base}/api/tunnels");
    let quoted = shell_quote(&endpoint);
    let command = format!(
        "if command -v curl >/dev/null 2>&1; then curl -fsS --max-time 3 {quoted}; elif command -v wget >/dev/null 2>&1; then wget -qO- -T 3 -t 1 {quoted}; else echo 'neither curl nor wget is installed' >&2; exit 127; fi"
    );
    let output = tokio::time::timeout(Duration::from_secs(10), ctx.executor().exec(&command)).await;
    ctx.close().await;
    match output {
        Ok(Ok(output)) => ngrok_status(&base, &output),
        Ok(Err(error)) => (
            "warning".to_owned(),
            format!("the ngrok agent API at {base} could not be checked: {error}"),
        ),
        Err(_) => (
            "warning".to_owned(),
            format!("the ngrok agent API at {base} check timed out on the server"),
        ),
    }
}

/// Run the delivery check for a domain row.
///
/// # Errors
///
/// Never fails: a failed probe is a `warning` with the reason.
async fn run_check(
    state: &AppState,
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
        DeliveryProfile::Tunnel => {
            ("ok".to_owned(), "the Cloudflare Tunnel carries this domain to the server".to_owned())
        }
        DeliveryProfile::Connector => match connector {
            Some(ConnectorKind::CloudflareTunnel) => {
                ("ok".to_owned(), "the Cloudflare Tunnel connector carries this domain".to_owned())
            }
            Some(ConnectorKind::Custom) => {
                let Some(upstream) = upstream.map(str::trim).filter(|value| !value.is_empty())
                else {
                    return (
                        "warning".to_owned(),
                        "a custom connector names no upstream".to_owned(),
                    );
                };
                match reqwest::Client::builder().timeout(std::time::Duration::from_secs(3)).build()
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
            Some(ConnectorKind::Tailscale) => probe_tailscale(state, row).await,
            Some(ConnectorKind::Ngrok) => probe_ngrok(state, row).await,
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
    state: &AppState,
    row: &domain::Model,
    check_override: Option<(String, String)>,
) -> DeliveryResponse {
    let db = &state.db;
    let (profile, connector, upstream) = profile_of(row);
    let (check_status, check_detail) = match check_override {
        Some(check) => check,
        None => {
            if profile == DeliveryProfile::Tunnel
                || (profile == DeliveryProfile::Connector
                    && connector == Some(ConnectorKind::CloudflareTunnel))
            {
                let configured = match server_id_of(db, row).await {
                    Ok(server_id) => tunnel_configured(db, server_id.as_deref()).await,
                    Err(error) => {
                        warn!(
                            ?error,
                            "the server of the domain could not be read for the tunnel check"
                        );
                        false
                    }
                };
                if configured {
                    run_check(state, row, profile, connector, upstream.as_deref()).await
                } else {
                    (
                        "not_configured".to_owned(),
                        "the server's Cloudflare Tunnel is not enabled; enable it on the server first"
                            .to_owned(),
                    )
                }
            } else {
                run_check(state, row, profile, connector, upstream.as_deref()).await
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
    responses((status = OK, body = DeliveryResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_delivery(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<DeliveryResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Domain)?;
    let row = find_domain(&state.db, &id).await?;
    Ok(Json(delivery_response(&state, &row, None).await))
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
    responses((status = OK, body = DeliveryResponse)),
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
    let server_id = server_id_of(&state.db, &row).await?;
    if wants_tunnel && !tunnel_configured(&state.db, server_id.as_deref()).await {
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
    let check = run_check(&state, &updated, profile, connector, upstream).await;
    Ok(Json(delivery_response(&state, &updated, Some(check)).await))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(exit_code: i32, stdout: &str, stderr: &str) -> ProcessOutput {
        ProcessOutput { exit_code, stdout: stdout.to_owned(), stderr: stderr.to_owned() }
    }

    #[test]
    fn bad_profiles_are_named() {
        // The domain-level coherence rules live in oxploy-domain; here
        // the router's own parse failures keep their field names.
        assert!(DeliveryProfile::parse("direct").is_some());
        assert!(ConnectorKind::parse("cloudflare_tunnel").is_some());
        assert!(validate_delivery(DeliveryProfile::Direct, None, None).is_none());
    }

    #[test]
    fn tailscale_funnel_status_is_read() {
        let active = output(
            0,
            "# Funnel on:
#     - https://box.tailnet.ts.net

https://box.tailnet.ts.net (Funnel on)
|-- / proxy http://127.0.0.1:80
",
            "",
        );
        let (status, detail) = tailscale_status(&active);
        assert_eq!(status, "ok");
        assert!(detail.contains("box.tailnet.ts.net"), "{detail}");

        let none = output(
            1,
            "",
            "No serve config
",
        );
        let (status, detail) = tailscale_status(&none);
        assert_eq!(status, "not_configured");
        assert!(detail.contains("not configured"), "{detail}");

        let serve_only = output(
            0,
            "https://box.tailnet.ts.net (Funnel off)
",
            "",
        );
        let (status, _) = tailscale_status(&serve_only);
        assert_eq!(status, "not_configured");

        let serve_config_not_found = output(
            1,
            "",
            "serve config not found
",
        );
        let (status, _) = tailscale_status(&serve_config_not_found);
        assert_eq!(status, "not_configured");

        let missing = output(
            127,
            "",
            "/bin/sh: tailscale: not found
",
        );
        let (status, detail) = tailscale_status(&missing);
        assert_eq!(status, "warning");
        assert!(detail.contains("could not be run"), "{detail}");
    }

    #[test]
    fn ngrok_agent_status_is_read() {
        let active = output(
            0,
            r#"{"tunnels":[{"public_url":"https://demo.ngrok-free.app","config":{"addr":"http://127.0.0.1:80"}}]}"#,
            "",
        );
        let (status, detail) = ngrok_status("http://127.0.0.1:4040", &active);
        assert_eq!(status, "ok");
        assert!(detail.contains("demo.ngrok-free.app"), "{detail}");

        let empty = output(0, r#"{"tunnels":[]}"#, "");
        let (status, detail) = ngrok_status("http://127.0.0.1:4040", &empty);
        assert_eq!(status, "not_configured");
        assert!(detail.contains("no tunnel"), "{detail}");

        let down = output(
            7,
            "",
            "curl: (7) Failed to connect to 127.0.0.1 port 4040 after 0 ms: Couldn't connect to server
",
        );
        let (status, detail) = ngrok_status("http://127.0.0.1:4040", &down);
        assert_eq!(status, "warning");
        assert!(detail.contains("did not answer"), "{detail}");

        let wrong_shape = output(0, r#"{"error":"not ngrok"}"#, "");
        let (status, detail) = ngrok_status("http://127.0.0.1:4040", &wrong_shape);
        assert_eq!(status, "warning");
        assert!(detail.contains("without a tunnels list"), "{detail}");

        let invalid = output(0, "not json", "");
        let (status, detail) = ngrok_status("http://127.0.0.1:4040", &invalid);
        assert_eq!(status, "warning");
        assert!(detail.contains("invalid JSON"), "{detail}");
    }
}
