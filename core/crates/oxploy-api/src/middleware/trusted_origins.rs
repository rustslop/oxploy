use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method, header};
use axum::middleware::Next;
use axum::response::Response;
use oxploy_infra::db::services::core::find_web_server_settings;
use tracing::instrument;

use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scheme {
    Http,
    Https,
}

/// An origin a list entry or the `Origin` header names: `scheme://host[:port]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    scheme: Scheme,
    host: String,
    port: Option<u16>,
}

impl Origin {
    /// `None` for anything but an `http` or `https` origin on its own: a
    /// path, a query, credentials or another scheme do not make one.
    pub fn parse(value: &str) -> Option<Self> {
        let url = url::Url::parse(value.trim()).ok()?;
        let scheme = match url.scheme() {
            "http" => Scheme::Http,
            "https" => Scheme::Https,
            _ => return None,
        };
        if url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return None;
        }
        Some(Self { scheme, host: url.host_str()?.to_owned(), port: url.port() })
    }

    /// Whether an entry of the list names origin(s): an `http(s)://` origin,
    /// or a bare IP, which trusts that address over `http` and over `https`.
    pub fn is_list_entry(entry: &str) -> bool {
        !Self::of_entry(entry).is_empty()
    }

    fn of_entry(entry: &str) -> Vec<Self> {
        if let Ok(ip) = entry.trim().parse::<std::net::IpAddr>() {
            let host = match ip {
                std::net::IpAddr::V4(_) => ip.to_string(),
                std::net::IpAddr::V6(_) => format!("[{ip}]"),
            };
            return [Scheme::Http, Scheme::Https]
                .into_iter()
                .map(|scheme| Self { scheme, host: host.clone(), port: None })
                .collect();
        }
        Self::parse(entry).into_iter().collect()
    }

    fn is_in(&self, entries: &[String]) -> bool {
        entries.iter().flat_map(|entry| Self::of_entry(entry)).any(|entry| entry == *self)
    }
}

/// Every origin the panel trusts: its own addresses (`admin_url`, `https://`
/// and its host and its server's address, and each address its proxy routes
/// to it) and the list the instance keeps. Fails closed on one it cannot read.
pub async fn trusted_origins(state: &AppState) -> Result<Vec<String>, ApiError> {
    let settings = find_web_server_settings(&state.db, "default").await?;
    let mut origins = vec![crate::admin_origin(&state.config.admin_url)];
    let Some(settings) = settings.as_ref() else {
        return Ok(origins);
    };
    for value in [&settings.host, &settings.server_ip].into_iter().flatten() {
        if !value.is_empty() {
            origins.push(format!("https://{value}"));
        }
    }
    let serving = oxploy_jobs::proxy_routes::panel_serving_of(Some(settings));
    let scheme = if serving.certificate().is_some() { "https" } else { "http" };
    origins.extend(serving.addresses.iter().map(|address| format!("{scheme}://{address}")));
    if let Some(stored) = settings.trusted_origins.as_ref() {
        let stored: Vec<String> = serde_json::from_value(stored.clone())
            .map_err(|e| ApiError::Internal(format!("malformed trusted_origins setting: {e}")))?;
        origins.extend(stored);
    }
    Ok(origins)
}

fn addressed_to(headers: &HeaderMap) -> Option<Origin> {
    let host = headers.get(header::HOST)?.to_str().ok()?;
    let forwarded = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        .map_or("http", |value| value.split_once(',').map_or(value, |(first, _)| first).trim());
    let scheme = match forwarded {
        "https" => "https",
        "http" => "http",
        _ => return None,
    };
    Origin::parse(&format!("{scheme}://{host}"))
}

fn is_held(method: &Method, headers: &HeaderMap) -> bool {
    !matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS") || super::audit::is_ws_upgrade(headers)
}

fn is_saml_acs(path: &str) -> bool {
    path.strip_prefix("/api/v1/sso/")
        .and_then(|rest| rest.strip_suffix("/acs"))
        .is_some_and(|provider_id| !provider_id.is_empty() && !provider_id.contains('/'))
}

/// Refuse, with `403`, a write or a WebSocket whose `Origin` the panel does
/// not trust.
///
/// The SAML assertion consumer is passed: the page of the identity provider posts to it.
#[instrument(skip_all)]
pub async fn trusted_origins_middleware_with_state(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let origin = match req.headers().get(header::ORIGIN) {
        None => return Ok(next.run(req).await),
        Some(value) => value.to_str().unwrap_or("null"),
    };
    if !is_held(req.method(), req.headers()) || is_saml_acs(req.uri().path()) {
        return Ok(next.run(req).await);
    }
    let parsed = Origin::parse(origin);
    let to_itself = addressed_to(req.headers()).is_some_and(|own| Some(&own) == parsed.as_ref());
    let trusted = if to_itself {
        true
    } else if let Some(origin) = parsed.as_ref() {
        let origins = trusted_origins(&state).await?;
        origin.is_in(&origins)
    } else {
        false
    };
    if !trusted {
        return Err(ApiError::Forbidden(format!("origin {origin} is not one this panel trusts")));
    }
    Ok(next.run(req).await)
}
