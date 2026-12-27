#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Secrets sealed at rest (P15.S03): the TOTP seed, the basic-auth
//! (`security`) password and the global SSH private key.
//!
//! Each test drives the real endpoints against a migrated Postgres, then
//! reads the raw stored column — proving what is at rest, not what the API
//! echoes — and proves the read path still works: the enrollment returns
//! the plaintext seed and a code made from it verifies (including a
//! legacy plaintext row), the generated proxy config carries the opened
//! password, and the saved SSH key decrypts back to the original PEM.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::crypto::{decrypt_value, encrypt_value};
use oxploy_api::routers;
use oxploy_api::state::{AppConfig, AppState};
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};

const ADMIN_TOKEN: &str = "test-session-token-for-secrets-tests";
const USER_ID: &str = "01ARZ3NDEKTSV4RRFFQ69G5FAV"; // a ULID: AuthContext parses the session user id
const EMAIL: &str = "admin@secrets.test";
const PASSWORD: &str = "testpassword123";

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

async fn insert_user(db: &sea_orm::DatabaseConnection, id: &str, email: &str, two_factor: bool) {
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(id.to_string()),
        first_name: Set("Test".to_string()),
        last_name: Set("User".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(Some(two_factor)),
        email: Set(email.to_string()),
        email_verified: Set(true),
        image: Set(None),
        banned: Set(None),
        ban_reason: Set(None),
        ban_expires: Set(None),
        updated_at: Set(now),
        role: Set("admin".to_string()),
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

/// The admin user, its live session, and its credentials account (the
/// password enroll/2FA flows verify against).
async fn setup_admin(db: &sea_orm::DatabaseConnection) {
    let now = chrono::Utc::now().naive_utc();
    insert_user(db, USER_ID, EMAIL, false).await;
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set("secrets-admin-session".to_string()),
        user_id: Set(USER_ID.to_string()),
        token: Set(oxploy_auth::hash_session_token(ADMIN_TOKEN)),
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
    oxploy_infra::db::entities::account::ActiveModel {
        id: Set("secrets-admin-account".to_string()),
        account_id: Set("secrets-admin-account".to_string()),
        user_id: Set(USER_ID.to_string()),
        provider_id: Set("credentials".to_string()),
        password: Set(Some(oxploy_auth::hash_password(PASSWORD).unwrap())),
        reset_password_token: Set(None),
        reset_password_expires_at: Set(None),
        access_token: Set(None),
        refresh_token: Set(None),
        id_token: Set(None),
        access_token_expires_at: Set(None),
        refresh_token_expires_at: Set(None),
        scope: Set(None),
        is2fa_enabled: Set(false),
        confirmation_token: Set(None),
        confirmation_expires_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
    }
    .insert(db)
    .await
    .unwrap();
}

async fn secrets_state() -> AppState {
    let db = create_test_db_core().await;
    setup_admin(&db).await;
    let mut state = AppState::new_test(db);
    state.config = Arc::new(AppConfig { data_dir: "/tmp".into(), ..AppConfig::default() });
    state
}

fn app(state: &AppState) -> axum::Router {
    routers::build_api_v1_no_rate_limit(state).with_state(state.clone())
}

async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
    authed: bool,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if authed {
        builder = builder.header("cookie", format!("__Host-oxploy_session={ADMIN_TOKEN}"));
    }
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder.body(body.map_or_else(Body::empty, |b| Body::from(b.to_string()))).unwrap();
    let resp = tower::ServiceExt::oneshot(app(state), req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 10_000_000).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text)
        .unwrap_or_else(|_| json!({ "_raw": text, "_note": "body was not JSON" }));
    (status, value)
}

async fn call(
    state: &AppState,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    send(state, method, uri, body, true).await
}

async fn challenge_after_password(
    state: &AppState,
    email: &str,
    code: &str,
) -> (StatusCode, Value) {
    let login = Request::builder()
        .method("POST")
        .uri("/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(json!({"email": email, "password": PASSWORD}).to_string()))
        .unwrap();
    let response = tower::ServiceExt::oneshot(app(state), login).await.unwrap();
    let pending = response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok()?.split(';').next())
        .find(|pair| pair.starts_with("__Host-oxploy_2fa="))
        .expect("pending sign-in cookie")
        .to_owned();
    let request = Request::builder()
        .method("POST")
        .uri("/auth/2fa/challenge")
        .header("content-type", "application/json")
        .header("cookie", pending)
        .body(Body::from(json!({"email": email, "code": code}).to_string()))
        .unwrap();
    let response = tower::ServiceExt::oneshot(app(state), request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1_000_000).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// Create an application through the API (org -> project -> application)
/// and return its id: the basic-auth endpoints refuse an unknown one.
async fn new_application(state: &AppState) -> String {
    let (status, org) = call(
        state,
        "POST",
        "/organizations",
        Some(json!({"name": "Secrets Org", "owner_id": USER_ID})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{org}");
    let org_id = org["id"].as_str().unwrap().to_owned();
    let (status, project) = call(
        state,
        "POST",
        "/projects",
        Some(json!({"name": "Secrets Project", "organization_id": org_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{project}");
    let project_id = project["id"].as_str().unwrap().to_owned();
    let (status, application) = call(
        state,
        "POST",
        "/applications",
        Some(json!({"name": "secrets-app", "project_id": project_id})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{application}");
    application["id"].as_str().unwrap().to_owned()
}

// ---------------------------------------------------------------------------
// TOTP code generation (RFC 4226/6238, SHA-1 — the panel's parameters)
// ---------------------------------------------------------------------------

fn base32_decode(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for ch in text.chars() {
        if ch == '=' {
            break;
        }
        let value = match ch {
            'A'..='Z' => ch as u32 - 'A' as u32,
            'a'..='z' => ch as u32 - 'a' as u32,
            '2'..='7' => ch as u32 - '2' as u32 + 26,
            _ => continue,
        };
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xFF).expect("a base32 byte"));
        }
    }
    out
}

fn totp_code(secret_base32: &str) -> String {
    let key = base32_decode(secret_base32);
    let counter =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() / 30;
    let hmac_key = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &key);
    let signature = ring::hmac::sign(&hmac_key, &counter.to_be_bytes());
    let digest = signature.as_ref();
    let offset = (digest[19] & 0x0f) as usize;
    let value = u32::from(digest[offset] & 0x7f) << 24
        | u32::from(digest[offset + 1]) << 16
        | u32::from(digest[offset + 2]) << 8
        | u32::from(digest[offset + 3]);
    format!("{:06}", value % 1_000_000)
}

// ---------------------------------------------------------------------------
// two_factor.secret
// ---------------------------------------------------------------------------

/// Enrollment stores the TOTP seed sealed, returns it in plaintext, and a
/// code generated from that plaintext verifies — both through the
/// enrollment verification and through the login challenge.
#[tokio::test]
async fn two_factor_secret_is_sealed_at_rest_and_verifies() {
    if skip_without_database().await {
        return;
    }
    let state = secrets_state().await;
    assert!(state.encryption_key.is_some(), "the test state carries a data key");

    let (status, enrolled) =
        call(&state, "POST", "/auth/2fa/enroll", Some(json!({"password": PASSWORD}))).await;
    assert_eq!(status, StatusCode::OK, "{enrolled}");
    let plaintext_secret = enrolled["secret"].as_str().unwrap().to_owned();
    assert_ne!(plaintext_secret, "");
    assert!(!plaintext_secret.starts_with("enc:"), "the response is the seed the user copies");

    // At rest the seed is sealed, and opens back to the enrolled plaintext.
    let row = oxploy_infra::db::services::auth::find_two_factor_by_user(&state.db, USER_ID)
        .await
        .unwrap()
        .expect("2FA row exists after enrollment");
    assert!(row.secret.starts_with("enc:"), "stored secret is plaintext: {}", row.secret);
    assert_ne!(row.secret, plaintext_secret);
    assert_eq!(
        decrypt_value(state.encryption_key.as_deref(), &row.secret).unwrap(),
        plaintext_secret
    );

    // A code from the returned plaintext seed verifies (enrollment path)…
    let code = totp_code(&plaintext_secret);
    let (status, verified) =
        call(&state, "POST", "/auth/2fa/verify", Some(json!({"code": code}))).await;
    assert_eq!(status, StatusCode::OK, "{verified}");
    assert_eq!(verified["enabled"], json!(true));

    // …and through the login challenge, which opens the same sealed seed.
    let (status, challenge) =
        challenge_after_password(&state, EMAIL, &totp_code(&plaintext_secret)).await;
    assert_eq!(status, StatusCode::OK, "{challenge}");
    assert_eq!(challenge["mfa_required"], json!(false));
}

/// A row written before sealing existed (plaintext seed) still verifies
/// through the challenge: the open step passes legacy values through.
#[tokio::test]
async fn two_factor_legacy_plaintext_secret_still_verifies() {
    if skip_without_database().await {
        return;
    }
    let state = secrets_state().await;

    let legacy_secret = oxploy_auth::generate_secret().unwrap();
    insert_user(&state.db, "legacy-user", "legacy@secrets.test", true).await;
    // Written directly, as rows written before this change stand in the DB.
    oxploy_infra::db::services::auth::create_two_factor(
        &state.db,
        "legacy-user".to_string(),
        legacy_secret.clone(),
        "[]".to_string(),
    )
    .await
    .unwrap();

    oxploy_infra::db::services::auth::create_account(
        &state.db,
        "legacy-user".to_string(),
        "credentials".to_string(),
        "legacy-user".to_string(),
        Some(oxploy_auth::hash_password(PASSWORD).unwrap()),
    )
    .await
    .unwrap();

    let (status, challenge) =
        challenge_after_password(&state, "legacy@secrets.test", &totp_code(&legacy_secret)).await;
    assert_eq!(status, StatusCode::OK, "{challenge}");
}

// ---------------------------------------------------------------------------
// security.password
// ---------------------------------------------------------------------------

async fn stored_security_password(
    db: &sea_orm::DatabaseConnection,
    id: &str,
) -> oxploy_infra::db::entities::security::Model {
    oxploy_infra::db::entities::security::Entity::find()
        .filter(oxploy_infra::db::entities::security::Column::SecurityId.eq(id))
        .one(db)
        .await
        .unwrap()
        .expect("security row exists")
}

/// A created (and then rotated) basic-auth password is stored sealed, and
/// the proxy-config read opens it back to the plaintext the middleware
/// carries. A legacy plaintext row still opens for the same config.
#[tokio::test]
async fn security_password_is_sealed_at_rest_and_opened_for_proxy_config() {
    if skip_without_database().await {
        return;
    }
    let state = secrets_state().await;
    let application_id = new_application(&state).await;

    let (status, created) = call(
        &state,
        "POST",
        "/security",
        Some(json!({
            "username": "admin",
            "password": "s3cret-pw",
            "application_id": application_id,
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    assert!(created.get("password").is_none(), "response leaks password: {created}");
    let security_id = created["id"].as_str().unwrap().to_owned();

    let row = stored_security_password(&state.db, &security_id).await;
    assert!(row.password.starts_with("enc:"), "stored password is plaintext: {}", row.password);
    assert_eq!(decrypt_value(state.encryption_key.as_deref(), &row.password).unwrap(), "s3cret-pw");

    // The generated middleware config carries the opened password, never
    // the sealed form.
    let (status, config) =
        call(&state, "POST", &format!("/security/{security_id}/generate-config"), None).await;
    assert_eq!(status, StatusCode::OK, "{config}");
    let yaml = config["yaml"].as_str().unwrap().to_owned();
    assert!(yaml.contains("admin:s3cret-pw"), "config does not carry the password: {yaml}");
    assert!(!yaml.contains("enc:"), "config leaked ciphertext: {yaml}");

    // Rotating the password seals the new value the same way.
    let (status, rotated) = call(
        &state,
        "PATCH",
        &format!("/security/{security_id}"),
        Some(json!({"password": "rotated-pw"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rotated}");
    let row = stored_security_password(&state.db, &security_id).await;
    assert!(row.password.starts_with("enc:"), "rotated password is plaintext: {}", row.password);
    assert_eq!(
        decrypt_value(state.encryption_key.as_deref(), &row.password).unwrap(),
        "rotated-pw"
    );

    // A legacy plaintext row (inserted directly, as pre-sealing rows stand)
    // opens into the same config, sealed siblings included.
    oxploy_infra::db::services::infra::create_security(
        &state.db,
        "legacy".to_string(),
        "plain-pw".to_string(),
        application_id,
    )
    .await
    .unwrap();
    let (status, config) =
        call(&state, "POST", &format!("/security/{security_id}/generate-config"), None).await;
    assert_eq!(status, StatusCode::OK, "{config}");
    let yaml = config["yaml"].as_str().unwrap().to_owned();
    assert!(yaml.contains("admin:rotated-pw"), "sealed sibling not opened: {yaml}");
    assert!(yaml.contains("legacy:plain-pw"), "legacy plaintext not opened: {yaml}");
}

// ---------------------------------------------------------------------------
// web_server_settings.ssh_private_key
// ---------------------------------------------------------------------------

async fn stored_settings(
    db: &sea_orm::DatabaseConnection,
) -> oxploy_infra::db::entities::web_server_settings::Model {
    oxploy_infra::db::services::core::find_web_server_settings(db, "default")
        .await
        .unwrap()
        .expect("settings row exists")
}

/// The saved global SSH private key is stored sealed and opens back to the
/// original PEM; a legacy plaintext value in the column passes the open
/// step unchanged. (No endpoint reads the key back today — the save is the
/// only write — so the open asserted here is `crypto::decrypt_value`, the
/// function a reader uses.)
#[tokio::test]
async fn ssh_private_key_is_sealed_at_rest() {
    if skip_without_database().await {
        return;
    }
    let state = secrets_state().await;
    oxploy_infra::db::entities::web_server_settings::ActiveModel {
        id: Set("default".to_string()),
        ..Default::default()
    }
    .insert(&state.db)
    .await
    .unwrap();

    let pem = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----\n";
    let (status, saved) =
        call(&state, "POST", "/settings/save-ssh-key", Some(json!({"private_key": pem}))).await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    let row = stored_settings(&state.db).await;
    let stored = row.ssh_private_key.clone().expect("key stored");
    assert!(stored.starts_with("enc:"), "stored key is plaintext: {stored}");
    assert_eq!(decrypt_value(state.encryption_key.as_deref(), &stored).unwrap(), pem);

    // The sealing helper itself: an already-sealed value is not the input
    // shape a second save would take, but a legacy plaintext row must open
    // as it is.
    let legacy = encrypt_value(None, pem).unwrap();
    assert_eq!(legacy, pem);
    assert_eq!(decrypt_value(state.encryption_key.as_deref(), &legacy).unwrap(), pem);

    // And a plaintext row standing in the column opens unchanged, exactly
    // as a pre-sealing row would for a reader.
    let mut active: oxploy_infra::db::entities::web_server_settings::ActiveModel = row.into();
    active.ssh_private_key = Set(Some(pem.to_string()));
    active.update(&state.db).await.unwrap();
    let row = stored_settings(&state.db).await;
    assert_eq!(
        decrypt_value(state.encryption_key.as_deref(), row.ssh_private_key.as_deref().unwrap())
            .unwrap(),
        pem
    );
}
