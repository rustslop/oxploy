#![allow(
    clippy::expect_used,
    clippy::items_after_statements,
    clippy::panic,
    clippy::print_stderr,
    clippy::unwrap_used
)]
//! Secrets sealed at rest (P15.S03): the provider, notification and
//! registry credentials the audit found stored in the clear.
//!
//! Per group this proves the stored column starts with `enc:` after a
//! write, that the read path returns the original value, and that a legacy
//! plaintext row still works: GitLab/Gitea OAuth tokens through
//! `oxploy_jobs::git_token` against a fake token host, notification channel
//! credentials through the API against a fake Gotify server, and the
//! `application.password` of the save-docker-provider route.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, EntityTrait, Set};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

const ADMIN_TOKEN: &str = "test-session-token-for-secrets-tests";
const ADMIN_USER: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV"; // a ULID: AuthContext parses the session user id

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

async fn insert_user(db: &sea_orm::DatabaseConnection, id: &str, email: &str, role: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(id.to_string()),
        first_name: Set("Test".to_string()),
        last_name: Set(role.to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set(email.to_string()),
        email_verified: Set(true),
        image: Set(None),
        banned: Set(None),
        ban_expires: Set(None),
        ban_reason: Set(None),
        updated_at: Set(now),
        role: Set(role.to_string()),
        enable_paid_features: Set(false),
        allow_impersonation: Set(false),
        enable_enterprise_features: Set(false),
        license_key: Set(None),
        is_valid_enterprise_license: Set(false),
        stripe_customer_id: Set(None),
        stripe_subscription_id: Set(None),
        servers_quantity: Set(0),
        send_invoice_notifications: Set(false),
        is_enterprise_cloud: Set(false),
        bookmarked_templates: Set(None),
        onboarding_completed_at: Set(None),
        force_password_reset: Set(false),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn insert_session(db: &sea_orm::DatabaseConnection, id: &str, user_id: &str, token: &str) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set(id.to_string()),
        user_id: Set(user_id.to_string()),
        token: Set(oxploy_auth::hash_session_token(token)),
        expires_at: Set(now + chrono::TimeDelta::try_days(1).unwrap()),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(None),
        user_agent: Set(None),
        impersonated_by: Set(None),
        active_organization_id: Set(None),
        is_revoked: Set(false),
        last_active_at: Set(Some(now)),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn make_state() -> AppState {
    let db = create_test_db_core().await;
    insert_user(&db, ADMIN_USER, "admin@secrets.test", "admin").await;
    insert_session(&db, "secrets-admin-session", ADMIN_USER, ADMIN_TOKEN).await;
    AppState::new_test(db)
}

fn app(state: &AppState) -> axum::Router {
    routers::build_api_v1_no_rate_limit(state).with_state(state.clone())
}

async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("cookie", format!("__Host-oxploy_session={ADMIN_TOKEN}"));
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    let resp = tower::ServiceExt::oneshot(app(state), req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "_raw": text }));
    (status, value)
}

async fn call_json(state: &AppState, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
    send(state, method, uri, Some(body)).await
}

async fn new_organization(state: &AppState, name: &str) -> String {
    let (status, org) =
        call_json(state, "POST", "/organizations", json!({"name": name, "owner_id": ADMIN_USER}))
            .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    org["id"].as_str().unwrap().to_owned()
}

/// The data key the state seals with.
fn state_key(state: &AppState) -> Vec<u8> {
    state.encryption_key.clone().expect("test state has a key").as_ref().clone()
}

/// Open a stored value with an explicit key, as the worker's
/// `decrypt_stored_with` and the API's `decrypt_value` open it.
fn opened(key: &[u8], stored: &str) -> String {
    oxploy_jobs::secrets::decrypt_stored_with(key, stored).unwrap()
}

/// Seal a value the way the API's `encrypt_value(String)` does, for
/// seeding a row the way a route would have stored it.
fn sealed_with(key: &[u8], plaintext: &str) -> String {
    format!("enc:{}", oxploy_auth::encrypt(key, plaintext).unwrap())
}

// ---------------------------------------------------------------------------
// A tiny recording HTTP server (fake token host, fake Gotify)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Recorded {
    head: String,
    body: String,
}

struct FakeHttp {
    port: u16,
    requests: Arc<Mutex<Vec<Recorded>>>,
    payload: Arc<Mutex<String>>,
}

impl FakeHttp {
    async fn start(payload: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let payload = Arc::new(Mutex::new(payload.to_owned()));
        let server_requests = Arc::clone(&requests);
        let server_payload = Arc::clone(&payload);
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                let requests = Arc::clone(&server_requests);
                let payload = Arc::clone(&server_payload);
                tokio::spawn(async move {
                    let _ = serve(stream, requests, payload).await;
                });
            }
        });
        Self { port, requests, payload }
    }

    fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    async fn set_payload(&self, payload: &str) {
        *self.payload.lock().await = payload.to_owned();
    }

    /// Everything the server saw, heads and bodies together.
    async fn seen(&self) -> String {
        self.requests
            .lock()
            .await
            .iter()
            .map(|r| format!("{}\n{}", r.head, r.body))
            .collect::<Vec<_>>()
            .join("\n---\n")
    }
}

async fn serve(
    mut stream: TcpStream,
    requests: Arc<Mutex<Vec<Recorded>>>,
    payload: Arc<Mutex<String>>,
) -> std::io::Result<()> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
        let Some(header_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_lowercase();
        let len = headers
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(0);
        if buf.len() >= header_end + 4 + len {
            break;
        }
    }
    let header_end = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let body = String::from_utf8_lossy(&buf[header_end + 4..]).into_owned();
    requests.lock().await.push(Recorded { head, body });
    let payload = payload.lock().await.clone();
    let response = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
        payload.len(),
        payload
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Notification channel credentials
// ---------------------------------------------------------------------------

/// Every channel credential is sealed after an HTTP write and opens back
/// to the original through the fan-out's helper and the jobs opener; the
/// update routes seal too. Where the process key matches the state's (the
/// run sets `OXPLOY_DATA_KEY`), the fan-out itself delivers to a fake
/// Gotify server with the opened token.
#[tokio::test]
async fn secrets_at_rest_notification_credentials_are_sealed_and_opened() {
    if skip_without_database().await {
        return;
    }
    let mut state = make_state().await;
    // The fan-out opens with the process key; when this run carries one,
    // seal with that key so the whole path is exercised end to end.
    let env_key = std::env::var("OXPLOY_DATA_KEY")
        .ok()
        .and_then(|hex| oxploy_auth::parse_key(&hex).ok())
        .filter(|key| key.len() == 32);
    if let Some(key) = &env_key {
        state.encryption_key = Some(Arc::new(key.clone()));
    }
    let key = state_key(&state);
    let fake = FakeHttp::start("{}").await;

    let (status, telegram) = call_json(
        &state,
        "POST",
        "/notifications/telegram",
        json!({"name": "TG secrets", "bot_token": "123:bot-secret", "chat_id": "-100"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{telegram}");
    let (status, email) = call_json(
        &state,
        "POST",
        "/notifications/email",
        json!({
            "name": "Email secrets", "smtp_server": "127.0.0.1", "smtp_port": 2525,
            "username": "smtp-user", "password": "smtp-secret",
            "from_address": "from@example.com", "to_addresses": ["to@example.com"]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{email}");
    let (status, resend) = call_json(
        &state,
        "POST",
        "/notifications/resend",
        json!({
            "name": "Resend secrets", "api_key": "re-secret",
            "from_address": "from@example.com", "to_addresses": ["to@example.com"]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resend}");
    let (status, gotify) = call_json(
        &state,
        "POST",
        "/notifications/gotify",
        json!({
            "name": "Gotify secrets", "server_url": fake.base_url(), "app_token": "gotify-secret"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{gotify}");
    let (status, ntfy) = call_json(
        &state,
        "POST",
        "/notifications/ntfy",
        json!({
            "name": "Ntfy secrets", "server_url": fake.base_url(), "topic": "alerts",
            "access_token": "ntfy-secret"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ntfy}");
    let (status, pushover) = call_json(
        &state,
        "POST",
        "/notifications/pushover",
        json!({"name": "Pushover secrets", "user_key": "user-secret", "api_token": "token-secret"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{pushover}");

    let channel = |created: &Value| {
        (
            created["notification_id"].as_str().unwrap().to_owned(),
            created["channel_id"].as_str().unwrap().to_owned(),
        )
    };
    let (tg_note, tg_id) = channel(&telegram);
    let (_, email_id) = channel(&email);
    let (_, resend_id) = channel(&resend);
    let (gotify_note, gotify_id) = channel(&gotify);
    let (_, ntfy_id) = channel(&ntfy);
    let (_, pushover_id) = channel(&pushover);

    use oxploy_infra::db::entities::{
        email_notification, gotify, ntfy, pushover, resend, telegram,
    };
    let tg_row = telegram::Entity::find_by_id(&tg_id).one(&state.db).await.unwrap().unwrap();
    let email_row =
        email_notification::Entity::find_by_id(&email_id).one(&state.db).await.unwrap().unwrap();
    let resend_row = resend::Entity::find_by_id(&resend_id).one(&state.db).await.unwrap().unwrap();
    let gotify_row = gotify::Entity::find_by_id(&gotify_id).one(&state.db).await.unwrap().unwrap();
    let ntfy_row = ntfy::Entity::find_by_id(&ntfy_id).one(&state.db).await.unwrap().unwrap();
    let pushover_row =
        pushover::Entity::find_by_id(&pushover_id).one(&state.db).await.unwrap().unwrap();

    for (stored, plain, channel_name) in [
        (tg_row.bot_token.as_str(), "123:bot-secret", "telegram"),
        (email_row.password.as_str(), "smtp-secret", "email"),
        (resend_row.api_key.as_str(), "re-secret", "resend"),
        (gotify_row.app_token.as_str(), "gotify-secret", "gotify"),
        (ntfy_row.access_token.as_deref().unwrap(), "ntfy-secret", "ntfy"),
        (pushover_row.user_key.as_str(), "user-secret", "pushover"),
        (pushover_row.api_token.as_str(), "token-secret", "pushover"),
    ] {
        assert!(stored.starts_with("enc:"), "{channel_name} credential stored as {stored:?}");
        assert_ne!(stored, plain, "{channel_name} credential stored in the clear");
        assert_eq!(opened(&key, stored), plain, "{channel_name} does not open back");
        assert_eq!(
            oxploy_notifications::secrets::open_with(Some(&key), channel_name, stored).unwrap(),
            plain,
            "{channel_name} fan-out helper does not open it back"
        );
    }

    // The update routes seal too.
    let (status, body) = call_json(
        &state,
        "PATCH",
        &format!("/notifications/telegram/{tg_note}"),
        json!({"name": "TG secrets", "bot_token": "123:bot-rotated", "chat_id": "-100"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tg_row = telegram::Entity::find_by_id(&tg_id).one(&state.db).await.unwrap().unwrap();
    assert!(
        tg_row.bot_token.starts_with("enc:"),
        "rotated bot token stored as {:?}",
        tg_row.bot_token
    );
    assert_eq!(opened(&key, &tg_row.bot_token), "123:bot-rotated");

    let (status, body) = call_json(
        &state,
        "PATCH",
        &format!("/notifications/email/{}", channel(&email).0),
        json!({
            "name": "Email secrets", "smtp_server": "127.0.0.1", "smtp_port": 2525,
            "username": "smtp-user", "password": "smtp-rotated",
            "from_address": "from@example.com", "to_addresses": ["to@example.com"]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let email_row =
        email_notification::Entity::find_by_id(&email_id).one(&state.db).await.unwrap().unwrap();
    assert!(email_row.password.starts_with("enc:"), "rotated smtp password stored in the clear");
    assert_eq!(opened(&key, &email_row.password), "smtp-rotated");

    // The fan-out itself, where the process key is the state's key: the
    // fake Gotify server must see the opened token, never the ciphertext.
    if env_key.is_some() {
        let notification =
            oxploy_infra::db::entities::notification::Entity::find_by_id(&gotify_note)
                .one(&state.db)
                .await
                .unwrap()
                .unwrap();
        let message = oxploy_notifications::NotificationMessage::new("Test", "hello");
        oxploy_notifications::fanout::register_and_send(&state.db, &notification, &message)
            .await
            .unwrap();
        let seen = fake.seen().await;
        assert!(seen.contains("gotify-secret"), "fan-out sent the wrong token: {seen}");
        assert!(!seen.contains(&gotify_row.app_token), "fan-out sent the sealed token: {seen}");
    } else {
        eprintln!("skipping the fan-out send: OXPLOY_DATA_KEY is not set for this run");
    }
}

/// A channel credential stored before the sealing, in the clear, still
/// opens and still delivers through the fan-out.
#[tokio::test]
async fn secrets_at_rest_notification_legacy_plaintext_still_opens() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let fake = FakeHttp::start("{}").await;
    use oxploy_infra::db::entities::enums::NotificationType;
    let gotify = oxploy_infra::db::services::infra::create_gotify(
        &state.db,
        fake.base_url(),
        "legacy-gotify-token".to_owned(),
        5,
        None,
    )
    .await
    .unwrap();
    assert_eq!(gotify.app_token, "legacy-gotify-token", "the row was seeded in the clear");
    let notification = oxploy_infra::db::services::infra::create_notification(
        &state.db,
        "Legacy Gotify".to_owned(),
        NotificationType::Gotify,
        "default".to_owned(),
    )
    .await
    .unwrap();
    let notification = oxploy_infra::db::services::infra::link_notification_channel(
        &state.db,
        &notification.notification_id,
        &gotify.gotify_id,
        NotificationType::Gotify,
    )
    .await
    .unwrap();

    assert_eq!(
        oxploy_notifications::secrets::open_with(None, "gotify", &gotify.app_token).unwrap(),
        "legacy-gotify-token"
    );
    assert_eq!(
        oxploy_notifications::secrets::open("gotify", &gotify.app_token).unwrap(),
        "legacy-gotify-token"
    );

    let message = oxploy_notifications::NotificationMessage::new("Test", "hello");
    oxploy_notifications::fanout::register_and_send(&state.db, &notification, &message)
        .await
        .unwrap();
    let seen = fake.seen().await;
    assert!(seen.contains("legacy-gotify-token"), "legacy token not delivered: {seen}");
}

// ---------------------------------------------------------------------------
// GitLab / Gitea OAuth tokens
// ---------------------------------------------------------------------------

async fn insert_git_provider(
    db: &sea_orm::DatabaseConnection,
    org: &str,
    id: &str,
    provider_type: oxploy_infra::db::entities::enums::GitProviderType,
) {
    oxploy_infra::db::entities::git_provider::ActiveModel {
        git_provider_id: Set(id.to_owned()),
        name: Set(id.to_owned()),
        provider_type: Set(provider_type),
        created_at: Set(chrono::Utc::now().to_rfc3339()),
        organization_id: Set(org.to_owned()),
        user_id: Set(ADMIN_USER.to_owned()),
        shared_with_organization: Set(false),
        broken_reason: Set(None),
        broken_at: Set(None),
    }
    .insert(db)
    .await
    .unwrap();
}

/// GitLab: exchanging a code seals both tokens in the one store, the
/// access path opens them, the refresh-token lookup finds the account by
/// the plaintext token, and a refresh whose answer carries no new refresh
/// token re-seals the opened old one exactly once. A legacy plaintext
/// account keeps working.
#[tokio::test]
async fn secrets_at_rest_gitlab_tokens_are_sealed_and_opened() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let org = new_organization(&state, "GitLab Secrets Org").await;
    let key_vec = oxploy_auth::parse_key(&oxploy_auth::generate_key()).unwrap();
    let key: Option<&[u8]> = Some(&key_vec);
    let fake = FakeHttp::start(
        r#"{"access_token":"gl-access-1","refresh_token":"gl-refresh-1","expires_in":7200,"token_type":"Bearer"}"#,
    )
    .await;

    insert_git_provider(
        &state.db,
        &org,
        "gp-gitlab-secrets",
        oxploy_infra::db::entities::enums::GitProviderType::Gitlab,
    )
    .await;
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gitlab-acct-secrets".to_owned()),
        gitlab_url: Set(fake.base_url()),
        gitlab_internal_url: Set(None),
        application_id: Set(Some("app-1".to_owned())),
        redirect_uri: Set(Some("https://example.com/cb".to_owned())),
        secret: Set(Some(sealed_with(&key_vec, "app-secret"))),
        access_token: Set(None),
        refresh_token: Set(None),
        group_name: Set(None),
        expires_at: Set(None),
        git_provider_id: Set("gp-gitlab-secrets".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();

    use oxploy_jobs::git_token::{
        TokenHost, access_token, account_of_refresh_token, exchange_code, refresh_now,
    };
    exchange_code(
        &state.db,
        key,
        TokenHost::Gitlab,
        "gitlab-acct-secrets",
        "code-1",
        "https://example.com/cb",
    )
    .await
    .unwrap();

    let raw = oxploy_infra::db::entities::gitlab::Entity::find_by_id("gitlab-acct-secrets")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    let stored_access = raw.access_token.clone().unwrap();
    let stored_refresh = raw.refresh_token.clone().unwrap();
    assert!(stored_access.starts_with("enc:"), "access token stored as {stored_access:?}");
    assert!(stored_refresh.starts_with("enc:"), "refresh token stored as {stored_refresh:?}");
    assert_eq!(opened(&key_vec, &stored_access), "gl-access-1");
    assert_eq!(opened(&key_vec, &stored_refresh), "gl-refresh-1");

    assert_eq!(
        access_token(&state.db, key, TokenHost::Gitlab, "gitlab-acct-secrets").await.unwrap(),
        "gl-access-1"
    );
    assert_eq!(
        account_of_refresh_token(&state.db, key, TokenHost::Gitlab, "gl-refresh-1").await.unwrap(),
        Some("gitlab-acct-secrets".to_owned())
    );
    assert_eq!(
        account_of_refresh_token(&state.db, key, TokenHost::Gitlab, "nope").await.unwrap(),
        None
    );

    // A refresh whose answer has no new refresh token: the opened old one
    // is sealed once by the store, not sealed again.
    fake.set_payload(r#"{"access_token":"gl-access-2","expires_in":7200,"token_type":"Bearer"}"#)
        .await;
    refresh_now(&state.db, key, TokenHost::Gitlab, "gitlab-acct-secrets").await.unwrap();
    let raw = oxploy_infra::db::entities::gitlab::Entity::find_by_id("gitlab-acct-secrets")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    let stored_access = raw.access_token.clone().unwrap();
    let stored_refresh = raw.refresh_token.clone().unwrap();
    assert!(stored_access.starts_with("enc:") && stored_refresh.starts_with("enc:"));
    assert_eq!(opened(&key_vec, &stored_access), "gl-access-2");
    let reopened_refresh = opened(&key_vec, &stored_refresh);
    assert_eq!(reopened_refresh, "gl-refresh-1", "the kept refresh token was sealed twice");
    assert!(!reopened_refresh.starts_with("enc:"));
    assert_eq!(
        account_of_refresh_token(&state.db, key, TokenHost::Gitlab, "gl-refresh-1").await.unwrap(),
        Some("gitlab-acct-secrets".to_owned())
    );
    let seen = fake.seen().await;
    assert!(
        seen.contains("refresh_token=gl-refresh-1"),
        "host was not asked with the opened token: {seen}"
    );
    assert!(
        seen.contains("client_secret=app-secret"),
        "host was not asked with the opened secret: {seen}"
    );

    // Legacy plaintext account: opens as it is, lookup included.
    insert_git_provider(
        &state.db,
        &org,
        "gp-gitlab-legacy",
        oxploy_infra::db::entities::enums::GitProviderType::Gitlab,
    )
    .await;
    let future: i32 = (chrono::Utc::now().timestamp() + 3600).try_into().unwrap();
    oxploy_infra::db::entities::gitlab::ActiveModel {
        gitlab_id: Set("gitlab-acct-legacy".to_owned()),
        gitlab_url: Set("https://gitlab.example.com".to_owned()),
        gitlab_internal_url: Set(None),
        application_id: Set(None),
        redirect_uri: Set(None),
        secret: Set(None),
        access_token: Set(Some("legacy-access".to_owned())),
        refresh_token: Set(Some("legacy-refresh".to_owned())),
        group_name: Set(None),
        expires_at: Set(Some(future)),
        git_provider_id: Set("gp-gitlab-legacy".to_owned()),
    }
    .insert(&state.db)
    .await
    .unwrap();
    assert_eq!(
        access_token(&state.db, key, TokenHost::Gitlab, "gitlab-acct-legacy").await.unwrap(),
        "legacy-access"
    );
    assert_eq!(
        account_of_refresh_token(&state.db, key, TokenHost::Gitlab, "legacy-refresh")
            .await
            .unwrap(),
        Some("gitlab-acct-legacy".to_owned())
    );
}

/// Gitea: the same sealing through its exchange and refresh, including a
/// rotated refresh token.
#[tokio::test]
async fn secrets_at_rest_gitea_tokens_are_sealed_and_opened() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let org = new_organization(&state, "Gitea Secrets Org").await;
    let key_vec = oxploy_auth::parse_key(&oxploy_auth::generate_key()).unwrap();
    let key: Option<&[u8]> = Some(&key_vec);
    let fake = FakeHttp::start(
        r#"{"access_token":"gt-access-1","refresh_token":"gt-refresh-1","expires_in":7200,"token_type":"bearer","scope":"write:repository"}"#,
    )
    .await;

    insert_git_provider(
        &state.db,
        &org,
        "gp-gitea-secrets",
        oxploy_infra::db::entities::enums::GitProviderType::Gitea,
    )
    .await;
    oxploy_infra::db::entities::gitea::ActiveModel {
        gitea_id: Set("gitea-acct-secrets".to_owned()),
        gitea_url: Set(fake.base_url()),
        gitea_internal_url: Set(None),
        redirect_uri: Set(Some("https://example.com/cb".to_owned())),
        client_id: Set(Some("cid-1".to_owned())),
        client_secret: Set(Some(sealed_with(&key_vec, "gt-secret"))),
        git_provider_id: Set("gp-gitea-secrets".to_owned()),
        access_token: Set(None),
        refresh_token: Set(None),
        expires_at: Set(None),
        scopes: Set(None),
        last_authenticated_at: Set(None),
    }
    .insert(&state.db)
    .await
    .unwrap();

    use oxploy_jobs::git_token::{
        TokenHost, access_token, account_of_refresh_token, exchange_code, refresh_now,
    };
    exchange_code(
        &state.db,
        key,
        TokenHost::Gitea,
        "gitea-acct-secrets",
        "code-1",
        "https://example.com/cb",
    )
    .await
    .unwrap();
    let raw = oxploy_infra::db::entities::gitea::Entity::find_by_id("gitea-acct-secrets")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    let stored_access = raw.access_token.clone().unwrap();
    let stored_refresh = raw.refresh_token.clone().unwrap();
    assert!(stored_access.starts_with("enc:"), "access token stored as {stored_access:?}");
    assert!(stored_refresh.starts_with("enc:"), "refresh token stored as {stored_refresh:?}");
    assert_eq!(opened(&key_vec, &stored_access), "gt-access-1");
    assert_eq!(opened(&key_vec, &stored_refresh), "gt-refresh-1");
    assert_eq!(
        access_token(&state.db, key, TokenHost::Gitea, "gitea-acct-secrets").await.unwrap(),
        "gt-access-1"
    );

    fake.set_payload(
        r#"{"access_token":"gt-access-2","refresh_token":"gt-refresh-2","expires_in":7200,"token_type":"bearer"}"#,
    )
    .await;
    refresh_now(&state.db, key, TokenHost::Gitea, "gitea-acct-secrets").await.unwrap();
    let raw = oxploy_infra::db::entities::gitea::Entity::find_by_id("gitea-acct-secrets")
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opened(&key_vec, raw.access_token.as_deref().unwrap()), "gt-access-2");
    assert_eq!(opened(&key_vec, raw.refresh_token.as_deref().unwrap()), "gt-refresh-2");
    assert_eq!(
        account_of_refresh_token(&state.db, key, TokenHost::Gitea, "gt-refresh-2").await.unwrap(),
        Some("gitea-acct-secrets".to_owned())
    );
    let seen = fake.seen().await;
    assert!(
        seen.contains("refresh_token=gt-refresh-1"),
        "host was not asked with the opened token: {seen}"
    );
}

// ---------------------------------------------------------------------------
// application.password (inline Docker registry password)
// ---------------------------------------------------------------------------

/// Saving the Docker provider seals the registry password; the worker's
/// opener (`decrypt_stored_with`, the explicit-key form of the
/// `decrypt_stored` the deploy calls) returns the original, and a legacy
/// plaintext row opens as it is.
#[tokio::test]
async fn secrets_at_rest_application_password_is_sealed_and_opened() {
    if skip_without_database().await {
        return;
    }
    let state = make_state().await;
    let key = state_key(&state);
    let org = new_organization(&state, "App Secrets Org").await;
    let (status, project) = call_json(
        &state,
        "POST",
        "/projects",
        json!({"name": "Secrets Project", "organization_id": org}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (status, app) = call_json(
        &state,
        "POST",
        "/applications",
        json!({"name": "secret-app", "project_id": project_id}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{app}");
    let app_id = app["id"].as_str().unwrap().to_owned();

    let (status, body) = call_json(
        &state,
        "POST",
        &format!("/applications/{app_id}/save-docker-provider"),
        json!({
            "docker_image": "example/app:1", "username": "reg-user",
            "password": "registry-secret", "registry_url": "https://registry.example.com"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!body.to_string().contains("registry-secret"), "response leaks the password: {body}");

    let raw = oxploy_infra::db::entities::application::Entity::find_by_id(&app_id)
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    let stored = raw.password.clone().expect("password stored");
    assert!(stored.starts_with("enc:"), "password stored as {stored:?}");
    assert_ne!(stored, "registry-secret");
    assert_eq!(opened(&key, &stored), "registry-secret");

    // Legacy plaintext row: the opener returns it as it is.
    let mut active: oxploy_infra::db::entities::application::ActiveModel = raw.into();
    active.password = Set(Some("legacy-secret".to_owned()));
    active.update(&state.db).await.unwrap();
    let raw = oxploy_infra::db::entities::application::Entity::find_by_id(&app_id)
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(opened(&key, raw.password.as_deref().unwrap()), "legacy-secret");

    // No password stays no password.
    let (status, body) = call_json(
        &state,
        "POST",
        &format!("/applications/{app_id}/save-docker-provider"),
        json!({"docker_image": "example/app:1", "username": "reg-user", "password": null, "registry_url": "https://registry.example.com"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let raw = oxploy_infra::db::entities::application::Entity::find_by_id(&app_id)
        .one(&state.db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(raw.password, None);
}
