//! Auth-related CRUD services: `user`, `account`, `session`, `api_key`, `two_factor`.
//!
//! Password hashes are stored in the `account` table (not `user`), so
//! user creation and account creation are separate operations.

use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, DeleteResult, EntityTrait,
    QueryFilter, Set,
};
use ulid::Ulid;

use crate::db::entities::{account, api_key, session, two_factor, user};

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
    };

    new_user.insert(db).await
}

/// Find a user by their primary key.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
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
pub async fn find_user_by_email(
    db: &DatabaseConnection,
    email: &str,
) -> Result<Option<user::Model>, DbErr> {
    user::Entity::find()
        .filter(user::Column::Email.eq(email))
        .one(db)
        .await
}

/// Update an existing user.
///
/// The `updates` active model **must** have `id` set to the target user's ID.
/// All other `Set(...)` fields will be applied; `NotSet` fields are left unchanged.
///
/// # Errors
///
/// Returns a [`DbErr`] if the update fails or no matching row is found.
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
pub async fn find_all_users(
    db: &DatabaseConnection,
) -> Result<Vec<user::Model>, DbErr> {
    user::Entity::find().all(db).await
}

/// Delete a user by primary key.
///
/// # Errors
///
/// Returns a [`DbErr`] if the delete operation fails.
pub async fn delete_user(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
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
    };

    new_session.insert(db).await
}

/// Find a session by its token.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
pub async fn find_session_by_token(
    db: &DatabaseConnection,
    token: &str,
) -> Result<Option<session::Model>, DbErr> {
    session::Entity::find()
        .filter(session::Column::Token.eq(token))
        .one(db)
        .await
}

/// Delete a session by primary key.
///
/// # Errors
///
/// Returns a [`DbErr`] if the delete operation fails.
pub async fn delete_session(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
    session::Entity::delete_by_id(id).exec(db).await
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
pub async fn find_api_key_by_prefix(
    db: &DatabaseConnection,
    prefix: &str,
) -> Result<Option<api_key::Model>, DbErr> {
    api_key::Entity::find()
        .filter(api_key::Column::Prefix.eq(prefix))
        .one(db)
        .await
}

/// Delete an API key by primary key.
///
/// # Errors
///
/// Returns a [`DbErr`] if the delete operation fails.
pub async fn delete_api_key(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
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
    };

    new_record.insert(db).await
}

/// Find the two-factor record for a user.
///
/// # Errors
///
/// Returns a [`DbErr`] if the database query fails.
pub async fn find_two_factor_by_user(
    db: &DatabaseConnection,
    user_id: &str,
) -> Result<Option<two_factor::Model>, DbErr> {
    two_factor::Entity::find()
        .filter(two_factor::Column::UserId.eq(user_id))
        .one(db)
        .await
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
pub async fn delete_account(
    db: &DatabaseConnection,
    id: &str,
) -> Result<DeleteResult, DbErr> {
    account::Entity::delete_by_id(id).exec(db).await
}
