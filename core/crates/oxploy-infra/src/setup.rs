//! First-run setup of a panel (IAM-037).
//!
//! Whether a panel still has no administrator, how the first one is made, and
//! the setup token only its holder can make it with. A fresh panel makes the
//! token when it first starts and shows it once. Whoever holds it creates the
//! first administrator, and the token is spent with it, so nobody who reaches
//! a new panel first can claim it.

use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr,
    EntityTrait, PaginatorTrait, QueryFilter, Set, Statement, TransactionTrait,
};
use tracing::instrument;

use crate::db::entities::{member, setup_token, user};
use crate::db::services::{auth, core};

/// The one row of `setup_token`.
const SINGLETON: &str = "default";

/// The lock that lets one first administrator be made at a time.
const FIRST_RUN_LOCK: i64 = 0x4f58_504c_4f59_0001;

/// The name of the organization the first administrator owns when none is given.
pub const DEFAULT_ORGANIZATION_NAME: &str = "Default Organization";

/// Errors produced by setup operations.
#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    /// Database error during setup.
    #[error("Database error during setup: {0}")]
    Db(#[from] DbErr),
    /// Setup precondition violated (an administrator already exists).
    #[error("Setup precondition violated: {0}")]
    Precondition(String),
    /// The setup token presented does not match the one the panel made.
    #[error("The setup token does not match the one this panel showed once")]
    InvalidSetupToken,
    /// A token could not be generated.
    #[error("Token generation error: {0}")]
    Token(#[from] oxploy_auth::AuthError),
}

/// Whether a panel is still on its first run: no user is an administrator and
/// no organization has an owner yet.
///
/// # Errors
///
/// Returns [`SetupError::Db`] if the database query fails.
#[instrument(skip(db))]
pub async fn is_first_run(db: &impl ConnectionTrait) -> Result<bool, SetupError> {
    let admins = user::Entity::find().filter(user::Column::Role.eq("admin")).count(db).await?;
    if admins > 0 {
        return Ok(false);
    }
    let owners = member::Entity::find().filter(member::Column::Role.eq("owner")).count(db).await?;
    Ok(owners == 0)
}

/// Result of a successful admin bootstrap.
#[derive(Debug, Clone)]
pub struct AdminBootstrapResult {
    /// The newly created user's ID.
    pub user_id: String,
    /// The newly created user's email.
    pub email: String,
    /// The default organization's ID.
    pub organization_id: String,
}

/// Create the first administrator, in one transaction.
///
/// The user, its credentials, and an organization it owns with its `everyone`
/// group are made together. Refuses when an administrator exists. `setup_token` is the token the panel
/// showed once: when given, it must match the stored one and is spent here,
/// in the same transaction, so a second request with the same token fails.
/// A caller that already reached the database passes `None`.
///
/// # Errors
///
/// Returns [`SetupError::Precondition`] if an administrator already exists,
/// [`SetupError::InvalidSetupToken`] if the token does not match, and
/// [`SetupError::Db`] on a database failure.
#[instrument(skip(db, password_hash, setup_token), fields(email = %email))]
pub async fn create_admin_user(
    db: &DatabaseConnection,
    email: String,
    password_hash: String,
    org_name: &str,
    setup_token: Option<&str>,
) -> Result<AdminBootstrapResult, SetupError> {
    let txn = db.begin().await?;
    txn.execute(Statement::from_string(
        DatabaseBackend::Postgres,
        format!("SELECT pg_advisory_xact_lock({FIRST_RUN_LOCK})"),
    ))
    .await?;

    if !is_first_run(&txn).await? {
        return Err(SetupError::Precondition(
            "an administrator already exists: the first-run setup makes one and refuses a second"
                .to_owned(),
        ));
    }
    if let Some(raw) = setup_token
        && consume_setup_token(&txn, raw).await? == 0
    {
        return Err(SetupError::InvalidSetupToken);
    }

    let created = auth::create_user(&txn, email.clone(), true).await?;
    auth::create_account(
        &txn,
        created.id.clone(),
        "credentials".to_owned(),
        email.clone(),
        Some(password_hash),
    )
    .await?;
    let org_name = org_name.trim();
    let organization = core::create_organization_in_txn(
        &txn,
        if org_name.is_empty() {
            DEFAULT_ORGANIZATION_NAME.to_owned()
        } else {
            org_name.to_owned()
        },
        created.id.clone(),
    )
    .await?;

    txn.commit().await?;
    Ok(AdminBootstrapResult { user_id: created.id, email, organization_id: organization.id })
}

/// Spend the setup token `raw`: the row is deleted only when it matches.
/// Returns how many rows were deleted, so `0` means the token is wrong, spent
/// or was never made.
async fn consume_setup_token(db: &impl ConnectionTrait, raw: &str) -> Result<u64, DbErr> {
    if !oxploy_auth::setup_token::is_setup_token_shaped(raw) {
        return Ok(0);
    }
    let result = db
        .execute(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            r#"DELETE FROM "setup_token" WHERE "token_hash" = $1"#,
            [oxploy_auth::setup_token::hash_setup_token(raw).into()],
        ))
        .await?;
    Ok(result.rows_affected())
}

/// Make the setup token of a panel that has none, and return it.
///
/// This is the only time the token exists in clear. Returns `None` when a
/// token already exists, or another process made one first, since that one
/// shows it; and when an administrator exists, whose panel needs none.///
/// # Errors
///
/// Returns [`SetupError::Db`] on a database failure and
/// [`SetupError::Token`] if the token cannot be generated.
#[instrument(skip(db))]
pub async fn issue_setup_token(db: &DatabaseConnection) -> Result<Option<String>, SetupError> {
    if !is_first_run(db).await? {
        clear_setup_token(db).await?;
        return Ok(None);
    }
    if setup_token::Entity::find_by_id(SINGLETON).one(db).await?.is_some() {
        return Ok(None);
    }
    let raw = oxploy_auth::setup_token::generate_setup_token()?;
    let made = setup_token::ActiveModel {
        id: Set(SINGLETON.to_owned()),
        token_hash: Set(oxploy_auth::setup_token::hash_setup_token(&raw)),
        created_at: Set(chrono::Utc::now().naive_utc()),
    }
    .insert(db)
    .await;
    match made {
        Ok(_) => Ok(Some(raw)),
        Err(error) => {
            if setup_token::Entity::find_by_id(SINGLETON).one(db).await?.is_some() {
                Ok(None)
            } else {
                Err(error.into())
            }
        }
    }
}

/// Replace the setup token and return the new one.
///
/// The new token is shown this once. Refuses once an administrator exists,
/// because the token is for the first one.///
/// # Errors
///
/// Returns [`SetupError::Precondition`] if an administrator exists,
/// [`SetupError::Db`] on a database failure and [`SetupError::Token`] if the
/// token cannot be generated.
#[instrument(skip(db))]
pub async fn rotate_setup_token(db: &DatabaseConnection) -> Result<String, SetupError> {
    if !is_first_run(db).await? {
        clear_setup_token(db).await?;
        return Err(SetupError::Precondition(
            "this panel already has an administrator: the setup token is only for the first one"
                .to_owned(),
        ));
    }
    let raw = oxploy_auth::setup_token::generate_setup_token()?;
    let hash = oxploy_auth::setup_token::hash_setup_token(&raw);
    let now = chrono::Utc::now().naive_utc();
    let existing = setup_token::Entity::find_by_id(SINGLETON).one(db).await?;
    let active = setup_token::ActiveModel {
        id: Set(SINGLETON.to_owned()),
        token_hash: Set(hash),
        created_at: Set(now),
    };
    if existing.is_some() {
        active.update(db).await?;
    } else {
        active.insert(db).await?;
    }
    Ok(raw)
}

/// Remove the setup token, if there is one.
///
/// # Errors
///
/// Returns [`SetupError::Db`] on a database failure.
#[instrument(skip(db))]
pub async fn clear_setup_token(db: &DatabaseConnection) -> Result<(), SetupError> {
    setup_token::Entity::delete_by_id(SINGLETON.to_owned()).exec(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxploy_test_support::skip_without_database;

    const PASSWORD: &str = "longpassword123";

    fn password_hash() -> String {
        oxploy_auth::hash_password(PASSWORD).expect("hash the password")
    }

    #[tokio::test]
    async fn test_is_first_run_returns_true_when_no_members() {
        if skip_without_database().await {
            return;
        }
        let db = oxploy_test_support::db::create_test_db().await;
        assert!(
            is_first_run(&db).await.expect("first run reads"),
            "a fresh panel is on its first run"
        );
    }

    #[tokio::test]
    async fn test_is_first_run_returns_false_when_owner_exists() {
        if skip_without_database().await {
            return;
        }
        let db = oxploy_test_support::db::create_test_db().await;
        let owner =
            auth::create_user(&db, "owner@example.com".to_owned(), false).await.expect("user");
        core::create_organization(&db, "Someone's".to_owned(), owner.id)
            .await
            .expect("organization");
        assert!(!is_first_run(&db).await.expect("first run reads"), "an owner ends the first run");
    }

    #[tokio::test]
    async fn test_create_admin_user_success() {
        if skip_without_database().await {
            return;
        }
        let db = oxploy_test_support::db::create_test_db().await;
        let result =
            create_admin_user(&db, "admin@example.com".to_owned(), password_hash(), "Acme", None)
                .await
                .expect("first admin");

        let admin = auth::find_user_by_id(&db, &result.user_id)
            .await
            .expect("user")
            .expect("the admin row");
        assert_eq!(admin.role, "admin");
        let organization = core::find_organization_by_id(&db, &result.organization_id)
            .await
            .expect("organization")
            .expect("the organization row");
        assert_eq!(organization.name, "Acme");
        assert_eq!(organization.owner_id, result.user_id);
        let account = auth::find_credentials_account_by_user(&db, &result.user_id)
            .await
            .expect("account")
            .expect("the credentials");
        let stored = account.password.expect("the password hash");
        assert!(oxploy_auth::verify_password(PASSWORD, &stored).unwrap_or(false));
        assert!(!is_first_run(&db).await.expect("first run reads"));
    }

    #[tokio::test]
    async fn test_create_admin_user_uses_default_org_name_when_empty() {
        if skip_without_database().await {
            return;
        }
        let db = oxploy_test_support::db::create_test_db().await;
        let result =
            create_admin_user(&db, "admin@example.com".to_owned(), password_hash(), "   ", None)
                .await
                .expect("first admin");
        let organization = core::find_organization_by_id(&db, &result.organization_id)
            .await
            .expect("organization")
            .expect("the organization row");
        assert_eq!(organization.name, DEFAULT_ORGANIZATION_NAME);
    }

    #[tokio::test]
    async fn test_create_admin_user_rejects_duplicate() {
        if skip_without_database().await {
            return;
        }
        let db = oxploy_test_support::db::create_test_db().await;
        create_admin_user(&db, "admin@example.com".to_owned(), password_hash(), "Acme", None)
            .await
            .expect("first admin");
        let second =
            create_admin_user(&db, "second@example.com".to_owned(), password_hash(), "Other", None)
                .await;
        assert!(matches!(second, Err(SetupError::Precondition(_))), "{second:?}");
        assert_eq!(auth::count_users(&db).await.expect("users"), 1);
    }
}
