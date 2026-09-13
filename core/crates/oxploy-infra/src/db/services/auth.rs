//! Auth-related CRUD services: `user`, `account`, `session`, `api_key`, `two_factor`.
//!
//! Password hashes are stored in the `account` table (not `user`), so
//! user creation and account creation are separate operations.

use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, DeleteResult, EntityTrait,
    QueryFilter, QueryOrder, Set,
};
use tracing::instrument;
use ulid::Ulid;

use crate::db::entities::{account, api_key, member, session, two_factor, user};

// ---------------------------------------------------------------------------
// User Service
// ---------------------------------------------------------------------------

/// Create a new user with default values.
///
/// Generates a ULID primary key, sets timestamps, and initializes
/// optional fields (`first_name`, `last_name`, `image`, etc.) to empty/defaults.
/// Password is stored separately in the `account` table -- use `create_account`
/// to associate credentials after creating the user.
///
/// # Errors
///
/// Returns a [`DbErr`] if the insert fails (e.g. unique constraint on `email`).
#[instrument(skip_all)]
pub async fn create_user(
    db: &DatabaseConnection,
    email: String,
    is_admin: bool,
) -> Result<user::Model, DbErr> {
    let now = Utc::now().naive_utc();
    let now_text = Utc::now().to_rfc3339();
    let role = if is_admin { "admin" } else { "user" };

    let new_user = user::ActiveModel {
        id: Set(Ulid::new().to_string()),
        email: Set(email),
        first_name: Set(String::new()),
        last_name: Set(String::new()),
        is_registered: Set(true),
        expiration_date: Set(String::new()),
        created_at_text: Set(now_text),
        created_at_ts: Set(now),
        two_factor_enabled: Set(None),
        email_verified: Set(false),
        image: Set(None),
        banned: Set(None),
        ban_reason: Set(None),
        ban_expires: Set(None),
        updated_at: Set(now),
        role: Set(role.to_owned()),
        enable_paid_features: Set(false),
        allow_impersonation: Set(false),
        enable_enterprise_features: Set(false),
        license_key: Set(None),
        is_valid_enterprise_license: Set(false),
        stripe_customer_id: Set(None),
        stripe_subscription_id: Set(None),
        servers_quantity: Set(1),
        send_invoice_notifications: Set(false),
        is_enterprise_cloud: Set(false),
        trusted_origins: Set(None),
        bookmarked_templates: Set(None),
        onboarding_completed_at: Set(None),
    };

    new_user.insert(db).await
}

/// Find a user by their primary key.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
#[instrument(skip_all)]
pub async fn find_user_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<user::Model>, DbErr> {
    user::Entity::find_by_id(id).one(db).await
}

/// Find a user by their email address.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
#[instrument(skip_all)]
pub async fn find_user_by_email(
    db: &DatabaseConnection,
    email: &str,
) -> Result<Option<user::Model>, DbErr> {
    user::Entity::find().filter(user::Column::Email.eq(email)).one(db).await
}

/// Count total users in the database.
#[instrument(skip_all)]
pub async fn count_users(db: &DatabaseConnection) -> Result<u64, DbErr> {
    use sea_orm::PaginatorTrait;
    user::Entity::find().into_json().count(db).await
}

/// Update an existing user.
///
/// The `updates` active model **must** have `id` set to the target user's ID.
/// All other `Set(...)` fields will be applied; `NotSet` fields are left unchanged.
///
/// # Errors
///
/// Returns a [`DbErr`] if the update fails or no matching row is found.
#[instrument(skip_all)]
pub async fn update_user(
    db: &DatabaseConnection,
    _id: &str,
    updates: user::ActiveModel,
) -> Result<user::Model, DbErr> {
    updates.update(db).await
}

/// List all users.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
#[instrument(skip_all)]
pub async fn find_all_users(db: &DatabaseConnection) -> Result<Vec<user::Model>, DbErr> {
    user::Entity::find().all(db).await
}

/// Delete a user by primary key.
///
/// # Errors
///
/// Returns a [`DbErr`] if the delete operation fails.
#[instrument(skip_all)]
pub async fn delete_user(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    user::Entity::delete_by_id(id).exec(db).await
}

// ---------------------------------------------------------------------------
// Session Service
// ---------------------------------------------------------------------------

/// Create a new session for a user.
///
/// Generates a ULID primary key and sets creation/update timestamps to `Utc::now()`.
///
/// # Errors
///
/// Returns a [`DbErr`] if the insert fails.
#[instrument(skip_all)]
pub async fn create_session(
    db: &DatabaseConnection,
    user_id: String,
    token: String,
    expires_at: chrono::NaiveDateTime,
) -> Result<session::Model, DbErr> {
    let now = Utc::now().naive_utc();

    let new_session = session::ActiveModel {
        id: Set(Ulid::new().to_string()),
        user_id: Set(user_id),
        token: Set(token),
        expires_at: Set(expires_at),
        created_at: Set(now),
        updated_at: Set(now),
        ip_address: Set(None),
        user_agent: Set(None),
        impersonated_by: Set(None),
        active_organization_id: Set(None),
        is_revoked: Set(false),
        last_active_at: Set(Some(now)),
    };

    new_session.insert(db).await
}

/// Find a session by its token.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
#[instrument(skip_all)]
pub async fn find_session_by_token(
    db: &DatabaseConnection,
    token: &str,
) -> Result<Option<session::Model>, DbErr> {
    session::Entity::find().filter(session::Column::Token.eq(token)).one(db).await
}

/// Delete a session by primary key.
///
/// # Errors
///
/// Returns a [`DbErr`] if the delete operation fails.
#[instrument(skip_all)]
pub async fn delete_session(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    session::Entity::delete_by_id(id).exec(db).await
}

/// Mark a session as revoked.
///
/// # Errors
///
/// Returns a [`DbErr`] if the update fails.
#[instrument(skip_all)]
pub async fn revoke_session(db: &DatabaseConnection, id: &str) -> Result<(), DbErr> {
    session::Entity::update_many()
        .col_expr(session::Column::IsRevoked, sea_orm::sea_query::Expr::value(true))
        .col_expr(
            session::Column::UpdatedAt,
            sea_orm::sea_query::Expr::value(Utc::now().naive_utc()),
        )
        .filter(session::Column::Id.eq(id))
        .exec(db)
        .await?;
    Ok(())
}

/// Touch `last_active_at` and `updated_at` for a session (rolling refresh).
///
/// # Errors
///
/// Returns a [`DbErr`] if the update fails.
#[instrument(skip_all)]
pub async fn touch_session_last_active(db: &DatabaseConnection, id: &str) -> Result<(), DbErr> {
    let now = Utc::now().naive_utc();
    session::Entity::update_many()
        .col_expr(session::Column::LastActiveAt, sea_orm::sea_query::Expr::value(Some(now)))
        .col_expr(session::Column::UpdatedAt, sea_orm::sea_query::Expr::value(now))
        .filter(session::Column::Id.eq(id))
        .exec(db)
        .await?;
    Ok(())
}

/// Delete all sessions for a given user (e.g. on logout-all or password change).
///
/// # Errors
///
/// Returns a [`DbErr`] if the delete operation fails.
#[instrument(skip_all)]
pub async fn delete_sessions_for_user(
    db: &DatabaseConnection,
    user_id: &str,
) -> Result<DeleteResult, DbErr> {
    session::Entity::delete_many().filter(session::Column::UserId.eq(user_id)).exec(db).await
}

/// Delete all sessions that have expired.
///
/// # Errors
///
/// Returns a [`DbErr`] if the delete operation fails.
#[instrument(skip_all)]
pub async fn cleanup_expired_sessions(db: &DatabaseConnection) -> Result<DeleteResult, DbErr> {
    let now = Utc::now().naive_utc();
    session::Entity::delete_many().filter(session::Column::ExpiresAt.lt(now)).exec(db).await
}

// ---------------------------------------------------------------------------
// API Key Service
// ---------------------------------------------------------------------------

/// Create a new API key.
///
/// Generates a ULID primary key and sets creation/update timestamps.
///
/// # Errors
///
/// Returns a [`DbErr`] if the insert fails.
#[instrument(skip_all)]
pub async fn create_api_key(
    db: &DatabaseConnection,
    name: String,
    key_hash: String,
    prefix: String,
    reference_id: String,
) -> Result<api_key::Model, DbErr> {
    let now = Utc::now().naive_utc();

    let new_key = api_key::ActiveModel {
        id: Set(Ulid::new().to_string()),
        name: Set(Some(name)),
        key: Set(key_hash),
        start: Set(Some(prefix.clone())),
        prefix: Set(Some(prefix)),
        reference_id: Set(reference_id),
        config_id: Set("default".to_owned()),
        refill_interval: Set(None),
        refill_amount: Set(None),
        last_refill_at: Set(None),
        enabled: Set(Some(true)),
        rate_limit_enabled: Set(None),
        rate_limit_time_window: Set(None),
        rate_limit_max: Set(None),
        request_count: Set(None),
        remaining: Set(None),
        last_request: Set(None),
        expires_at: Set(None),
        created_at: Set(now),
        updated_at: Set(now),
        permissions: Set(None),
        metadata: Set(None),
    };

    new_key.insert(db).await
}

/// Find an API key by its prefix.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
#[instrument(skip_all)]
pub async fn find_api_key_by_prefix(
    db: &DatabaseConnection,
    prefix: &str,
) -> Result<Option<api_key::Model>, DbErr> {
    api_key::Entity::find().filter(api_key::Column::Prefix.eq(prefix)).one(db).await
}

/// Delete an API key by primary key.
///
/// # Errors
///
/// Returns a [`DbErr`] if the delete operation fails.
#[instrument(skip_all)]
pub async fn delete_api_key(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    api_key::Entity::delete_by_id(id).exec(db).await
}

// ---------------------------------------------------------------------------
// Two-Factor Service
// ---------------------------------------------------------------------------

/// Create a new two-factor authentication record for a user.
///
/// Generates a ULID primary key. Only one 2FA record per user should exist
/// at any time; callers should check `find_two_factor_by_user` first.
///
/// # Errors
///
/// Returns a [`DbErr`] if the insert fails.
#[instrument(skip_all)]
pub async fn create_two_factor(
    db: &DatabaseConnection,
    user_id: String,
    secret: String,
    backup_codes: String,
) -> Result<two_factor::Model, DbErr> {
    let new_record = two_factor::ActiveModel {
        id: Set(Ulid::new().to_string()),
        user_id: Set(user_id),
        secret: Set(secret),
        backup_codes: Set(backup_codes),
        verified: Set(false),
        failed_verification_count: Set(0),
        locked_until: Set(None),
    };

    new_record.insert(db).await
}

/// Find the two-factor record for a user.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
#[instrument(skip_all)]
pub async fn find_two_factor_by_user(
    db: &DatabaseConnection,
    user_id: &str,
) -> Result<Option<two_factor::Model>, DbErr> {
    two_factor::Entity::find()
        .filter(two_factor::Column::UserId.eq(user_id))
        // Deterministic newest-first selection (J-1): ULIDs are time-ordered,
        // so the latest generation wins even if a legacy row survived the
        // unique-constraint migration window.
        .order_by_desc(two_factor::Column::Id)
        .one(db)
        .await
}

/// Delete the two-factor record for a user (J-1).
///
/// Called on 2FA disable and before re-enrollment so the previous
/// generation's TOTP secret and recovery codes die with the rotation
/// instead of remaining redeemable.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
#[instrument(skip_all)]
pub async fn delete_two_factor_by_user(
    db: &DatabaseConnection,
    user_id: &str,
) -> Result<u64, DbErr> {
    let result = two_factor::Entity::delete_many()
        .filter(two_factor::Column::UserId.eq(user_id))
        .exec(db)
        .await?;
    Ok(result.rows_affected)
}

// ---------------------------------------------------------------------------
// Account Service
// ---------------------------------------------------------------------------

/// Create a new account (stores credentials for a user).
///
/// The `provider_id` should be `"credentials"` for email/password auth,
/// or the OAuth provider name for social login.
/// The `password` field should be an argon2id hash when `provider_id` is `"credentials"`.
///
/// # Errors
///
/// Returns a [`DbErr`] if the insert fails.
#[instrument(skip_all)]
pub async fn create_account(
    db: &DatabaseConnection,
    user_id: String,
    provider_id: String,
    account_id: String,
    password: Option<String>,
) -> Result<account::Model, DbErr> {
    let now = Utc::now().naive_utc();

    let new_account = account::ActiveModel {
        id: Set(Ulid::new().to_string()),
        account_id: Set(account_id),
        provider_id: Set(provider_id),
        user_id: Set(user_id),
        access_token: Set(None),
        refresh_token: Set(None),
        id_token: Set(None),
        access_token_expires_at: Set(None),
        refresh_token_expires_at: Set(None),
        scope: Set(None),
        password: Set(password),
        is2fa_enabled: Set(false),
        created_at: Set(now),
        updated_at: Set(now),
        reset_password_token: Set(None),
        reset_password_expires_at: Set(None),
        confirmation_token: Set(None),
        confirmation_expires_at: Set(None),
    };

    new_account.insert(db).await
}

/// Find an account by its primary key.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
#[instrument(skip_all)]
pub async fn find_account_by_id(
    db: &DatabaseConnection,
    id: &str,
) -> Result<Option<account::Model>, DbErr> {
    account::Entity::find_by_id(id).one(db).await
}

/// Find the credentials account for a user (`provider_id` = `"credentials"`).
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
#[instrument(skip_all)]
pub async fn find_credentials_account_by_user(
    db: &DatabaseConnection,
    user_id: &str,
) -> Result<Option<account::Model>, DbErr> {
    account::Entity::find()
        .filter(account::Column::UserId.eq(user_id))
        .filter(account::Column::ProviderId.eq("credentials"))
        .one(db)
        .await
}

/// Delete an account by primary key.
///
/// # Errors
///
/// Returns a [`DbErr`] if the delete operation fails.
#[instrument(skip_all)]
pub async fn delete_account(db: &DatabaseConnection, id: &str) -> Result<DeleteResult, DbErr> {
    account::Entity::delete_by_id(id).exec(db).await
}

/// Update a credentials account.
///
/// # Errors
///
/// Returns a [`DbErr`] if the update operation fails.
#[instrument(skip_all)]
pub async fn update_credentials_account(
    db: &DatabaseConnection,
    active: account::ActiveModel,
) -> Result<account::Model, DbErr> {
    active.update(db).await
}

/// Find all accounts that have a reset password token set.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
#[instrument(skip_all)]
pub async fn find_accounts_with_reset_token(
    db: &DatabaseConnection,
) -> Result<Vec<account::Model>, DbErr> {
    account::Entity::find()
        .filter(account::Column::ResetPasswordToken.is_not_null())
        .filter(account::Column::ResetPasswordToken.ne(""))
        .all(db)
        .await
}

/// Find all accounts that have a confirmation token set.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
#[instrument(skip_all)]
pub async fn find_accounts_with_confirmation_token(
    db: &DatabaseConnection,
) -> Result<Vec<account::Model>, DbErr> {
    account::Entity::find()
        .filter(account::Column::ConfirmationToken.is_not_null())
        .filter(account::Column::ConfirmationToken.ne(""))
        .all(db)
        .await
}

/// Update backup codes for a two-factor record.
///
/// # Errors
///
/// Returns a [`DbErr`] if the update fails.
#[instrument(skip_all)]
pub async fn update_two_factor_backup_codes(
    db: &DatabaseConnection,
    id: &str,
    backup_codes: String,
) -> Result<two_factor::Model, DbErr> {
    let existing = two_factor::Entity::find_by_id(id).one(db).await?;
    let model = existing.ok_or(DbErr::RecordNotFound(id.to_string()))?;
    let mut active: two_factor::ActiveModel = model.into();
    active.backup_codes = Set(backup_codes);
    active.update(db).await
}

/// Atomically replace the stored backup-code blob, but only if it is still
/// the previously-read `expected` value (optimistic concurrency).
///
/// Returns `Ok(true)` when this caller won the update (rows_affected == 1)
/// and `Ok(false)` when another concurrent redemption changed the blob first
/// — exactly one concurrent winner per read.
///
/// # Errors
///
/// Returns a [`DbErr`] if the conditional update fails.
#[instrument(skip_all)]
pub async fn replace_backup_codes_if_unchanged(
    db: &DatabaseConnection,
    id: &str,
    expected: &str,
    replacement: &str,
) -> Result<bool, DbErr> {
    let result = two_factor::Entity::update_many()
        .col_expr(two_factor::Column::BackupCodes, sea_orm::sea_query::Expr::value(replacement))
        .filter(two_factor::Column::Id.eq(id))
        .filter(two_factor::Column::BackupCodes.eq(expected))
        .exec(db)
        .await?;
    Ok(result.rows_affected == 1)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(all(test, feature = "test-sqlite"))]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};

    /// Helper: create an in-memory SQLite database with auth schema.
    async fn setup_db() -> DatabaseConnection {
        sea_orm::Database::connect("sqlite::memory:").await.expect("failed to connect to test DB")
    }

    /// Execute a raw SQL statement against the database.
    async fn exec_sql(db: &DatabaseConnection, sql: &str) {
        use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
        db.execute(Statement::from_string::<&str>(DatabaseBackend::Sqlite, sql))
            .await
            .expect("failed to execute SQL");
    }

    /// Create all auth tables.
    async fn create_auth_tables(db: &DatabaseConnection) {
        exec_sql(db, "PRAGMA foreign_keys = ON").await;
        exec_sql(
            db,
            r#"
            CREATE TABLE IF NOT EXISTS "user" (
                "id"          TEXT PRIMARY KEY,
                "firstName"   TEXT NOT NULL DEFAULT '',
                "lastName"    TEXT NOT NULL DEFAULT '',
                "isRegistered" INTEGER NOT NULL DEFAULT 0,
                "expirationDate" TEXT NOT NULL DEFAULT '',
                "createdAt"   TEXT NOT NULL,
                "created_at"  TEXT NOT NULL,
                "two_factor_enabled" INTEGER,
                "email"       TEXT NOT NULL UNIQUE,
                "email_verified" INTEGER NOT NULL DEFAULT 0,
                "image"       TEXT,
                "banned"      INTEGER,
                "ban_reason"  TEXT,
                "ban_expires" TEXT,
                "updated_at"  TEXT NOT NULL,
                "role"        TEXT NOT NULL DEFAULT 'user',
                "enablePaidFeatures" INTEGER NOT NULL DEFAULT 0,
                "allowImpersonation" INTEGER NOT NULL DEFAULT 0,
                "enableEnterpriseFeatures" INTEGER NOT NULL DEFAULT 0,
                "licenseKey"  TEXT,
                "isValidEnterpriseLicense" INTEGER NOT NULL DEFAULT 0,
                "stripeCustomerId" TEXT,
                "stripeSubscriptionId" TEXT,
                "serversQuantity" INTEGER NOT NULL DEFAULT 0,
                "sendInvoiceNotifications" INTEGER NOT NULL DEFAULT 0,
                "isEnterpriseCloud" INTEGER NOT NULL DEFAULT 0,
                "trustedOrigins" TEXT,
                "bookmarkedTemplates" TEXT,
                "onboardingCompletedAt" TIMESTAMP
            )
            "#,
        )
        .await;
        exec_sql(
            db,
            r#"
            CREATE TABLE IF NOT EXISTS "session" (
                "id"          TEXT PRIMARY KEY,
                "expires_at"  TEXT NOT NULL,
                "token"       TEXT NOT NULL UNIQUE,
                "created_at"  TEXT NOT NULL,
                "updated_at"  TEXT NOT NULL,
                "ip_address"  TEXT,
                "user_agent"  TEXT,
                "user_id"     TEXT NOT NULL REFERENCES "user"("id") ON DELETE CASCADE,
                "impersonated_by" TEXT,
                "active_organization_id" TEXT,
                "is_revoked" INTEGER NOT NULL DEFAULT 0,
                "last_active_at" TEXT
            )
            "#,
        )
        .await;
        exec_sql(
            db,
            r#"
            CREATE TABLE IF NOT EXISTS "apikey" (
                "id"          TEXT PRIMARY KEY,
                "name"        TEXT,
                "start"       TEXT,
                "prefix"      TEXT,
                "key"         TEXT NOT NULL,
                "config_id"   TEXT NOT NULL DEFAULT 'default',
                "reference_id" TEXT NOT NULL REFERENCES "user"("id") ON DELETE CASCADE,
                "refill_interval" INTEGER,
                "refill_amount" INTEGER,
                "last_refill_at" TEXT,
                "enabled"     INTEGER,
                "rate_limit_enabled" INTEGER,
                "rate_limit_time_window" INTEGER,
                "rate_limit_max" INTEGER,
                "request_count" INTEGER,
                "remaining"   INTEGER,
                "last_request" TEXT,
                "expires_at"  TEXT,
                "created_at"  TEXT NOT NULL,
                "updated_at"  TEXT NOT NULL,
                "permissions" TEXT,
                "metadata"    TEXT
            )
            "#,
        )
        .await;
        exec_sql(
            db,
            r#"
            CREATE TABLE IF NOT EXISTS "two_factor" (
                "id"          TEXT PRIMARY KEY,
                "secret"      TEXT NOT NULL,
                "backup_codes" TEXT NOT NULL,
                "user_id"     TEXT NOT NULL REFERENCES "user"("id") ON DELETE CASCADE,
                "verified"    INTEGER NOT NULL DEFAULT 1,
                "failed_verification_count" INTEGER NOT NULL DEFAULT 0,
                "locked_until" TIMESTAMP
            )
            "#,
        )
        .await;
        // J-1: one 2FA generation per user (mirrors migration
        // m20250912_000001 on the live Postgres schema).
        exec_sql(
            db,
            r#"CREATE UNIQUE INDEX IF NOT EXISTS "two_factor_user_id_unique"
               ON "two_factor"("user_id")"#,
        )
        .await;
        exec_sql(
            db,
            r#"
            CREATE TABLE IF NOT EXISTS "account" (
                "id"          TEXT PRIMARY KEY,
                "account_id"  TEXT NOT NULL,
                "provider_id" TEXT NOT NULL,
                "user_id"     TEXT NOT NULL REFERENCES "user"("id") ON DELETE CASCADE,
                "access_token" TEXT,
                "refresh_token" TEXT,
                "id_token"    TEXT,
                "access_token_expires_at" TEXT,
                "refresh_token_expires_at" TEXT,
                "scope"       TEXT,
                "password"    TEXT,
                "is2FAEnabled" INTEGER NOT NULL DEFAULT 0,
                "created_at"  TEXT NOT NULL,
                "updated_at"  TEXT NOT NULL,
                "resetPasswordToken" TEXT,
                "resetPasswordExpiresAt" TEXT,
                "confirmationToken" TEXT,
                "confirmationExpiresAt" TEXT
            )
            "#,
        )
        .await;
    }

    // ── user tests ────────────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_user_and_find_by_id() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "alice@example.com".into(), false)
            .await
            .expect("failed to create user");

        assert!(!user.id.is_empty());
        assert_eq!(user.email, "alice@example.com");
        assert_eq!(user.role, "user");
        assert!(user.is_registered);
        assert!(!user.email_verified);
        assert!(!user.enable_paid_features);

        let found = find_user_by_id(&db, &user.id)
            .await
            .expect("failed to find user")
            .expect("user not found");

        assert_eq!(found.id, user.id);
        assert_eq!(found.email, user.email);
    }

    #[tokio::test]
    async fn test_create_admin_user() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "admin@example.com".into(), true)
            .await
            .expect("failed to create admin user");

        assert_eq!(user.role, "admin");
    }

    #[tokio::test]
    async fn test_find_user_by_email() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user =
            create_user(&db, "bob@example.com".into(), false).await.expect("failed to create user");

        let found = find_user_by_email(&db, "bob@example.com")
            .await
            .expect("failed to find user by email")
            .expect("user not found by email");

        assert_eq!(found.id, user.id);
        assert_eq!(found.email, "bob@example.com");
    }

    #[tokio::test]
    async fn test_find_user_by_email_not_found() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let found =
            find_user_by_email(&db, "nonexistent@example.com").await.expect("failed to query");

        assert!(found.is_none());
    }

    #[tokio::test]
    async fn test_find_all_users() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        create_user(&db, "user1@example.com".into(), false).await.expect("failed to create user 1");
        create_user(&db, "user2@example.com".into(), true).await.expect("failed to create user 2");

        let users = find_all_users(&db).await.expect("failed to list users");
        assert_eq!(users.len(), 2);
    }

    #[tokio::test]
    async fn test_delete_user() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "delete-me@example.com".into(), false)
            .await
            .expect("failed to create user");

        let result = delete_user(&db, &user.id).await.expect("failed to delete user");

        assert_eq!(result.rows_affected, 1);

        let found = find_user_by_id(&db, &user.id).await.expect("failed to query");
        assert!(found.is_none());
    }

    // ── session tests ─────────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_session_and_find_by_token() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        // Create a user first (session references user).
        let user = create_user(&db, "session-user@example.com".into(), false)
            .await
            .expect("failed to create user");

        let expires_at = Utc::now() + Duration::days(7);
        let session = create_session(
            &db,
            user.id.clone(),
            "test-token-abc123".into(),
            expires_at.naive_utc(),
        )
        .await
        .expect("failed to create session");

        assert!(!session.id.is_empty());
        assert_eq!(session.token, "test-token-abc123");
        assert_eq!(session.user_id, user.id);

        let found = find_session_by_token(&db, "test-token-abc123")
            .await
            .expect("failed to find session")
            .expect("session not found");

        assert_eq!(found.id, session.id);
        assert_eq!(found.token, "test-token-abc123");
    }

    #[tokio::test]
    async fn test_find_session_by_token_not_found() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let found = find_session_by_token(&db, "no-such-token").await.expect("failed to query");
        assert!(found.is_none());
    }

    #[tokio::test]
    async fn test_delete_session() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "del-session@example.com".into(), false)
            .await
            .expect("failed to create user");

        let session = create_session(
            &db,
            user.id,
            "delete-this-token".into(),
            (Utc::now() + Duration::days(1)).naive_utc(),
        )
        .await
        .expect("failed to create session");

        let result = delete_session(&db, &session.id).await.expect("failed to delete session");

        assert_eq!(result.rows_affected, 1);
    }

    #[tokio::test]
    async fn test_revoke_session() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "revoke-user@example.com".into(), false)
            .await
            .expect("failed to create user");

        let session = create_session(
            &db,
            user.id,
            "revoke-token".into(),
            (Utc::now() + Duration::days(1)).naive_utc(),
        )
        .await
        .expect("failed to create session");

        assert!(!session.is_revoked);

        revoke_session(&db, &session.id).await.expect("failed to revoke session");

        let revoked = find_session_by_token(&db, "revoke-token")
            .await
            .expect("failed to find session")
            .expect("session not found");

        assert!(revoked.is_revoked);
    }

    #[tokio::test]
    async fn test_touch_session_last_active() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "touch-user@example.com".into(), false)
            .await
            .expect("failed to create user");

        let session = create_session(
            &db,
            user.id,
            "touch-token".into(),
            (Utc::now() + Duration::days(1)).naive_utc(),
        )
        .await
        .expect("failed to create session");

        let original_active = session.last_active_at;

        touch_session_last_active(&db, &session.id).await.expect("failed to touch session");

        let touched = find_session_by_token(&db, "touch-token")
            .await
            .expect("failed to find session")
            .expect("session not found");

        assert!(touched.last_active_at > original_active);
    }

    #[tokio::test]
    async fn test_delete_sessions_for_user() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "multi-session@example.com".into(), false)
            .await
            .expect("failed to create user");

        let expires = (Utc::now() + Duration::days(1)).naive_utc();
        create_session(&db, user.id.clone(), "token-1".into(), expires)
            .await
            .expect("failed to create session 1");
        create_session(&db, user.id.clone(), "token-2".into(), expires)
            .await
            .expect("failed to create session 2");
        create_session(&db, user.id.clone(), "token-3".into(), expires)
            .await
            .expect("failed to create session 3");

        let result = delete_sessions_for_user(&db, &user.id)
            .await
            .expect("failed to delete sessions for user");

        assert_eq!(result.rows_affected, 3);
    }

    #[tokio::test]
    async fn test_cleanup_expired_sessions() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "expire-user@example.com".into(), false)
            .await
            .expect("failed to create user");

        // Create an already-expired session.
        create_session(
            &db,
            user.id.clone(),
            "expired-token".into(),
            (Utc::now() - Duration::hours(1)).naive_utc(),
        )
        .await
        .expect("failed to create expired session");

        // Create a valid session that should survive cleanup.
        create_session(
            &db,
            user.id,
            "valid-token".into(),
            (Utc::now() + Duration::days(1)).naive_utc(),
        )
        .await
        .expect("failed to create valid session");

        let result = cleanup_expired_sessions(&db).await.expect("failed to cleanup");

        assert_eq!(result.rows_affected, 1);

        // Expired is gone.
        assert!(find_session_by_token(&db, "expired-token").await.expect("query failed").is_none());

        // Valid still exists.
        assert!(find_session_by_token(&db, "valid-token").await.expect("query failed").is_some());
    }

    // ── api key tests ─────────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_api_key_and_find_by_prefix() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "apikey-user@example.com".into(), false)
            .await
            .expect("failed to create user");

        let key = create_api_key(
            &db,
            "my-key".into(),
            "hashed-key-value".into(),
            "oai_abc".into(),
            user.id.clone(),
        )
        .await
        .expect("failed to create api key");

        assert!(!key.id.is_empty());
        assert_eq!(key.name.as_deref(), Some("my-key"));
        assert_eq!(key.prefix.as_deref(), Some("oai_abc"));
        assert_eq!(key.reference_id, user.id);

        let found = find_api_key_by_prefix(&db, "oai_abc")
            .await
            .expect("failed to find api key")
            .expect("api key not found");

        assert_eq!(found.id, key.id);
        assert_eq!(found.prefix.as_deref(), Some("oai_abc"));
    }

    #[tokio::test]
    async fn test_find_api_key_by_prefix_not_found() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let found = find_api_key_by_prefix(&db, "no_such_prefix").await.expect("failed to query");
        assert!(found.is_none());
    }

    #[tokio::test]
    async fn test_delete_api_key() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "del-key@example.com".into(), false)
            .await
            .expect("failed to create user");

        let key = create_api_key(&db, "temp-key".into(), "hash".into(), "tmp_".into(), user.id)
            .await
            .expect("failed to create key");

        let result = delete_api_key(&db, &key.id).await.expect("failed to delete api key");
        assert_eq!(result.rows_affected, 1);
    }

    // ── two-factor tests ──────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_two_factor_and_find_by_user() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "2fa-user@example.com".into(), false)
            .await
            .expect("failed to create user");

        let record = create_two_factor(
            &db,
            user.id.clone(),
            "JBSWY3DPEHPK3PXP".into(),
            "code1,code2,code3".into(),
        )
        .await
        .expect("failed to create 2fa record");

        assert!(!record.id.is_empty());
        assert_eq!(record.secret, "JBSWY3DPEHPK3PXP");
        assert_eq!(record.user_id, user.id);

        let found = find_two_factor_by_user(&db, &user.id)
            .await
            .expect("failed to find 2fa")
            .expect("2fa not found");

        assert_eq!(found.id, record.id);
        assert_eq!(found.secret, "JBSWY3DPEHPK3PXP");
    }

    /// Concurrent recovery-code redemptions: only the caller that read the
    /// current blob wins the conditional update; the loser sees `false`.
    #[tokio::test]
    async fn replace_backup_codes_if_unchanged_allows_exactly_one_winner() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "2fa-race@example.com".into(), false)
            .await
            .expect("failed to create user");
        let record =
            create_two_factor(&db, user.id.clone(), "SECRET".into(), "[\"h1\",\"h2\"]".into())
                .await
                .expect("failed to create 2fa record");

        // First redemption (read blob "[\"h1\",\"h2\"]") wins.
        let first =
            replace_backup_codes_if_unchanged(&db, &record.id, "[\"h1\",\"h2\"]", "[\"h2\"]")
                .await
                .expect("conditional update failed");
        assert!(first, "first redemption must win");

        // Second concurrent redemption from the same stale read loses.
        let second =
            replace_backup_codes_if_unchanged(&db, &record.id, "[\"h1\",\"h2\"]", "[\"h1\"]")
                .await
                .expect("conditional update failed");
        assert!(!second, "stale redemption must lose the race");

        // Stored blob is the winner's write.
        let stored = find_two_factor_by_user(&db, &user.id)
            .await
            .expect("failed to find 2fa")
            .expect("2fa not found");
        assert_eq!(stored.backup_codes, "[\"h2\"]");
    }

    #[tokio::test]
    async fn test_find_two_factor_by_user_not_found() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let found =
            find_two_factor_by_user(&db, "nonexistent-user").await.expect("failed to query");
        assert!(found.is_none());
    }

    /// J-1 regression: a second generation for the same user cannot be
    /// inserted while the first still exists — the unique(user_id) index
    /// rejects it instead of silently keeping both redeemable.
    #[tokio::test]
    async fn second_two_factor_generation_is_rejected_until_first_deleted() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "2fa-dup@example.com".into(), false)
            .await
            .expect("failed to create user");
        create_two_factor(&db, user.id.clone(), "GEN1".into(), "[\"a\"]".into())
            .await
            .expect("first generation insert failed");

        let dup = create_two_factor(&db, user.id.clone(), "GEN2".into(), "[\"b\"]".into()).await;
        assert!(dup.is_err(), "duplicate generation must violate unique(user_id)");

        // Rotation flow: delete-then-insert keeps exactly one live generation.
        let deleted =
            delete_two_factor_by_user(&db, &user.id).await.expect("failed to delete generation");
        assert_eq!(deleted, 1);

        create_two_factor(&db, user.id.clone(), "GEN2".into(), "[\"b\"]".into())
            .await
            .expect("insert after delete failed");

        let live = find_two_factor_by_user(&db, &user.id)
            .await
            .expect("failed to find 2fa")
            .expect("2fa not found");
        assert_eq!(live.secret, "GEN2");
    }

    /// J-1 regression: after disable (delete) the user has no redeemable
    /// 2FA credentials at all.
    #[tokio::test]
    async fn delete_two_factor_by_user_removes_credentials() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "2fa-del@example.com".into(), false)
            .await
            .expect("failed to create user");
        create_two_factor(&db, user.id.clone(), "SECRET".into(), "[\"c\"]".into())
            .await
            .expect("failed to create 2fa record");

        let deleted =
            delete_two_factor_by_user(&db, &user.id).await.expect("failed to delete 2fa record");
        assert_eq!(deleted, 1);

        let found =
            find_two_factor_by_user(&db, &user.id).await.expect("failed to query after delete");
        assert!(found.is_none(), "no generation may survive disable");

        // Idempotent for a user with no record.
        let again = delete_two_factor_by_user(&db, &user.id).await.expect("repeat delete failed");
        assert_eq!(again, 0);
    }

    // ── account tests ─────────────────────────────────────────────────

    #[tokio::test]
    async fn test_create_account_and_find_by_id() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "account-user@example.com".into(), false)
            .await
            .expect("failed to create user");

        let account = create_account(
            &db,
            user.id.clone(),
            "credentials".into(),
            "acct_123".into(),
            Some("argon2id$hash".into()),
        )
        .await
        .expect("failed to create account");

        assert!(!account.id.is_empty());
        assert_eq!(account.provider_id, "credentials");
        assert_eq!(account.user_id, user.id);
        assert_eq!(account.password.as_deref(), Some("argon2id$hash"));

        let found = find_account_by_id(&db, &account.id)
            .await
            .expect("failed to find account")
            .expect("account not found");

        assert_eq!(found.id, account.id);
    }

    #[tokio::test]
    async fn test_find_credentials_account_by_user() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "creds-user@example.com".into(), false)
            .await
            .expect("failed to create user");

        create_account(
            &db,
            user.id.clone(),
            "credentials".into(),
            "acct_456".into(),
            Some("hashed_pw".into()),
        )
        .await
        .expect("failed to create credentials account");

        let found = find_credentials_account_by_user(&db, &user.id)
            .await
            .expect("failed to find credentials account")
            .expect("credentials account not found");

        assert_eq!(found.provider_id, "credentials");
        assert_eq!(found.password.as_deref(), Some("hashed_pw"));
    }

    #[tokio::test]
    async fn test_delete_account() {
        let db = setup_db().await;
        create_auth_tables(&db).await;

        let user = create_user(&db, "del-account@example.com".into(), false)
            .await
            .expect("failed to create user");

        let account = create_account(&db, user.id, "credentials".into(), "acct_del".into(), None)
            .await
            .expect("failed to create account");

        let result = delete_account(&db, &account.id).await.expect("failed to delete account");
        assert_eq!(result.rows_affected, 1);
    }
}

// ---------------------------------------------------------------------------
// Organization membership helpers
// ---------------------------------------------------------------------------

/// Find the default organization ID for a user.
///
/// Looks up the `member` table for the user's default membership.
/// Falls back to `"default"` if no membership is found.
#[instrument(skip_all)]
pub async fn resolve_default_organization_id(db: &DatabaseConnection, user_id: &str) -> String {
    member::Entity::find()
        .filter(member::Column::UserId.eq(user_id))
        .filter(member::Column::IsDefault.eq(true))
        .one(db)
        .await
        .ok()
        .flatten()
        .map_or_else(|| "default".to_owned(), |m| m.organization_id)
}

/// Find any organization ID for a user (first membership found).
#[instrument(skip_all)]
pub async fn find_any_organization_id(db: &DatabaseConnection, user_id: &str) -> String {
    member::Entity::find()
        .filter(member::Column::UserId.eq(user_id))
        .one(db)
        .await
        .ok()
        .flatten()
        .map_or_else(|| "default".to_owned(), |m| m.organization_id)
}
