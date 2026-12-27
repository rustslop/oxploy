#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::*;

async fn mail_server() -> (u16, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            counted.fetch_add(1, Ordering::SeqCst);
            drop(stream);
        }
    });
    (port, calls)
}

async fn add_channel(s: &AppState, token: &str, port: u16) {
    let body = json!({
        "name": "mail", "smtp_server": "127.0.0.1", "smtp_port": port, "username": "u",
        "password": "p", "from_address": "from@example.com", "to_addresses": ["to@example.com"],
    });
    expect(s, "POST", "/notifications/email", token, Some(&body.to_string()), StatusCode::OK).await;
}

async fn ask_for_a_reset(s: &AppState, email: &str) {
    let body = json!({ "email": email }).to_string();
    let (status, value) = call(s, "POST", "/auth/forgot-password", None, Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{value}");
}

#[tokio::test]
async fn a_reset_link_goes_through_no_other_organizations_mail_server() {
    if skip_without_database().await {
        return;
    }
    let c = cast().await;
    let s = &c.state;
    let (theirs_port, theirs) = mail_server().await;
    add_channel(s, "owner1-token", theirs_port).await;

    ask_for_a_reset(s, "platform@p14.test").await;
    ask_for_a_reset(s, "outsider@p14.test").await;
    assert_eq!(theirs.load(Ordering::SeqCst), 0, "an ordinary organization carries no reset link");

    let instance = oxploy_infra::db::services::core::create_organization(
        &s.db,
        "Instance".to_owned(),
        c.platform_id.clone(),
    )
    .await
    .unwrap();
    add_session_with_org(&s.db, &c.platform_id, "instance-token", Some(&instance.id)).await;
    let (own_port, own) = mail_server().await;
    add_channel(s, "instance-token", own_port).await;
    ask_for_a_reset(s, "outsider@p14.test").await;
    assert!(own.load(Ordering::SeqCst) > 0, "the organization of the instance carries it");
    assert_eq!(theirs.load(Ordering::SeqCst), 0);

    let invite = json!({ "email": "new@p14.test", "role": "member" }).to_string();
    let uri = format!("/organizations/{}/invitations", c.org1);
    expect(s, "POST", &uri, "owner1-token", Some(&invite), StatusCode::OK).await;
    assert!(theirs.load(Ordering::SeqCst) > 0, "an organization sends its own invitations");
}
