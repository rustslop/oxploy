//! P16.S08: a feature marked Stable has a scenario in the E2E suite.
//!
//! The registry (`oxploy_api::routers::feature_maturity`) is one table of features, each with
//! its label and its reason. A feature marked Stable names the scenarios of the suite
//! (`oxploy_e2e::scenarios`) that cover it. This holds every Stable feature to at least one
//! scenario that exists and that must pass: a scenario registered as waiting for a plan step
//! is, by the suite's own definition, for a feature that is not built yet.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use oxploy_api::routers::feature_maturity::{FEATURE_MATURITY, Maturity};
use oxploy_e2e::scenarios;

#[test]
fn feature_maturity_every_stable_feature_names_a_scenario_that_must_pass() {
    let suite = scenarios::all();
    let mut problems = Vec::new();
    for entry in FEATURE_MATURITY {
        if entry.maturity == Maturity::Stable && entry.scenarios.is_empty() {
            problems.push(format!(
                "`{}` is marked Stable and names no scenario of the E2E suite",
                entry.key
            ));
        }
        for name in entry.scenarios {
            let Some(scenario) = suite.iter().find(|scenario| scenario.name == *name) else {
                problems.push(format!(
                    "`{}` names `{name}`, which is not a scenario of the E2E suite",
                    entry.key
                ));
                continue;
            };
            if let Some(step) = scenario.waits_for {
                problems.push(format!(
                    "`{}` names `{name}`, which is registered as waiting for {step} and so \
                     does not have to pass",
                    entry.key
                ));
            }
        }
    }
    assert!(
        problems.is_empty(),
        "the Stable features of the registry are not each covered by a scenario:\n{}",
        problems.join("\n")
    );
}

#[tokio::test]
async fn feature_maturity_api_lists_each_label_and_its_reason() {
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use oxploy_api::routers;
    use oxploy_api::state::AppState;
    use oxploy_test_support::db::create_test_db_core;
    use oxploy_test_support::skip_without_database;
    use sea_orm::{ActiveModelTrait, Set};

    if skip_without_database().await {
        return;
    }
    let db = create_test_db_core().await;
    let now = chrono::Utc::now().naive_utc();
    oxploy_infra::db::entities::user::ActiveModel {
        id: Set("fm-admin-user".to_string()),
        first_name: Set("Fm".to_string()),
        last_name: Set("Admin".to_string()),
        is_registered: Set(true),
        expiration_date: Set("2099-12-31".to_string()),
        created_at_text: Set(now.to_string()),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email: Set("fm@test".to_string()),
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
    .insert(&db)
    .await
    .unwrap();
    oxploy_infra::db::entities::session::ActiveModel {
        id: Set("fm-admin-session".to_string()),
        user_id: Set("fm-admin-user".to_string()),
        token: Set(oxploy_auth::hash_session_token("fm-token")),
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
    .insert(&db)
    .await
    .unwrap();

    let state = AppState::new_test(db);
    let app = routers::build_api_v1_no_rate_limit(&state).with_state(state.clone());
    let req = Request::builder()
        .uri("/settings/feature-maturity")
        .header("cookie", "__Host-oxploy_session=fm-token")
        .body(Body::empty())
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app, req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(resp.into_body(), 1_000_000).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let features = body["features"].as_array().expect("features list");
    assert_eq!(features.len(), oxploy_api::routers::feature_maturity::FEATURE_MATURITY.len());
    assert_eq!(features.len(), 26);
    for entry in features {
        assert!(!entry["key"].as_str().unwrap_or_default().is_empty(), "{entry}");
        assert!(!entry["reason"].as_str().unwrap_or_default().is_empty(), "{entry}");
        assert!(
            matches!(entry["maturity"].as_str(), Some("stable" | "beta" | "experimental")),
            "{entry}"
        );
    }
    let ai = features.iter().find(|e| e["key"] == "ai").expect("ai entry");
    assert_eq!(ai["maturity"], serde_json::json!("beta"), "{ai}");
    assert!(ai["reason"].as_str().unwrap().contains("AI providers"), "{ai}");
    let keys: std::collections::BTreeSet<&str> =
        features.iter().filter_map(|e| e["key"].as_str()).collect();
    assert_eq!(keys.len(), features.len(), "duplicate keys");
}
