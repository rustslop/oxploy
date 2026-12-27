//! Axum application builder: health check, API v1 routes, WebSocket routes,
//! and admin SPA static file serving.

#![deny(unsafe_code)]
#![warn(missing_docs)]
// Deny-category lints (unwrap_used/expect_used/panic/dbg_macro/print_stdout/
// print_stderr) are inherited as `deny` from [workspace.lints] and are
// ENFORCEABLE in this crate. Tests are exempted so fixtures stay terse:
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
// Scoped style allows (each reviewed against the forced-pedantic census,
// 2026-09-07 lint audit — see .z-workflow/audit-lints.md). The deny
// categories above stay fully enforceable; only these remain allowed:
#![allow(
    // u64/usize/i64 conversions against the DB layer and JSON numbers;
    // user-facing narrowing (ports, pages) is validated via
    // `routers::valid_port` / `routers::valid_page` instead of cast.
    clippy::cast_possible_truncation,
    // Readability rewrites (let-else, map_or_else ladders) that would churn
    // hundreds of handler lines without changing behavior:
    clippy::items_after_statements,
    clippy::similar_names,
    clippy::option_if_let_else,
    clippy::manual_let_else,
)]

mod account_mail;
mod agent_errors;
mod app_teardown;
mod audit;
mod container_access;
pub mod crypto;
pub mod docs;
pub mod error;
pub mod extractors;
mod key_limit;
mod log_window;
pub mod middleware;
pub mod openapi_rust;
pub mod openapi_typescript;
pub mod pagination;
pub mod routers;
pub mod state;
pub(crate) mod tenancy;
pub mod terminal;
pub mod terminal_sessions;
pub mod ws;

/// Build a restrictive CORS layer that only allows the configured admin origin.
///
/// Parses the admin URL to extract the scheme + host + port as the single
/// allowed origin.  Falls back to `http://localhost:3000` on parse failure.
fn build_cors_layer(admin_url: &str) -> tower_http::cors::CorsLayer {
    use http::Method;
    use tower_http::cors::{AllowHeaders, AllowMethods};

    let allowed_origin = admin_origin(admin_url)
        .parse::<http::HeaderValue>()
        .unwrap_or_else(|_| http::HeaderValue::from_static("http://localhost:3000"));

    tower_http::cors::CorsLayer::new()
        .allow_origin(allowed_origin)
        .allow_methods(AllowMethods::list([
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::DELETE,
            Method::PUT,
        ]))
        // J-47: COOKIE is a forbidden header on fetch/XHR — listing it is a
        // no-op; the session cookie rides via allow_credentials instead.
        .allow_headers(AllowHeaders::list([
            http::header::CONTENT_TYPE,
            http::header::AUTHORIZATION,
        ]))
        .allow_credentials(true)
}

/// The origin the admin UI is served from, `scheme://host[:port]`, or
/// `http://localhost:3000` when `admin_url` does not parse: the one origin the
/// panel answers to, and the only one that may call the MCP endpoint.
fn admin_origin(admin_url: &str) -> String {
    match url::Url::parse(admin_url) {
        Ok(u) => {
            let mut o = format!("{}://{}", u.scheme(), u.host_str().unwrap_or("localhost"));
            if let Some(port) = u.port() {
                o = format!("{o}:{port}");
            }
            o
        }
        Err(_) => "http://localhost:3000".to_owned(),
    }
}

/// Build the complete Axum application router with middleware.
///
/// The audit-log middleware records all mutating API operations. It used to
/// sit behind the `cloud` feature; every build audits since IAM-025
/// (P14.S02).
pub fn app(state: state::AppState) -> axum::Router {
    build_app(state, true)
}

fn request_span(request: &axum::extract::Request) -> tracing::Span {
    let route = request
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map_or("<unmatched>", axum::extract::MatchedPath::as_str);
    tracing::debug_span!(
        "request",
        method = %request.method(),
        route,
        version = ?request.version(),
    )
}

/// [`app`], with or without the MCP endpoint. The endpoint itself calls the
/// panel without it (PLT-017): a tool call is a request to this router, so it
/// meets every layer a request from the network meets, and the endpoint does
/// not call itself.
pub(crate) fn build_app(state: state::AppState, with_mcp: bool) -> axum::Router {
    let api = routers::build_api_v1(&state);

    // J-32: extractor/router rejections (bad JSON, malformed query, 405/413,
    // governor 429) bypass handlers and answer plain-text — reshape them into
    // RFC 9457 problem+json so EVERY api error honors the wire contract.
    let api = api.layer(axum::middleware::from_fn(error::shape_problem_json));

    let ws = routers::guarded(&state, routers::build_ws_router(state.clone()));
    let cors = build_cors_layer(&state.config.admin_url);
    let trace = tower_http::trace::TraceLayer::new_for_http().make_span_with(request_span);
    let compression = tower_http::compression::CompressionLayer::new();

    // Audit-log layer, on the OUTER router: `nest` strips the `/api/v1`
    // prefix before an inner layer sees the request, and the middleware
    // matches its skip-list and resource mapping on the full path — layered
    // inside the nest it never recognized an API path and recorded nothing
    // (found by the IAM-025 wire test; the layer had been dead since the
    // cloud-gated days, when nothing exercised it).
    let router = axum::Router::new()
        .nest("/api/v1", api)
        // What the panel measures of itself, for a scraper that has a token
        // (OBS-013).
        .merge(routers::guarded(
            &state,
            axum::Router::new().route("/metrics", axum::routing::get(routers::prometheus::metrics)),
        ))
        // The OpenAPI document of everything above, and Swagger UI over it (P16.S01).
        .merge(docs::routes(state.clone()));
    let router = if with_mcp {
        // The MCP server (PLT-017).
        router.merge(routers::mcp::routes(state.clone()))
    } else {
        router
    };
    router
        .merge(routers::guarded(&state, routers::npm_registry::routes(state.clone())))
        .merge(routers::guarded(&state, routers::plugins::proxy_routes(state.clone())))
        .merge(ws)
        .fallback(serve_admin_spa)
        // Counts each request for `GET /metrics` (OBS-013). Of the layers
        // that act, it is the outermost, so it times the whole of a request.
        .layer(axum::middleware::from_fn_with_state(
            state.metrics.clone(),
            middleware::record_request_metrics,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::audit_middleware_with_state,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::trusted_origins_middleware_with_state,
        ))
        .layer(cors)
        .layer(compression)
        .layer(trace)
        .with_state(state)
}

/// Whether a path belongs to the API, and so must never get the SPA page.
fn is_api_path(path: &str) -> bool {
    path == "/api" || path.starts_with("/api/")
}

/// Serve the admin SPA static files, or a status page custom domain.
async fn serve_admin_spa(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    req: axum::extract::Request,
) -> axum::response::Response {
    use axum::body::Body;
    use axum::response::IntoResponse;
    use tokio::fs;

    if is_api_path(req.uri().path()) {
        return error::ApiError::NotFound(format!("no API route at {}", req.uri().path()))
            .into_response();
    }

    // A published status page custom domain is served by the panel itself
    // (APM-013): the proxy routes the domain here and the panel answers it.
    if let Some(host) = req.headers().get(http::header::HOST).and_then(|v| v.to_str().ok()) {
        let host = host.rsplit_once(':').map_or(host, |(h, port)| {
            if port.chars().all(|c| c.is_ascii_digit()) { h } else { host }
        });
        let accept = req
            .headers()
            .get(http::header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("text/html");
        match routers::observability_ingest::public_status_for_host(&state, host, accept).await {
            Ok(Some(response)) => return response,
            Ok(None) => {}
            Err(err) => return err.into_response(),
        }
    }

    let admin_dir = state.config.admin_dir.clone();
    let path = req.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };

    // Reject path traversal: any `..` component would escape the admin dist
    // root when joined below (e.g. `/../../etc/passwd` over raw HTTP).
    if std::path::Path::new(path)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::RootDir))
        || path.contains('\0')
    {
        return not_found();
    }

    // If the admin directory doesn't exist, return a clear message instead of 500.
    if !admin_dir.is_dir() {
        return admin_not_installed(&admin_dir);
    }

    let file_path = admin_dir.join(path);

    if file_path.exists() && file_path.is_file() {
        let ext = file_path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let content_type = match ext {
            "html" => "text/html; charset=utf-8",
            "js" => "application/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "json" => "application/json",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "ico" => "image/x-icon",
            "woff" | "woff2" => "font/woff2",
            _ => "application/octet-stream",
        };

        fs::read(&file_path).await.map_or_else(
            |_| not_found(),
            |bytes| {
                let mut response = axum::response::Response::new(Body::from(bytes));
                response.headers_mut().insert(
                    http::header::CONTENT_TYPE,
                    content_type.parse().unwrap_or_else(|_| {
                        http::HeaderValue::from_static("application/octet-stream")
                    }),
                );
                if ext != "html" {
                    response.headers_mut().insert(
                        http::header::CACHE_CONTROL,
                        http::HeaderValue::from_static("public, max-age=3600"),
                    );
                }
                response
            },
        )
    } else {
        let index_path = admin_dir.join("index.html");
        fs::read(&index_path).await.map_or_else(
            |_| not_found(),
            |bytes| {
                let mut response = axum::response::Response::new(Body::from(bytes));
                response.headers_mut().insert(
                    http::header::CONTENT_TYPE,
                    http::HeaderValue::from_static("text/html; charset=utf-8"),
                );
                response
            },
        )
    }
}

fn admin_not_installed(admin_dir: &std::path::Path) -> axum::response::Response {
    use axum::body::Body;
    use http::StatusCode;

    let html = format!(
        "<!DOCTYPE html><html><head><title>Oxploy API</title></head>\
         <body style=\"font-family:system-ui,sans-serif;display:flex;justify-content:center;\
         align-items:center;height:100vh;margin:0;background:#0a0a0a;color:#e5e5e5\">\
         <div style=\"text-align:center\"><h1>Oxploy API is running</h1>\
         <p style=\"color:#a3a3a3\">Admin SPA not found at <code>{}</code></p>\
         <p style=\"color:#737373\">Build the admin SPA or set <code>--admin-dir</code> to the correct path.</p></div></body></html>",
        admin_dir.display()
    );
    let mut resp = axum::response::Response::new(Body::from(html));
    *resp.status_mut() = StatusCode::OK;
    resp.headers_mut().insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("text/html; charset=utf-8"),
    );
    resp
}

fn not_found() -> axum::response::Response {
    use axum::body::Body;
    use http::StatusCode;

    let mut resp = axum::response::Response::new(Body::from("Not Found"));
    *resp.status_mut() = StatusCode::NOT_FOUND;
    resp
}
