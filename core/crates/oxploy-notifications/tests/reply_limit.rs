#![allow(clippy::expect_used, clippy::unwrap_used)]

use oxploy_notifications::types::NotificationMessage;
use oxploy_notifications::{NotificationSender, WebhookSender};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn a_huge_reply_is_read_only_up_to_the_limit() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500).set_body_string("x".repeat(4 * 1024 * 1024)))
        .mount(&server)
        .await;
    let sender = WebhookSender::new(
        reqwest::Client::new(),
        server.uri(),
        std::collections::BTreeMap::default(),
    )
    .expect("sender");
    let error = sender
        .send(&NotificationMessage::new("t", "b"))
        .await
        .expect_err("the endpoint answers 500");
    let length = error.to_string().len();
    assert!(length < 70 * 1024, "{length}");
}
