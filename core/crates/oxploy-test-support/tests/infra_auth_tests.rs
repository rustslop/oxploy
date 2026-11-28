//! Integration tests for `oxploy_infra::db::services::auth`.
//!
//! Uses the shared `create_test_db_auth()` helper from `oxploy_test_support`
//! so that table-creation DDL is not duplicated across test files.

#![allow(clippy::expect_used, clippy::items_after_statements)]

use chrono::{TimeDelta, Utc};
use oxploy_infra::db::services::auth::*;
use oxploy_test_support::skip_without_database;
use sea_orm::Set;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Create a basic test user via the auth service.
async fn create_test_user(
    db: &sea_orm::DatabaseConnection,
    email: &str,
    is_admin: bool,
) -> oxploy_infra::db::entities::user::Model {
    create_user(db, email.to_string(), is_admin).await.expect("failed to create test user")
}

// ---------------------------------------------------------------------------
// User Service Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_create_user_returns_model_with_defaults() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "alice@example.com", false).await;

    // ID is a ULID (26 chars).
    assert_eq!(user.id.len(), 26);
    assert_eq!(user.email, "alice@example.com");
    assert_eq!(user.role, "user");
    assert!(user.is_registered);
    assert!(!user.email_verified);
    assert_eq!(user.first_name, "");
    assert_eq!(user.last_name, "");
    assert!(!user.enable_paid_features);
    assert!(!user.allow_impersonation);
    assert_eq!(user.servers_quantity, 1);
}

#[tokio::test]
async fn test_create_admin_user_gets_admin_role() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "admin@example.com", true).await;

    assert_eq!(user.role, "admin");
}

#[tokio::test]
async fn test_create_user_unique_email_constraint() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    create_test_user(&db, "dup@example.com", false).await;

    let result = create_user(&db, "dup@example.com".to_string(), false).await;
    assert!(result.is_err(), "expected unique constraint violation for duplicate email");
}

#[tokio::test]
async fn test_find_user_by_id() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let created = create_test_user(&db, "find-by-id@example.com", false).await;

    let found =
        find_user_by_id(&db, &created.id).await.expect("query failed").expect("user not found");

    assert_eq!(found.id, created.id);
    assert_eq!(found.email, created.email);
    assert_eq!(found.role, created.role);
}

#[tokio::test]
async fn test_find_user_by_id_not_found() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let result = find_user_by_id(&db, "01JXXXXXXXXXXXXX").await.expect("query failed");

    assert!(result.is_none());
}

#[tokio::test]
async fn test_find_user_by_email() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let created = create_test_user(&db, "lookup@example.com", false).await;

    let found = find_user_by_email(&db, "lookup@example.com")
        .await
        .expect("query failed")
        .expect("user not found by email");

    assert_eq!(found.id, created.id);
}

#[tokio::test]
async fn test_find_user_by_email_not_found() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let found = find_user_by_email(&db, "nope@example.com").await.expect("query failed");

    assert!(found.is_none());
}

#[tokio::test]
async fn test_find_all_users_empty() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let users = find_all_users(&db).await.expect("query failed");
    assert_eq!(users, [] as [oxploy_infra::db::entities::user::Model; 0]);
}

#[tokio::test]
async fn test_find_all_users_returns_all() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    create_test_user(&db, "all1@example.com", false).await;
    create_test_user(&db, "all2@example.com", true).await;
    create_test_user(&db, "all3@example.com", false).await;

    let users = find_all_users(&db).await.expect("query failed");
    assert_eq!(users.len(), 3);
}

#[tokio::test]
async fn test_update_user() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "update-me@example.com", false).await;

    use oxploy_infra::db::entities::user;

    let user_id = user.id.clone();
    let mut active: user::ActiveModel = user.into();
    active.first_name = Set("Jane".to_string());
    active.last_name = Set("Doe".to_string());
    active.email = Set("jane.doe@example.com".to_string());
    active.role = Set("admin".to_string());

    let updated = update_user(&db, &user_id, active).await.expect("update failed");

    assert_eq!(updated.first_name, "Jane");
    assert_eq!(updated.last_name, "Doe");
    assert_eq!(updated.email, "jane.doe@example.com");
    assert_eq!(updated.role, "admin");
}

#[tokio::test]
async fn test_delete_user() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "delete-me@example.com", false).await;

    let result = delete_user(&db, &user.id).await.expect("delete failed");
    assert_eq!(result.rows_affected, 1);

    let found = find_user_by_id(&db, &user.id).await.expect("query failed");
    assert!(found.is_none());
}

#[tokio::test]
async fn test_delete_nonexistent_user() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let result = delete_user(&db, "01JXXXXXXXXXXXXX").await.expect("delete failed");
    assert_eq!(result.rows_affected, 0);
}

// ---------------------------------------------------------------------------
// Session Service Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_create_session_and_find_by_token() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "session@example.com", false).await;

    let expires_at = Utc::now().naive_utc() + TimeDelta::hours(24);
    let session = create_session(&db, user.id.clone(), "tok_abc123".to_string(), expires_at)
        .await
        .expect("failed to create session");

    assert_eq!(session.id.len(), 26);
    assert_eq!(session.token, "tok_abc123");
    assert_eq!(session.user_id, user.id);

    let found = find_session_by_token(&db, "tok_abc123")
        .await
        .expect("query failed")
        .expect("session not found");

    assert_eq!(found.id, session.id);
    assert_eq!(found.token, "tok_abc123");
    assert_eq!(found.user_id, user.id);
}

#[tokio::test]
async fn test_create_session_unique_token_constraint() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "dup-tok@example.com", false).await;
    let expires_at = Utc::now().naive_utc() + TimeDelta::hours(24);

    create_session(&db, user.id.clone(), "same_token".to_string(), expires_at)
        .await
        .expect("first session creation failed");

    let result = create_session(&db, user.id, "same_token".to_string(), expires_at).await;
    assert!(result.is_err(), "expected unique constraint violation for duplicate token");
}

#[tokio::test]
async fn test_find_session_by_token_not_found() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let found = find_session_by_token(&db, "nonexistent_token").await.expect("query failed");

    assert!(found.is_none());
}

#[tokio::test]
async fn test_delete_session() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "del-sess@example.com", false).await;
    let expires_at = Utc::now().naive_utc() + TimeDelta::hours(24);

    let session = create_session(&db, user.id, "del_tok".to_string(), expires_at)
        .await
        .expect("create session failed");

    let result = delete_session(&db, &session.id).await.expect("delete session failed");
    assert_eq!(result.rows_affected, 1);

    let found = find_session_by_token(&db, "del_tok").await.expect("query failed");
    assert!(found.is_none());
}

#[tokio::test]
async fn test_delete_session_cascade_with_user() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "cascade-sess@example.com", false).await;
    let expires_at = Utc::now().naive_utc() + TimeDelta::hours(24);

    create_session(&db, user.id.clone(), "cascade_tok".to_string(), expires_at)
        .await
        .expect("create session failed");

    // Deleting the user should cascade-delete the session.
    delete_user(&db, &user.id).await.expect("delete user failed");

    let found = find_session_by_token(&db, "cascade_tok").await.expect("query failed");
    assert!(found.is_none(), "session should be cascade-deleted when user is deleted");
}

// ---------------------------------------------------------------------------
// API Key Service Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_create_api_key_and_find_by_prefix() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "apikey@example.com", false).await;

    let key = create_api_key(
        &db,
        "my-api-key".to_string(),
        "hashed_secret_value".to_string(),
        "oai_abc".to_string(),
        user.id.clone(),
    )
    .await
    .expect("failed to create api key");

    assert_eq!(key.id.len(), 26);
    assert_eq!(key.name.as_deref(), Some("my-api-key"));
    assert_eq!(key.key, "hashed_secret_value");
    assert_eq!(key.prefix.as_deref(), Some("oai_abc"));
    assert_eq!(key.start.as_deref(), Some("oai_abc"));
    assert_eq!(key.reference_id, user.id);
    assert_eq!(key.enabled, Some(true));
    assert_eq!(key.config_id, "default");

    let found = find_api_key_by_prefix(&db, "oai_abc")
        .await
        .expect("query failed")
        .expect("api key not found by prefix");

    assert_eq!(found.id, key.id);
    assert_eq!(found.prefix.as_deref(), Some("oai_abc"));
}

#[tokio::test]
async fn test_find_api_key_by_prefix_not_found() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let found = find_api_key_by_prefix(&db, "no_such_prefix").await.expect("query failed");

    assert!(found.is_none());
}

#[tokio::test]
async fn test_delete_api_key() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "del-key@example.com", false).await;

    let key = create_api_key(
        &db,
        "temp-key".to_string(),
        "hash".to_string(),
        "tmp_".to_string(),
        user.id,
    )
    .await
    .expect("create api key failed");

    let result = delete_api_key(&db, &key.id).await.expect("delete api key failed");
    assert_eq!(result.rows_affected, 1);
}

#[tokio::test]
async fn test_delete_api_key_cascade_with_user() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "cascade-key@example.com", false).await;

    let key = create_api_key(
        &db,
        "user-key".to_string(),
        "hash".to_string(),
        "usr_".to_string(),
        user.id.clone(),
    )
    .await
    .expect("create api key failed");

    let found = find_api_key_by_prefix(&db, "usr_").await.expect("query failed");
    assert_eq!(
        found.map(|found| found.id),
        Some(key.id),
        "the key is found by its prefix before its user is deleted"
    );

    delete_user(&db, &user.id).await.expect("delete user failed");

    let found = find_api_key_by_prefix(&db, "usr_").await.expect("query failed");
    assert!(found.is_none(), "api key should be cascade-deleted when user is deleted");
}

// ---------------------------------------------------------------------------
// Two-Factor Service Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_create_two_factor_and_find_by_user() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "2fa@example.com", false).await;

    let record = create_two_factor(
        &db,
        user.id.clone(),
        "JBSWY3DPEHPK3PXP".to_string(),
        "code1,code2,code3".to_string(),
    )
    .await
    .expect("failed to create 2fa record");

    assert_eq!(record.id.len(), 26);
    assert_eq!(record.secret, "JBSWY3DPEHPK3PXP");
    assert_eq!(record.backup_codes, "code1,code2,code3");
    assert_eq!(record.user_id, user.id);

    let found =
        find_two_factor_by_user(&db, &user.id).await.expect("query failed").expect("2fa not found");

    assert_eq!(found.id, record.id);
    assert_eq!(found.secret, "JBSWY3DPEHPK3PXP");
}

#[tokio::test]
async fn test_find_two_factor_by_user_not_found() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let found = find_two_factor_by_user(&db, "nonexistent-user").await.expect("query failed");

    assert!(found.is_none());
}

#[tokio::test]
async fn test_two_factor_cascade_with_user() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "2fa-cascade@example.com", false).await;

    create_two_factor(&db, user.id.clone(), "SECRET".to_string(), "codes".to_string())
        .await
        .expect("create 2fa failed");

    delete_user(&db, &user.id).await.expect("delete user failed");

    let found = find_two_factor_by_user(&db, &user.id).await.expect("query failed");
    assert!(found.is_none(), "2fa record should be cascade-deleted when user is deleted");
}

// ---------------------------------------------------------------------------
// Account Service Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_create_account_with_password() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "acct@example.com", false).await;

    let account = create_account(
        &db,
        user.id.clone(),
        "credentials".to_string(),
        "acct_123".to_string(),
        Some("$argon2id$v=19$m=...".to_string()),
    )
    .await
    .expect("failed to create account");

    assert_eq!(account.id.len(), 26);
    assert_eq!(account.provider_id, "credentials");
    assert_eq!(account.account_id, "acct_123");
    assert_eq!(account.user_id, user.id);
    assert_eq!(account.password.as_deref(), Some("$argon2id$v=19$m=..."));
    assert!(!account.is2fa_enabled);
}

#[tokio::test]
async fn test_create_account_without_password() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "oauth@example.com", false).await;

    let account =
        create_account(&db, user.id.clone(), "github".to_string(), "gh_456".to_string(), None)
            .await
            .expect("failed to create oauth account");

    assert_eq!(account.provider_id, "github");
    assert!(account.password.is_none());
}

#[tokio::test]
async fn test_find_account_by_id() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "find-acct@example.com", false).await;

    let created = create_account(
        &db,
        user.id,
        "credentials".to_string(),
        "acct_find".to_string(),
        Some("pw_hash".to_string()),
    )
    .await
    .expect("create account failed");

    let found = find_account_by_id(&db, &created.id)
        .await
        .expect("query failed")
        .expect("account not found");

    assert_eq!(found.id, created.id);
    assert_eq!(found.account_id, "acct_find");
}

#[tokio::test]
async fn test_find_account_by_id_not_found() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let found = find_account_by_id(&db, "nonexistent").await.expect("query failed");
    assert!(found.is_none());
}

#[tokio::test]
async fn test_find_credentials_account_by_user() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "creds@example.com", false).await;

    create_account(
        &db,
        user.id.clone(),
        "credentials".to_string(),
        "creds_acct".to_string(),
        Some("hashed_pw".to_string()),
    )
    .await
    .expect("create credentials account failed");

    let found = find_credentials_account_by_user(&db, &user.id)
        .await
        .expect("query failed")
        .expect("credentials account not found");

    assert_eq!(found.provider_id, "credentials");
    assert_eq!(found.password.as_deref(), Some("hashed_pw"));
}

#[tokio::test]
async fn test_find_credentials_account_ignores_oauth_accounts() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "mixed@example.com", false).await;

    // Create a GitHub account (not credentials).
    create_account(&db, user.id.clone(), "github".to_string(), "gh_789".to_string(), None)
        .await
        .expect("create github account failed");

    // find_credentials_account_by_user should NOT find the GitHub account.
    let found = find_credentials_account_by_user(&db, &user.id).await.expect("query failed");

    assert!(found.is_none(), "should not return oauth account when looking for credentials");
}

#[tokio::test]
async fn test_find_credentials_account_not_found() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "no-creds@example.com", false).await;

    let found = find_credentials_account_by_user(&db, &user.id).await.expect("query failed");

    assert!(found.is_none());
}

#[tokio::test]
async fn test_delete_account() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "del-acct@example.com", false).await;

    let account =
        create_account(&db, user.id, "credentials".to_string(), "acct_del".to_string(), None)
            .await
            .expect("create account failed");

    let result = delete_account(&db, &account.id).await.expect("delete account failed");
    assert_eq!(result.rows_affected, 1);

    let found = find_account_by_id(&db, &account.id).await.expect("query failed");
    assert!(found.is_none());
}

#[tokio::test]
async fn test_account_cascade_with_user() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "cascade-acct@example.com", false).await;

    let account = create_account(
        &db,
        user.id.clone(),
        "credentials".to_string(),
        "acct_casc".to_string(),
        Some("pw".to_string()),
    )
    .await
    .expect("create account failed");

    delete_user(&db, &user.id).await.expect("delete user failed");

    let found = find_account_by_id(&db, &account.id).await.expect("query failed");
    assert!(found.is_none(), "account should be cascade-deleted when user is deleted");
}

// ---------------------------------------------------------------------------
// Cross-Entity Integration Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_full_user_lifecycle() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    // 1. Create user.
    let user = create_test_user(&db, "lifecycle@example.com", false).await;

    // 2. Create credentials account.
    let account = create_account(
        &db,
        user.id.clone(),
        "credentials".to_string(),
        "lc_acct".to_string(),
        Some("hashed_pw".to_string()),
    )
    .await
    .expect("create account failed");

    // 3. Enable 2FA.
    let two_factor = create_two_factor(
        &db,
        user.id.clone(),
        "TOTP_SECRET".to_string(),
        "backup1,backup2".to_string(),
    )
    .await
    .expect("create 2fa failed");

    // 4. Create a session.
    let expires_at = Utc::now().naive_utc() + TimeDelta::hours(24);
    let session = create_session(&db, user.id.clone(), "lc_token".to_string(), expires_at)
        .await
        .expect("create session failed");

    // 5. Create an API key.
    let api_key = create_api_key(
        &db,
        "lc-key".to_string(),
        "lc_hash".to_string(),
        "lc_".to_string(),
        user.id.clone(),
    )
    .await
    .expect("create api key failed");

    // 6. Verify all entities exist.
    assert!(find_user_by_id(&db, &user.id).await.expect("q").is_some());
    assert!(find_account_by_id(&db, &account.id).await.expect("q").is_some());
    assert_eq!(
        find_two_factor_by_user(&db, &user.id).await.expect("q").map(|found| found.id),
        Some(two_factor.id)
    );
    assert_eq!(
        find_session_by_token(&db, "lc_token").await.expect("q").map(|found| found.id),
        Some(session.id)
    );
    assert_eq!(
        find_api_key_by_prefix(&db, "lc_").await.expect("q").map(|found| found.id),
        Some(api_key.id)
    );

    // 7. Delete user -- cascades should remove everything.
    delete_user(&db, &user.id).await.expect("delete user failed");

    assert!(find_user_by_id(&db, &user.id).await.expect("q").is_none());
    assert!(find_account_by_id(&db, &account.id).await.expect("q").is_none());
    assert!(find_two_factor_by_user(&db, &user.id).await.expect("q").is_none());
    assert!(find_session_by_token(&db, "lc_token").await.expect("q").is_none());
    assert!(find_api_key_by_prefix(&db, "lc_").await.expect("q").is_none());
}

#[tokio::test]
async fn test_multiple_accounts_per_user() {
    if skip_without_database().await {
        return;
    }
    let db = oxploy_test_support::db::create_test_db_auth().await;

    let user = create_test_user(&db, "multi@example.com", false).await;

    let creds = create_account(
        &db,
        user.id.clone(),
        "credentials".to_string(),
        "creds_id".to_string(),
        Some("pw".to_string()),
    )
    .await
    .expect("create credentials failed");

    let github =
        create_account(&db, user.id.clone(), "github".to_string(), "gh_id".to_string(), None)
            .await
            .expect("create github account failed");

    // Both should be findable by ID.
    assert!(find_account_by_id(&db, &creds.id).await.expect("q").is_some());
    assert!(find_account_by_id(&db, &github.id).await.expect("q").is_some());

    // find_credentials_account_by_user should return only the credentials one.
    let found = find_credentials_account_by_user(&db, &user.id)
        .await
        .expect("query failed")
        .expect("credentials not found");
    assert_eq!(found.id, creds.id);
    assert_eq!(found.provider_id, "credentials");
}
