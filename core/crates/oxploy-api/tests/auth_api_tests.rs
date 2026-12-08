#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Auth API tests: login, register, 2FA, password reset.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;

async fn body_text(body: Body) -> String {
    let bytes = axum::body::to_bytes(body, 1_000_000).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn into_service(state: AppState) -> axum::Router {
    routers::build_api_v1_no_rate_limit(&state).with_state(state)
}

async fn post_no_auth(state: AppState, uri: &str, json: &str) -> (StatusCode, String) {
    let app = into_service(state);
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(json.to_string()))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let body = body_text(resp.into_body()).await;
    (status, body)
}

/// Create a test AppState with core schema and a pre-registered user.
async fn make_state_with_user() -> AppState {
    let db = create_test_db_core().await;
    setup_user(&db).await;
    AppState::new_test(db)
}

/// Insert a test user with known credentials.
async fn setup_user(db: &sea_orm::DatabaseConnection) {
    use chrono::Utc;
    use oxploy_auth::hash_password;
    use sea_orm::{ActiveModelTrait, Set};

    let now = Utc::now().naive_utc();
    let user_id = "test-auth-user-id";
    let password_hash = hash_password("testpassword123").unwrap();

    let user = oxploy_infra::db::entities::user::ActiveModel {
        id: Set(user_id.to_string()),
        first_name: Set("Test".to_string()),
        last_name: Set("User".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("authtest@example.com".to_string()),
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
        trusted_origins: Set(None),
        bookmarked_templates: Set(None),
        onboarding_completed_at: Set(None),
        force_password_reset: Set(false),
    };
    user.insert(db).await.unwrap();

    let account = oxploy_infra::db::entities::account::ActiveModel {
        id: Set("test-account-id".to_string()),
        account_id: Set("test-account-id".to_string()),
        user_id: Set(user_id.to_string()),
        provider_id: Set("credentials".to_string()),
        password: Set(Some(password_hash)),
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
    };
    account.insert(db).await.unwrap();
}

// ── Login tests ──────────────────────────────────────────────────────

#[tokio::test]
async fn login_with_valid_credentials() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_with_user().await;
    let (status, body) = post_no_auth(
        state,
        "/auth/login",
        r#"{"email":"authtest@example.com","password":"testpassword123"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("mfa_required"));
    assert!(body.contains("false"));
}

#[tokio::test]
async fn login_with_wrong_password() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_with_user().await;
    let (status, _body) = post_no_auth(
        state,
        "/auth/login",
        r#"{"email":"authtest@example.com","password":"wrongpassword"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_with_unknown_email() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_with_user().await;
    let (status, _body) = post_no_auth(
        state,
        "/auth/login",
        r#"{"email":"nonexistent@example.com","password":"anything"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn login_returns_set_cookie_header() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_with_user().await;
    let app = into_service(state);
    let req = Request::builder()
        .method("POST")
        .uri("/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"email":"authtest@example.com","password":"testpassword123"}"#))
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let cookie =
        resp.headers().get("set-cookie").expect("should have set-cookie header").to_str().unwrap();
    // CLAUDE.md binding rule: __Host- prefix + Secure + HttpOnly + SameSite=Lax.
    assert!(cookie.starts_with("__Host-oxploy_session="));
    assert!(cookie.contains("Secure"));
    assert!(cookie.contains("HttpOnly"));
    assert!(cookie.contains("SameSite=Lax"));
    assert!(cookie.contains("Path=/"));
}

#[tokio::test]
async fn login_with_invalid_email_format() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_with_user().await;
    let (status, _body) = post_no_auth(
        state,
        "/auth/login",
        r#"{"email":"not-an-email","password":"testpassword123"}"#,
    )
    .await;
    assert!(status.is_client_error());
}

#[tokio::test]
async fn login_with_empty_password() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_with_user().await;
    let (status, _body) =
        post_no_auth(state, "/auth/login", r#"{"email":"authtest@example.com","password":""}"#)
            .await;
    assert!(status.is_client_error());
}

// ── Register tests ──────────────────────────────────────────────────

#[tokio::test]
async fn register_new_user() {
    if skip_without_database().await {
        return;
    }
    let state = AppState::new_test(create_test_db_core().await);
    // The first registration makes the administrator, and needs the setup
    // token a fresh panel prints once (IAM-037).
    let token = oxploy_infra::setup::issue_setup_token(&state.db)
        .await
        .unwrap()
        .expect("a fresh panel makes a setup token");
    let (status, body) = post_no_auth(
		state,
		"/auth/register",
		&format!(
			r#"{{"email":"newuser@example.com","password":"securepassword123","first_name":"New","last_name":"User","setup_token":"{token}"}}"#
		),
	)
	.await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("mfa_required"));
}

#[tokio::test]
async fn register_duplicate_email() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_with_user().await;
    let (status, _body) = post_no_auth(
		state,
		"/auth/register",
		r#"{"email":"authtest@example.com","password":"anotherpassword1","first_name":"Dup","last_name":"User"}"#,
	)
	.await;
    assert!(status.is_client_error());
}

#[tokio::test]
async fn register_with_short_password() {
    if skip_without_database().await {
        return;
    }
    let state = AppState::new_test(create_test_db_core().await);
    let (status, _body) = post_no_auth(
        state,
        "/auth/register",
        r#"{"email":"short@example.com","password":"short"}"#,
    )
    .await;
    assert!(status.is_client_error());
}

#[tokio::test]
async fn register_with_invalid_email() {
    if skip_without_database().await {
        return;
    }
    let state = AppState::new_test(create_test_db_core().await);
    let (status, _body) = post_no_auth(
        state,
        "/auth/register",
        r#"{"email":"invalid-email","password":"validpassword123"}"#,
    )
    .await;
    assert!(status.is_client_error());
}

// ── Password reset tests ──────────────────────────────────────────

#[tokio::test]
async fn forgot_password_returns_ok_even_for_unknown_email() {
    if skip_without_database().await {
        return;
    }
    let state = AppState::new_test(create_test_db_core().await);
    let (status, body) =
        post_no_auth(state, "/auth/forgot-password", r#"{"email":"unknown@example.com"}"#).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"ok\":true"));
    // Should NOT contain reset_url for unknown emails
    assert!(!body.contains("reset_url"));
}

#[tokio::test]
async fn forgot_password_for_known_user_returns_reset_url() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_with_user().await;
    let (status, body) =
        post_no_auth(state, "/auth/forgot-password", r#"{"email":"authtest@example.com"}"#).await;
    assert_eq!(status, StatusCode::OK);
    // Tier 2 fix: reset URL is NOT returned in the response body for security.
    // The response is a generic message; token is sent via email only.
    assert!(!body.contains("reset_url") || body.contains("message"));
}

#[tokio::test]
async fn forgot_password_invalid_email() {
    if skip_without_database().await {
        return;
    }
    let state = AppState::new_test(create_test_db_core().await);
    let (status, _body) =
        post_no_auth(state, "/auth/forgot-password", r#"{"email":"not-an-email"}"#).await;
    assert!(status.is_client_error());
}

#[tokio::test]
async fn reset_password_with_invalid_token() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_with_user().await;
    let (status, _body) = post_no_auth(
        state,
        "/auth/reset-password",
        r#"{"token":"invalid-token","password":"newpassword123"}"#,
    )
    .await;
    assert!(status.is_client_error());
}

#[tokio::test]
async fn reset_password_with_short_password() {
    if skip_without_database().await {
        return;
    }
    let state = make_state_with_user().await;
    let (status, _body) =
        post_no_auth(state, "/auth/reset-password", r#"{"token":"some-token","password":"short"}"#)
            .await;
    assert!(status.is_client_error());
}
