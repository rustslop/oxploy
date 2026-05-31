//! Platform setup and initialization helpers.
//!
//! Handles first-run bootstrap: directory layout, admin user creation,
//! default organization, and Traefik config bootstrap.
//!
//! Maps to:
//! - `dokploy/apps/dokploy/setup.ts` — top-level setup orchestration
//! - `dokploy/packages/server/src/setup/config-paths.ts` — directory creation
//! - `dokploy/packages/server/src/setup/setup.ts` — swarm/network init
//! - `dokploy/packages/server/src/services/admin.ts` — `isAdminPresent`
//! - `dokploy/packages/server/src/lib/auth.ts` — first-user-becomes-owner flow

use std::path::{Path, PathBuf};

use chrono::Utc;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait,
    PaginatorTrait, QueryFilter, Set, TransactionTrait,
};
use tracing::{info, instrument, warn};

use crate::db::entities::{account, member, organization, user};
use oxploy_domain::constants::{
    APPLICATIONS_PATH, CERTIFICATES_PATH, COMPOSE_PATH, LOGS_PATH, MAIN_TRAEFIK_PATH,
    MONITORING_PATH, PATCH_REPOS_PATH, REGISTRY_PATH, SCHEDULES_PATH, SSH_PATH,
    VOLUME_BACKUP_LOCK_PATH, VOLUME_BACKUPS_PATH,
};

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors produced by setup operations.
#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    /// Database error during setup.
    #[error("Database error during setup: {0}")]
    Db(#[from] DbErr),

    /// I/O error creating directories or files.
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    /// Setup precondition violated (e.g., admin already exists).
    #[error("Setup precondition violated: {0}")]
    Precondition(String),

    /// Password hashing error.
    #[error("Password hashing error: {0}")]
    Hashing(String),
}

// ---------------------------------------------------------------------------
// Directory setup
// ---------------------------------------------------------------------------

/// Sub-directories created under the base data path on first run.
///
/// Maps to: `dokploy/packages/server/src/setup/config-paths.ts`
const DATA_SUBDIRS: &[&str] = &[
    MAIN_TRAEFIK_PATH,
    APPLICATIONS_PATH,
    COMPOSE_PATH,
    SSH_PATH,
    CERTIFICATES_PATH,
    LOGS_PATH,
    MONITORING_PATH,
    REGISTRY_PATH,
    SCHEDULES_PATH,
    VOLUME_BACKUPS_PATH,
    VOLUME_BACKUP_LOCK_PATH,
    PATCH_REPOS_PATH,
];

/// Create all required data directories under `base_path`.
///
/// Idempotent: silently succeeds if directories already exist.
/// The SSH directory is created with mode `0o700` on Unix.
///
/// Maps to: `dokploy/packages/server/src/setup/config-paths.ts` — `setupDirectories()`
///
/// # Errors
///
/// Returns [`SetupError::Io`] if any directory cannot be created.
#[instrument(fields(base_path = %base_path.display()))]
pub async fn setup_directories(base_path: &Path) -> Result<(), SetupError> {
    info!("Creating data directories under {}", base_path.display());

    // Ensure the base directory itself exists.
    tokio::fs::create_dir_all(base_path).await?;

    for subdir in DATA_SUBDIRS {
        let dir = base_path.join(subdir);
        tokio::fs::create_dir_all(&dir).await?;
        info!(path = %dir.display(), "Created directory");
    }

    // Set restrictive permissions on the SSH directory.
    let ssh_path = base_path.join(SSH_PATH);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o700);
        tokio::fs::set_permissions(&ssh_path, perms).await?;
    }
    let _ = ssh_path;

    info!("Data directories created successfully");
    Ok(())
}

/// Synchronous version of [`setup_directories`] for use in non-async contexts.
#[instrument(fields(base_path = %base_path.display()))]
pub fn setup_directories_sync(base_path: &Path) -> Result<(), SetupError> {
    std::fs::create_dir_all(base_path)?;

    for subdir in DATA_SUBDIRS {
        let dir = base_path.join(subdir);
        std::fs::create_dir_all(&dir)?;
    }

    let ssh_path = base_path.join(SSH_PATH);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(&ssh_path, perms)?;
    }
    let _ = ssh_path;

    Ok(())
}

// ---------------------------------------------------------------------------
// First-run detection
// ---------------------------------------------------------------------------

/// Check whether an admin (owner) user has been created yet.
///
/// Returns `true` if at least one member with `role = "owner"` exists.
///
/// Maps to: `dokploy/packages/server/src/services/admin.ts` — `isAdminPresent()`
///
/// # Errors
///
/// Returns [`SetupError::Db`] if the database query fails.
#[instrument(skip(db))]
pub async fn is_first_run(db: &DatabaseConnection) -> Result<bool, SetupError> {
    let owner_count = member::Entity::find()
        .filter(member::Column::Role.eq("owner"))
        .count(db)
        .await?;

    Ok(owner_count == 0)
}

// ---------------------------------------------------------------------------
// Admin user creation
// ---------------------------------------------------------------------------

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

/// Create the initial admin user, default organization, and owner membership.
///
/// This should only be called during first-run setup (when `is_first_run()` returns `true`).
/// If an owner already exists, returns [`SetupError::Precondition`].
///
/// The operation is performed in a single database transaction to guarantee atomicity.
///
/// Maps to:
/// - `dokploy/packages/server/src/lib/auth.ts` — `databaseHooks.user.create.after`
///   (organization + member creation)
/// - `dokploy/packages/server/src/services/user.ts` —
///   `createOrganizationUserWithCredentials()`
///
/// # Arguments
///
/// * `db` — Database connection.
/// * `email` — Admin user email address.
/// * `password_hash` — Pre-hashed password (argon2id). The caller is responsible
///   for hashing; this function stores it as-is in the `account` table.
/// * `org_name` — Display name for the default organization.
///   Defaults to `"My Organization"` if empty.
///
/// # Errors
///
/// Returns [`SetupError::Precondition`] if an admin user already exists.
/// Returns [`SetupError::Db`] on any database failure.
#[instrument(skip(db, password_hash), fields(email = %email))]
pub async fn create_admin_user(
    db: &DatabaseConnection,
    email: String,
    password_hash: String,
    org_name: &str,
) -> Result<AdminBootstrapResult, SetupError> {
    // Guard: refuse if admin already exists.
    if !is_first_run(db).await? {
        return Err(SetupError::Precondition(
            "Admin user already exists. Cannot create a second admin via first-run setup."
                .to_owned(),
        ));
    }

    let org_display_name = if org_name.trim().is_empty() {
        "My Organization"
    } else {
        org_name.trim()
    };

    let now_ts = Utc::now().naive_utc();
    let now_text = Utc::now().to_rfc3339();
    let txn = db.begin().await?;

    // 1. Create the user inline (uses ConnectionTrait so it works within a transaction).
    let user_id = ulid::Ulid::new().to_string();
    let new_user = user::ActiveModel {
        id: Set(user_id.clone()),
        email: Set(email.clone()),
        first_name: Set(String::new()),
        last_name: Set(String::new()),
        is_registered: Set(true),
        expiration_date: Set(String::new()),
        created_at_text: Set(now_text),
        created_at_ts: Set(now_ts),
        two_factor_enabled: Set(None),
        email_verified: Set(false),
        image: Set(None),
        banned: Set(None),
        ban_reason: Set(None),
        ban_expires: Set(None),
        updated_at: Set(now_ts),
        role: Set("admin".to_owned()),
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
    new_user.insert(&txn).await?;

    info!(user_id = %user_id, email = %email, "Created admin user");

    // 2. Create the credentials account inline (stores the password hash).
    let new_account = account::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        account_id: Set(format!("credential:{email}")),
        provider_id: Set("credentials".to_owned()),
        user_id: Set(user_id.clone()),
        access_token: Set(None),
        refresh_token: Set(None),
        id_token: Set(None),
        access_token_expires_at: Set(None),
        refresh_token_expires_at: Set(None),
        scope: Set(None),
        password: Set(Some(password_hash)),
        is2fa_enabled: Set(false),
        created_at: Set(now_ts),
        updated_at: Set(now_ts),
        reset_password_token: Set(None),
        reset_password_expires_at: Set(None),
        confirmation_token: Set(None),
        confirmation_expires_at: Set(None),
    };
    new_account.insert(&txn).await?;

    info!(user_id = %user_id, "Created credentials account for admin");

    // 3. Create the default organization.
    let org_id = ulid::Ulid::new().to_string();
    let org = organization::ActiveModel {
        id: Set(org_id.clone()),
        name: Set(org_display_name.to_owned()),
        slug: Set(None),
        logo: Set(None),
        created_at: Set(now_ts),
        metadata: Set(None),
        owner_id: Set(user_id.clone()),
    };
    org.insert(&txn).await?;

    info!(org_id = %org_id, org_name = %org_display_name, "Created default organization");

    // 4. Create the owner membership.
    let membership = member::ActiveModel {
        id: Set(ulid::Ulid::new().to_string()),
        organization_id: Set(org_id.clone()),
        user_id: Set(user_id.clone()),
        role: Set("owner".to_owned()),
        created_at: Set(now_ts),
        team_id: Set(None),
        is_default: Set(true),
        can_create_projects: Set(true),
        can_access_to_ssh_keys: Set(true),
        can_create_services: Set(true),
        can_delete_projects: Set(true),
        can_delete_services: Set(true),
        can_access_to_docker: Set(true),
        can_access_to_api: Set(true),
        can_access_to_git_providers: Set(true),
        can_access_to_traefik_files: Set(true),
        can_delete_environments: Set(true),
        can_create_environments: Set(true),
        accessed_projects: Set(None),
        accessed_environments: Set(None),
        accessed_services: Set(None),
        accessed_git_providers: Set(None),
        accessed_servers: Set(None),
    };
    membership.insert(&txn).await?;

    info!(user_id = %user_id, org_id = %org_id, "Created owner membership");

    txn.commit().await?;

    Ok(AdminBootstrapResult {
        user_id,
        email,
        organization_id: org_id,
    })
}

// ---------------------------------------------------------------------------
// Web server settings initialization
// ---------------------------------------------------------------------------

/// Ensure the singleton `web_server_settings` row exists.
///
/// Creates the default settings row if it does not already exist.
///
/// Maps to: Dokploy creates settings implicitly on first server start.
///
/// # Errors
///
/// Returns [`SetupError::Db`] on any database failure.
#[instrument(skip(db))]
pub async fn ensure_web_server_settings(
    db: &DatabaseConnection,
) -> Result<(), SetupError> {
    use crate::db::entities::enums::CertificateType;
    use crate::db::entities::web_server_settings;

    let existing = web_server_settings::Entity::find_by_id("default")
        .one(db)
        .await?;

    if existing.is_some() {
        info!("Web server settings already exist");
        return Ok(());
    }

    let now = Utc::now().naive_utc();
    let settings = web_server_settings::ActiveModel {
        id: Set("default".to_owned()),
        server_ip: Set(None),
        certificate_type: Set(CertificateType::None),
        https: Set(false),
        host: Set(None),
        lets_encrypt_email: Set(None),
        ssh_private_key: Set(None),
        enable_docker_cleanup: Set(false),
        log_cleanup_cron: Set(None),
        metrics_config: Set(None),
        whitelabeling_config: Set(None),
        cleanup_cache_applications: Set(false),
        cleanup_cache_on_previews: Set(false),
        cleanup_cache_on_compose: Set(false),
        created_at: Set(Some(now)),
        updated_at: Set(now),
    };

    settings.insert(db).await?;
    info!("Created default web server settings");

    Ok(())
}

// ---------------------------------------------------------------------------
// Full bootstrap
// ---------------------------------------------------------------------------

/// Result of a complete platform bootstrap.
#[derive(Debug, Clone)]
pub struct BootstrapResult {
    /// The directories that were created.
    pub directories: Vec<PathBuf>,
    /// The admin user result, if this was a first run.
    pub admin: Option<AdminBootstrapResult>,
    /// Whether the Traefik config was bootstrapped.
    pub traefik_bootstrapped: bool,
}

/// Run the full platform bootstrap sequence.
///
/// This is the top-level entry point for first-run setup. It:
/// 1. Creates all required data directories.
/// 2. Ensures web server settings exist.
/// 3. Bootstraps Traefik configuration.
/// 4. Optionally creates the admin user (if `admin_credentials` is provided
///    and this is a first run).
///
/// Maps to: `dokploy/apps/dokploy/setup.ts`
///
/// # Arguments
///
/// * `db` — Database connection.
/// * `base_path` — Root data directory (e.g., `/etc/oxploy`).
/// * `traefik_base` — Traefik config directory (typically `base_path/traefik`).
/// * `admin_credentials` — Optional tuple of `(email, password_hash, org_name)`.
///   If `None`, admin creation is skipped.
///
/// # Errors
///
/// Returns [`SetupError`] on any failure.
#[instrument(skip(db), fields(base_path = %base_path.display()))]
pub async fn bootstrap_platform(
    db: &DatabaseConnection,
    base_path: &Path,
    traefik_base: &Path,
    admin_credentials: Option<(&str, &str, &str)>,
) -> Result<BootstrapResult, SetupError> {
    info!("Starting platform bootstrap");

    // 1. Data directories.
    setup_directories(base_path).await?;
    let directories: Vec<PathBuf> = DATA_SUBDIRS.iter().map(|d| base_path.join(d)).collect();

    // 2. Web server settings singleton.
    ensure_web_server_settings(db).await?;

    // 3. Traefik configuration.
    let traefik_bootstrapped = match oxploy_traefik::setup::setup_traefik(traefik_base).await {
        Ok(()) => {
            info!("Traefik configuration bootstrapped");
            true
        }
        Err(e) => {
            warn!(error = %e, "Traefik bootstrap failed (non-fatal, continuing)");
            false
        }
    };

    // 4. Admin user (only on first run and if credentials provided).
    let admin = if let Some((email, password_hash, org_name)) = admin_credentials {
        match create_admin_user(db, email.to_owned(), password_hash.to_owned(), org_name).await {
            Ok(result) => {
                info!(user_id = %result.user_id, "Admin user created");
                Some(result)
            }
            Err(SetupError::Precondition(msg)) => {
                info!(reason = %msg, "Admin user already exists, skipping");
                None
            }
            Err(e) => return Err(e),
        }
    } else {
        info!("No admin credentials provided, skipping admin creation");
        None
    };

    info!("Platform bootstrap complete");
    Ok(BootstrapResult {
        directories,
        admin,
        traefik_bootstrapped,
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(all(test, feature = "test-sqlite"))]
mod tests {
    use super::*;
    use crate::db::services::auth::{create_user, find_user_by_id};
    use crate::db::entities::{account, member, organization};
    use sea_orm::{ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter};

    /// Helper: create an in-memory SQLite database with the required schema.
    async fn setup_db() -> DatabaseConnection {
        sea_orm::Database::connect("sqlite::memory:")
            .await
            .expect("failed to connect to test DB")
    }

    /// Execute a raw SQL statement.
    async fn exec_sql(db: &DatabaseConnection, sql: &str) {
        use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
        db.execute(Statement::from_string::<&str>(DatabaseBackend::Sqlite, sql))
            .await
            .expect("failed to execute SQL");
    }

    /// Create all tables needed for setup tests.
    async fn create_tables(db: &DatabaseConnection) {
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
                "bookmarkedTemplates" TEXT
            )
            "#,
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
        exec_sql(
            db,
            r#"
            CREATE TABLE IF NOT EXISTS "organization" (
                "id"         TEXT PRIMARY KEY,
                "name"       TEXT NOT NULL,
                "slug"       TEXT,
                "logo"       TEXT,
                "createdAt"  TEXT NOT NULL,
                "metadata"   TEXT,
                "ownerId"    TEXT NOT NULL REFERENCES "user"("id")
            )
            "#,
        )
        .await;
        exec_sql(
            db,
            r#"
            CREATE TABLE IF NOT EXISTS "member" (
                "id"         TEXT PRIMARY KEY,
                "organizationId" TEXT NOT NULL REFERENCES "organization"("id"),
                "userId"     TEXT NOT NULL REFERENCES "user"("id"),
                "role"       TEXT NOT NULL,
                "createdAt"  TEXT NOT NULL,
                "teamId"     TEXT,
                "isDefault"  INTEGER NOT NULL DEFAULT 0,
                "canCreateProjects" INTEGER NOT NULL DEFAULT 0,
                "canAccessToSSHKeys" INTEGER NOT NULL DEFAULT 0,
                "canCreateServices" INTEGER NOT NULL DEFAULT 0,
                "canDeleteProjects" INTEGER NOT NULL DEFAULT 0,
                "canDeleteServices" INTEGER NOT NULL DEFAULT 0,
                "canAccessToDocker" INTEGER NOT NULL DEFAULT 0,
                "canAccessToAPI" INTEGER NOT NULL DEFAULT 0,
                "canAccessToGitProviders" INTEGER NOT NULL DEFAULT 0,
                "canAccessToTraefikFiles" INTEGER NOT NULL DEFAULT 0,
                "canDeleteEnvironments" INTEGER NOT NULL DEFAULT 0,
                "canCreateEnvironments" INTEGER NOT NULL DEFAULT 0,
                "accessedProjects" TEXT,
                "accessedEnvironments" TEXT,
                "accessedServices" TEXT,
                "accessedGitProviders" TEXT,
                "accessedServers" TEXT
            )
            "#,
        )
        .await;
    }

    // -- is_first_run tests --

    #[tokio::test]
    async fn test_is_first_run_returns_true_when_no_members() {
        let db = setup_db().await;
        create_tables(&db).await;

        assert!(is_first_run(&db).await.expect("is_first_run failed"));
    }

    #[tokio::test]
    async fn test_is_first_run_returns_false_when_owner_exists() {
        let db = setup_db().await;
        create_tables(&db).await;

        // Create a user and an org and an owner member.
        let user = create_user(&db, "owner@test.com".into(), true).await.expect("create user");
        let now = Utc::now().naive_utc();
        let org_id = ulid::Ulid::new().to_string();
        let org = organization::ActiveModel {
            id: Set(org_id.clone()),
            name: Set("Test Org".into()),
            slug: Set(None),
            logo: Set(None),
            created_at: Set(now),
            metadata: Set(None),
            owner_id: Set(user.id.clone()),
        };
        org.insert(&db).await.expect("insert org");

        let membership = member::ActiveModel {
            id: Set(ulid::Ulid::new().to_string()),
            organization_id: Set(org_id),
            user_id: Set(user.id),
            role: Set("owner".to_owned()),
            created_at: Set(now),
            team_id: Set(None),
            is_default: Set(true),
            can_create_projects: Set(true),
            can_access_to_ssh_keys: Set(true),
            can_create_services: Set(true),
            can_delete_projects: Set(true),
            can_delete_services: Set(true),
            can_access_to_docker: Set(true),
            can_access_to_api: Set(true),
            can_access_to_git_providers: Set(true),
            can_access_to_traefik_files: Set(true),
            can_delete_environments: Set(true),
            can_create_environments: Set(true),
            accessed_projects: Set(None),
            accessed_environments: Set(None),
            accessed_services: Set(None),
            accessed_git_providers: Set(None),
            accessed_servers: Set(None),
        };
        membership.insert(&db).await.expect("insert member");

        assert!(!is_first_run(&db).await.expect("is_first_run failed"));
    }

    // -- create_admin_user tests --

    #[tokio::test]
    async fn test_create_admin_user_success() {
        let db = setup_db().await;
        create_tables(&db).await;

        let result = create_admin_user(
            &db,
            "admin@example.com".to_owned(),
            "argon2id$hashed_password".to_owned(),
            "My Org",
        )
        .await
        .expect("create_admin_user failed");

        assert!(!result.user_id.is_empty());
        assert_eq!(result.email, "admin@example.com");
        assert!(!result.organization_id.is_empty());

        // Verify user exists with admin role.
        let user = find_user_by_id(&db, &result.user_id)
            .await
            .expect("find user")
            .expect("user should exist");
        assert_eq!(user.role, "admin");
        assert_eq!(user.email, "admin@example.com");

        // Verify credentials account was created.
        let account = account::Entity::find()
            .filter(account::Column::UserId.eq(&result.user_id))
            .filter(account::Column::ProviderId.eq("credentials"))
            .one(&db)
            .await
            .expect("find account")
            .expect("account should exist");
        assert_eq!(
            account.password.as_deref(),
            Some("argon2id$hashed_password")
        );

        // Verify organization was created.
        let org = organization::Entity::find_by_id(&result.organization_id)
            .one(&db)
            .await
            .expect("find org")
            .expect("org should exist");
        assert_eq!(org.name, "My Org");
        assert_eq!(org.owner_id, result.user_id);

        // Verify owner membership was created.
        let membership = member::Entity::find()
            .filter(member::Column::UserId.eq(&result.user_id))
            .filter(member::Column::OrganizationId.eq(&result.organization_id))
            .one(&db)
            .await
            .expect("find member")
            .expect("member should exist");
        assert_eq!(membership.role, "owner");
        assert!(membership.is_default);
    }

    #[tokio::test]
    async fn test_create_admin_user_uses_default_org_name_when_empty() {
        let db = setup_db().await;
        create_tables(&db).await;

        let result = create_admin_user(
            &db,
            "admin2@example.com".to_owned(),
            "hash".to_owned(),
            "",
        )
        .await
        .expect("create_admin_user failed");

        let org = organization::Entity::find_by_id(&result.organization_id)
            .one(&db)
            .await
            .expect("find org")
            .expect("org should exist");
        assert_eq!(org.name, "My Organization");
    }

    #[tokio::test]
    async fn test_create_admin_user_rejects_duplicate() {
        let db = setup_db().await;
        create_tables(&db).await;

        create_admin_user(
            &db,
            "first@example.com".to_owned(),
            "hash1".to_owned(),
            "Org 1",
        )
        .await
        .expect("first admin should succeed");

        let result = create_admin_user(
            &db,
            "second@example.com".to_owned(),
            "hash2".to_owned(),
            "Org 2",
        )
        .await;

        assert!(result.is_err());
        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("already exists"),
            "expected 'already exists' error, got: {err}"
        );
    }

    // -- setup_directories tests --

    #[tokio::test]
    async fn test_setup_directories_creates_all_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        setup_directories(dir.path()).await.expect("setup_directories failed");

        for subdir in DATA_SUBDIRS {
            let path = dir.path().join(subdir);
            assert!(path.is_dir(), "directory should exist: {}", subdir);
        }
    }

    #[tokio::test]
    async fn test_setup_directories_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        setup_directories(dir.path()).await.expect("first call failed");
        setup_directories(dir.path()).await.expect("second call failed");
    }

    #[test]
    fn test_setup_directories_sync_creates_all_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        setup_directories_sync(dir.path()).expect("setup_directories_sync failed");

        for subdir in DATA_SUBDIRS {
            let path = dir.path().join(subdir);
            assert!(path.is_dir(), "directory should exist: {}", subdir);
        }
    }

    // -- ensure_web_server_settings tests --

    #[tokio::test]
    async fn test_ensure_web_server_settings_creates_default() {
        let db = setup_db().await;

        // Create the web_server_settings table.
        exec_sql(
            &db,
            r#"
            CREATE TABLE IF NOT EXISTS "web_server_settings" (
                "id" TEXT PRIMARY KEY,
                "serverIp" TEXT,
                "certificateType" TEXT NOT NULL DEFAULT 'none',
                "https" INTEGER NOT NULL DEFAULT 0,
                "host" TEXT,
                "letsEncryptEmail" TEXT,
                "sshPrivateKey" TEXT,
                "enableDockerCleanup" INTEGER NOT NULL DEFAULT 0,
                "logCleanupCron" TEXT,
                "metricsConfig" TEXT,
                "whitelabelingConfig" TEXT,
                "cleanupCacheApplications" INTEGER NOT NULL DEFAULT 0,
                "cleanupCacheOnPreviews" INTEGER NOT NULL DEFAULT 0,
                "cleanupCacheOnCompose" INTEGER NOT NULL DEFAULT 0,
                "createdAt" TEXT,
                "updatedAt" TEXT NOT NULL
            )
            "#,
        )
        .await;

        ensure_web_server_settings(&db).await.expect("ensure_web_server_settings failed");

        let settings = crate::db::entities::web_server_settings::Entity::find_by_id("default")
            .one(&db)
            .await
            .expect("find settings")
            .expect("settings should exist");

        assert_eq!(settings.id, "default");
        assert!(!settings.https);
    }

    #[tokio::test]
    async fn test_ensure_web_server_settings_idempotent() {
        let db = setup_db().await;

        exec_sql(
            &db,
            r#"
            CREATE TABLE IF NOT EXISTS "web_server_settings" (
                "id" TEXT PRIMARY KEY,
                "serverIp" TEXT,
                "certificateType" TEXT NOT NULL DEFAULT 'none',
                "https" INTEGER NOT NULL DEFAULT 0,
                "host" TEXT,
                "letsEncryptEmail" TEXT,
                "sshPrivateKey" TEXT,
                "enableDockerCleanup" INTEGER NOT NULL DEFAULT 0,
                "logCleanupCron" TEXT,
                "metricsConfig" TEXT,
                "whitelabelingConfig" TEXT,
                "cleanupCacheApplications" INTEGER NOT NULL DEFAULT 0,
                "cleanupCacheOnPreviews" INTEGER NOT NULL DEFAULT 0,
                "cleanupCacheOnCompose" INTEGER NOT NULL DEFAULT 0,
                "createdAt" TEXT,
                "updatedAt" TEXT NOT NULL
            )
            "#,
        )
        .await;

        ensure_web_server_settings(&db).await.expect("first call failed");
        ensure_web_server_settings(&db).await.expect("second call failed");

        // Should still only have one row.
        let count = crate::db::entities::web_server_settings::Entity::find()
            .count(&db as &dyn ConnectionTrait)
            .await
            .expect("count");
        assert_eq!(count, 1);
    }
}
