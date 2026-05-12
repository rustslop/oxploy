//! Axum application builder: health check, API v1 routes, WebSocket routes,
//! and admin SPA static file serving.

#![warn(missing_docs)]

pub mod error;
pub mod extractors;
pub mod routers;
pub mod state;
pub mod ws;

/// Build the complete Axum application router.
pub fn app(state: state::AppState) -> axum::Router {
    let api = routers::build_api_v1(&state);
    let ws = routers::build_ws_router(state.clone());

    let admin_dir = state.config.admin_dir.clone();

    let cors = tower_http::cors::CorsLayer::permissive();

    axum::Router::new()
        .merge(routers::health::router())
        .nest("/api/v1", api)
        .merge(ws)
        .fallback(move |req| serve_admin_spa(req, admin_dir.clone()))
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .layer(tower_http::compression::CompressionLayer::new())
        .layer(cors)
        .with_state(state)
}

/// Serve the admin SPA static files. Falls back to index.html for SPA routing.
async fn serve_admin_spa(
    req: axum::extract::Request,
    admin_dir: std::path::PathBuf,
) -> axum::response::Response {
    use axum::body::Body;
    use http::StatusCode;
    use tokio::fs;

    let path = req.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };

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

        match fs::read(&file_path).await {
            Ok(bytes) => {
                let mut response = axum::response::Response::new(Body::from(bytes));
                response.headers_mut().insert(
                    http::header::CONTENT_TYPE,
                    content_type.parse().unwrap_or_else(|_| http::HeaderValue::from_static("application/octet-stream")),
                );
                if ext != "html" {
                    response.headers_mut().insert(
                        http::header::CACHE_CONTROL,
                        http::HeaderValue::from_static("public, max-age=3600"),
                    );
                }
                response
            }
            Err(_) => internal_error(),
        }
    } else {
        let index_path = admin_dir.join("index.html");
        match fs::read(&index_path).await {
            Ok(bytes) => {
                let mut response = axum::response::Response::new(Body::from(bytes));
                response.headers_mut().insert(
                    http::header::CONTENT_TYPE,
                    http::HeaderValue::from_static("text/html; charset=utf-8"),
                );
                response
            }
            Err(_) => {
                let mut resp = axum::response::Response::new(Body::from("Not Found"));
                *resp.status_mut() = StatusCode::NOT_FOUND;
                resp
            }
        }
    }
}

fn internal_error() -> axum::response::Response {
    use axum::body::Body;
    use http::StatusCode;
    let mut resp = axum::response::Response::new(Body::from("Internal Server Error"));
    *resp.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
    resp
}
