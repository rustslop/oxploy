#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::Request;
use common::*;
use sea_orm::EntityTrait;
use tower::ServiceExt;

#[derive(Clone, Default)]
struct Written(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Written {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Written {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test]
async fn url_tokens_reach_neither_the_log_nor_the_audit_log() {
    if skip_without_database().await {
        return;
    }
    let db = create_test_db_core().await;
    let state = AppState::new_test(db);
    let written = Written::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(written.clone())
        .finish();
    let guard = tracing::subscriber::set_default(subscriber);

    let asked = [
        ("POST", "/api/v1/deploy/deploy-secret-0001"),
        ("POST", "/api/v1/compose-deploy/deploy-secret-0002"),
        ("POST", "/api/v1/invitations/invite-secret-0003/accept"),
        ("GET", "/api/v1/invitations/invite-secret-0004"),
        ("POST", "/api/v1/no-such-route/secret-0005"),
    ];
    for (method, uri) in asked {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("x-forwarded-for", "127.0.0.1")
            .body(Body::empty())
            .unwrap();
        oxploy_api::app(state.clone()).oneshot(request).await.unwrap();
    }
    let entries = loop {
        let entries =
            oxploy_infra::db::entities::audit_log::Entity::find().all(&state.db).await.unwrap();
        if entries.len() >= 4 {
            break entries;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    drop(guard);

    let log = String::from_utf8(written.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("/api/v1/deploy/{refresh_token}"), "{log}");
    assert!(!log.contains("secret-000"), "{log}");
    for entry in entries {
        let kept = format!("{entry:?}");
        assert!(!kept.contains("secret-000"), "{kept}");
    }
}
