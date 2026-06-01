//! Whitelabeling settings CRUD service.
//!
//! Reads and writes the `whitelabeling_config` JSON column on the singleton
//! `web_server_settings` row. All mutations go through `update_web_server_settings`
//! so the JSON blob is persisted atomically.
//!
//! Maps to: `dokploy/apps/dokploy/server/api/routers/proprietary/whitelabeling.ts`

#![allow(clippy::doc_markdown)]

use sea_orm::{ActiveModelTrait, DatabaseConnection, DbErr, Set};
use tracing::instrument;

use crate::db::entities::web_server_settings;
use crate::db::services::core::find_web_server_settings;
use oxploy_domain::entity::WhitelabelingConfig;

/// The singleton row ID used for web server settings.
const SETTINGS_ID: &str = "default";

/// Get the current whitelabeling configuration.
///
/// Returns `None` if the settings row does not exist or if the
/// `whitelabeling_config` column is NULL / missing.
#[instrument(skip(db))]
pub async fn get_whitelabeling_config(
    db: &DatabaseConnection,
) -> Result<Option<WhitelabelingConfig>, DbErr> {
    let settings = find_web_server_settings(db, SETTINGS_ID).await?;
    match settings {
        Some(row) => Ok(row
            .whitelabeling_config
            .and_then(|json| serde_json::from_value::<WhitelabelingConfig>(json).ok())),
        None => Ok(None),
    }
}

/// Update the whitelabeling configuration.
///
/// Validates all URL fields before persisting. Returns the updated config on
/// success.
#[instrument(skip(db))]
pub async fn update_whitelabeling_config(
    db: &DatabaseConnection,
    config: WhitelabelingConfig,
) -> Result<WhitelabelingConfig, WhitelabelError> {
    // Validate URLs before touching the database.
    config.validate_urls()?;

    let settings = find_web_server_settings(db, SETTINGS_ID)
        .await?
        .ok_or_else(|| WhitelabelError::NotFound("web_server_settings not found".into()))?;

    let json_value = serde_json::to_value(&config)
        .map_err(|e| WhitelabelError::Serialization(e.to_string()))?;

    let mut active: web_server_settings::ActiveModel = settings.into();
    active.whitelabeling_config = Set(Some(json_value));
    active.update(db).await.map_err(|e| WhitelabelError::Db(e))?;

    Ok(config)
}

/// Reset all whitelabeling fields to `None` (defaults).
#[instrument(skip(db))]
pub async fn reset_whitelabeling_config(
    db: &DatabaseConnection,
) -> Result<WhitelabelingConfig, WhitelabelError> {
    let cleared = WhitelabelingConfig::cleared();
    update_whitelabeling_config(db, cleared.clone()).await?;
    Ok(cleared)
}

/// Error type for whitelabel operations.
#[derive(Debug, thiserror::Error)]
pub enum WhitelabelError {
    /// Database error.
    #[error("database error: {0}")]
    Db(#[from] DbErr),

    /// Settings row not found.
    #[error("settings not found: {0}")]
    NotFound(String),

    /// URL validation failed.
    #[error("validation error: {0}")]
    Validation(#[from] oxploy_domain::DomainError),

    /// JSON serialization error.
    #[error("serialization error: {0}")]
    Serialization(String),
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(all(test, feature = "test-sqlite"))]
mod tests {
    use super::*;
    use oxploy_test_support::db::create_test_db_core;

    async fn setup_settings(db: &DatabaseConnection) {
        use crate::db::entities::web_server_settings;
        use sea_orm::ActiveModelTrait;
        let model = web_server_settings::ActiveModel {
            id: Set(SETTINGS_ID.into()),
            server_ip: Set(None),
            certificate_type: Set(crate::db::entities::enums::CertificateType::None),
            https: Set(false),
            host: Set(None),
            lets_encrypt_email: Set(None),
            ssh_private_key: Set(None),
            enable_docker_cleanup: Set(true),
            log_cleanup_cron: Set(None),
            whitelabeling_config: Set(None),
            metrics_config: Set(None),
            cleanup_cache_applications: Set(false),
            cleanup_cache_on_previews: Set(false),
            cleanup_cache_on_compose: Set(false),
            created_at: Set(None),
            updated_at: Set(chrono::Utc::now().naive_utc()),
        };
        model.insert(db).await.expect("failed to insert test settings row");
    }

    #[tokio::test]
    async fn test_get_whitelabeling_returns_none_when_unset() {
        let db = create_test_db_core().await;
        setup_settings(&db).await;

        let result = get_whitelabeling_config(&db).await.expect("query failed");
        assert!(result.is_none());
    }

    #[tokio::test]
    async fn test_update_and_get_whitelabeling_config() {
        let db = create_test_db_core().await;
        setup_settings(&db).await;

        let config = WhitelabelingConfig {
            app_name: Some("MyBrand".into()),
            logo_url: Some("https://example.com/logo.svg".into()),
            favicon_url: Some("https://example.com/favicon.ico".into()),
            footer_text: Some("Powered by MyBrand".into()),
            ..WhitelabelingConfig::cleared()
        };

        let updated = update_whitelabeling_config(&db, config.clone())
            .await
            .expect("update failed");
        assert_eq!(updated.app_name.as_deref(), Some("MyBrand"));

        let fetched = get_whitelabeling_config(&db)
            .await
            .expect("query failed")
            .expect("config should exist");
        assert_eq!(fetched.app_name.as_deref(), Some("MyBrand"));
        assert_eq!(fetched.logo_url.as_deref(), Some("https://example.com/logo.svg"));
        assert_eq!(fetched.footer_text.as_deref(), Some("Powered by MyBrand"));
    }

    #[tokio::test]
    async fn test_reset_whitelabeling_config() {
        let db = create_test_db_core().await;
        setup_settings(&db).await;

        let config = WhitelabelingConfig {
            app_name: Some("Branded".into()),
            ..WhitelabelingConfig::cleared()
        };
        update_whitelabeling_config(&db, config)
            .await
            .expect("update failed");

        let cleared = reset_whitelabeling_config(&db).await.expect("reset failed");
        assert!(cleared.app_name.is_none());

        let fetched = get_whitelabeling_config(&db)
            .await
            .expect("query failed")
            .expect("config should exist");
        assert!(fetched.app_name.is_none());
        assert!(fetched.logo_url.is_none());
    }

    #[tokio::test]
    async fn test_update_rejects_invalid_url() {
        let db = create_test_db_core().await;
        setup_settings(&db).await;

        let config = WhitelabelingConfig {
            logo_url: Some("ftp://bad-scheme.com/logo.svg".into()),
            ..WhitelabelingConfig::cleared()
        };

        let result = update_whitelabeling_config(&db, config).await;
        assert!(result.is_err(), "should reject ftp:// URL");
    }

    #[tokio::test]
    async fn test_get_whitelabeling_returns_none_when_no_settings_row() {
        let db = create_test_db_core().await;

        let result = get_whitelabeling_config(&db).await.expect("query failed");
        assert!(result.is_none());
    }
}
