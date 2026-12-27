//! P13.S03 acceptance, API side: GET /notifications/email-providers lists
//! the SMTP and Resend providers with their non-secret display fields and
//! never exposes passwords, usernames, or API keys. Real router, real
//! migrated Postgres, admin session cookie like the other API tests.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use oxploy_api::routers;
use oxploy_api::state::AppState;
use oxploy_infra::db::entities::enums::NotificationType;
use oxploy_infra::db::entities::{email_notification, notification, resend};
use oxploy_test_support::db::create_test_db_core;
use oxploy_test_support::skip_without_database;
use sea_orm::{ActiveModelTrait, DatabaseConnection, Set};

const AUTH_TOKEN: &str = "test-session-token-for-email-providers";

async fn setup_auth(db: &DatabaseConnection) {
    use chrono::Utc;
    use oxploy_auth::hash_session_token;

    let now = Utc::now().naive_utc();
    let user_id = "test-admin-user-id";
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set(user_id.to_string()),
        first_name: Set("Admin".to_string()),
        last_name: Set("Test".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("admin@test.com".to_string()),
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
    .expect("failed to create test admin user");

    oxploy_infra::db::entities::session::ActiveModel {
        id: Set("test-session-id".to_string()),
        user_id: Set(user_id.to_string()),
        token: Set(hash_session_token(AUTH_TOKEN)),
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
    .expect("failed to create test session");
}

fn notification_row(
    id: &str,
    name: &str,
    notification_type: NotificationType,
    email_id: Option<&str>,
    resend_id: Option<&str>,
) -> notification::ActiveModel {
    let off = Set(false);
    notification::ActiveModel {
        notification_id: Set(id.to_owned()),
        name: Set(name.to_owned()),
        app_deploy: off.clone(),
        app_build_error: off.clone(),
        database_backup: off.clone(),
        volume_backup: off.clone(),
        server_restart: off.clone(),
        server_backup: off.clone(),
        docker_cleanup: off.clone(),
        server_threshold: off.clone(),
        container_status_changed: off.clone(),
        restart_limit_reached: off.clone(),
        image_update_available: off.clone(),
        proxy_outdated: off.clone(),
        proxy_down: off.clone(),
        server_updates_pending: off.clone(),
        cloud_provision_failed: off.clone(),
        app_unhealthy: off.clone(),
        backup_failed: off.clone(),
        server_unreachable: off.clone(),
        high_disk_usage: off.clone(),
        certificate_expiring: off.clone(),
        api_token_expiring: off.clone(),
        scheduled_task: off.clone(),
        swarm_unhealthy: off.clone(),
        version_mismatch: off.clone(),
        weekly_digest: off,
        observability_alarm: Set(false),
        security_alert: Set(false),
        project_ids: Set(None),
        notification_type: Set(notification_type),
        created_at: Set("2026-12-11T00:00:00Z".to_owned()),
        updated_at: Set("2026-12-11T00:00:00Z".to_owned()),
        slack_id: Set(None),
        telegram_id: Set(None),
        discord_id: Set(None),
        email_id: Set(email_id.map(str::to_owned)),
        resend_id: Set(resend_id.map(str::to_owned)),
        gotify_id: Set(None),
        ntfy_id: Set(None),
        mattermost_id: Set(None),
        custom_id: Set(None),
        lark_id: Set(None),
        pushover_id: Set(None),
        teams_id: Set(None),
        organization_id: Set("org-test-1".to_owned()),
    }
}

async fn get_email_providers(state: AppState, authenticated: bool) -> (StatusCode, String) {
    let app = routers::build_api_v1_no_rate_limit(&state).with_state(state);
    let mut builder = Request::builder().uri("/notifications/email-providers");
    if authenticated {
        builder = builder.header("cookie", format!("__Host-oxploy_session={AUTH_TOKEN}"));
    }
    let req = builder.body(Body::empty()).unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn email_providers_lists_non_secret_display_fields() {
    if skip_without_database().await {
        return;
    }
    let db = create_test_db_core().await;
    setup_auth(&db).await;

    email_notification::ActiveModel {
        email_id: Set("email-1".to_owned()),
        smtp_server: Set("smtp.example.com".to_owned()),
        smtp_port: Set(587),
        username: Set("smtp-user-secret".to_owned()),
        password: Set("smtp-pass-secret".to_owned()),
        from_address: Set("alerts@example.com".to_owned()),
        to_addresses: Set(serde_json::json!(["ops@example.com"])),
    }
    .insert(&db)
    .await
    .expect("seed smtp provider");
    resend::ActiveModel {
        resend_id: Set("resend-1".to_owned()),
        api_key: Set("re_secret_key_value".to_owned()),
        from_address: Set("digest@example.com".to_owned()),
        to_addresses: Set(serde_json::json!(["ops@example.com"])),
    }
    .insert(&db)
    .await
    .expect("seed resend provider");

    notification_row(
        "notif-email-1",
        "mail-alerts",
        NotificationType::Email,
        Some("email-1"),
        None,
    )
    .insert(&db)
    .await
    .expect("seed email notification");
    notification_row(
        "notif-resend-1",
        "mail-digest",
        NotificationType::Resend,
        None,
        Some("resend-1"),
    )
    .insert(&db)
    .await
    .expect("seed resend notification");
    // A non-email channel is not an email provider and stays out.
    notification_row("notif-slack-1", "chat-alerts", NotificationType::Slack, None, None)
        .insert(&db)
        .await
        .expect("seed slack notification");

    let state = AppState::new_test(db);

    let (status, body) = get_email_providers(state.clone(), false).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "no session, no listing: {body}");

    let (status, body) = get_email_providers(state, true).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    for secret in ["smtp-pass-secret", "smtp-user-secret", "re_secret_key_value"] {
        assert!(!body.contains(secret), "response must not expose {secret}: {body}");
    }
    let providers: serde_json::Value = serde_json::from_str(&body).unwrap();
    let providers = providers.as_array().expect("provider list is an array");
    assert_eq!(providers.len(), 2, "only the email-capable channels are listed: {body}");

    let by_name = |name: &str| {
        providers
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or_else(|| panic!("provider {name} listed: {body}"))
            .clone()
    };
    let smtp = by_name("mail-alerts");
    assert_eq!(smtp["notification_type"], "email");
    assert_eq!(smtp["has_email"], true);
    assert_eq!(smtp["has_resend"], false);
    assert_eq!(smtp["from_address"], "alerts@example.com");
    assert_eq!(smtp["smtp_server"], "smtp.example.com");
    assert_eq!(smtp["smtp_port"], 587);

    let resend = by_name("mail-digest");
    assert_eq!(resend["notification_type"], "resend");
    assert_eq!(resend["has_email"], false);
    assert_eq!(resend["has_resend"], true);
    assert_eq!(resend["from_address"], "digest@example.com");
    assert!(resend.get("smtp_server").is_none(), "resend has no smtp server: {resend}");
}
