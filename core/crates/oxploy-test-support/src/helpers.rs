//! HTTP test helpers for Axum routers.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use tower::ServiceExt;

/// Extract body text from an Axum response.
pub async fn body_text(body: Body) -> String {
    let bytes = axum::body::to_bytes(body, 1_000_000)
        .await
        .expect("failed to read body");
    String::from_utf8(bytes.to_vec()).expect("body is not valid UTF-8")
}

/// Send a GET request to an Axum router and return (status, body).
pub async fn get(app: Router, uri: &str) -> (StatusCode, String) {
    let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
    let resp = app.oneshot(req).await.expect("request failed");
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Send a GET request with a cookie header.
pub async fn get_with_cookie(
    app: Router,
    uri: &str,
    cookie: &str,
) -> (StatusCode, String) {
    let req = Request::builder()
        .uri(uri)
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.expect("request failed");
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Send a POST request with JSON body and return (status, body).
pub async fn post(app: Router, uri: &str, json: &str) -> (StatusCode, String) {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(json.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.expect("request failed");
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Send a POST request with JSON body and cookie header.
pub async fn post_with_cookie(
    app: Router,
    uri: &str,
    json: &str,
    cookie: &str,
) -> (StatusCode, String) {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .header("cookie", cookie)
        .body(Body::from(json.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.expect("request failed");
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Send a PATCH request with JSON body.
pub async fn patch(app: Router, uri: &str, json: &str) -> (StatusCode, String) {
    let req = Request::builder()
        .method("PATCH")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(json.to_string()))
        .unwrap();
    let resp = app.oneshot(req).await.expect("request failed");
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Send a DELETE request.
pub async fn delete(app: Router, uri: &str) -> (StatusCode, String) {
    let req = Request::builder()
        .method("DELETE")
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let resp = app.oneshot(req).await.expect("request failed");
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}
