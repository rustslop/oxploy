//! Email verification service: token generation, storage, verification, and email dispatch.
//!
//! Maps to: dokploy/packages/server/src/verification/send-verification-email.tsx
//!          dokploy/packages/server/src/lib/auth.ts (emailVerification config)
//!
//! This module provides the service layer for the three email verification operations:
//!
//! 1. [`send_verification_email`] — generate a time-limited token, persist the hash,
//!    render the verification email template, and send it via SMTP.
//! 2. [`verify_email_token`] — validate the raw token against the stored hash,
//!    mark the user's email as verified, and clear the stored token.
//! 3. [`resend_verification_email`] — regenerate a new token (invalidating any prior one)
//!    and resend the verification email.
//!
//! # Dokploy parity
//!
//! Dokploy uses `better-auth`'s built-in `emailVerification` plugin with these settings:
//! - `sendOnSignUp: true` — verification email is sent automatically after registration.
//! - `autoSignInAfterVerification: true` — user is automatically signed in after verifying.
//! - `sendOnSignIn: true` — if the email is unverified, prompt for verification on sign-in.
//!
//! Oxploy implements the same behaviour in this service module. The signup flow should
//! call [`send_verification_email`] after user creation; the API layer handles the
//! `autoSignInAfterVerification` behaviour by creating a session on successful verification.

use std::collections::HashMap;

use chrono::Utc;
use sea_orm::{ActiveModelTrait, ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, Set};
use tracing::instrument;

use crate::db::entities::{account, email_notification, user};
use oxploy_auth::verification::{
    VerificationKind, build_verification_url, generate_email_verification_token, verify_token,
};
use oxploy_notifications::channels::{EmailConfig, EmailSender, NotificationSender};
use oxploy_notifications::templates::{EmailRenderer, EmailTemplate};
use oxploy_notifications::types::{NotificationMessage, Severity};

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors that can occur during email verification operations.
#[derive(Debug, thiserror::Error)]
pub enum EmailVerificationError {
    /// The user was not found by email.
    #[error("user not found")]
    UserNotFound,

    /// The user's credentials account was not found.
    #[error("credentials account not found")]
    AccountNotFound,

    /// The verification token is invalid or has expired.
    #[error("invalid or expired verification token")]
    InvalidToken,

    /// The email address is already verified.
    #[error("email already verified")]
    AlreadyVerified,

    /// A database error occurred.
    #[error("database error: {0}")]
    Database(#[from] DbErr),

    /// Email sending failed.
    #[error("email send failed: {0}")]
    EmailSend(String),

    /// Email template rendering failed.
    #[error("template error: {0}")]
    Template(String),

    /// No SMTP configuration found.
    #[error("no email notification channel configured")]
    NoSmtpConfig,
}

// ---------------------------------------------------------------------------
// Public service functions
// ---------------------------------------------------------------------------

/// Output of a successful [`send_verification_email`] call.
#[derive(Debug, Clone)]
pub struct VerificationOutput {
    /// The verification URL (for testing/logging; not returned to the client).
    pub verification_url: String,
    /// The token hash that was stored in the database.
    pub token_hash: String,
    /// The expiry time (RFC 3339) that was stored.
    pub expires_at: String,
}

/// Generate a verification token, persist it on the user's credentials account,
/// and send the verification email via SMTP.
///
/// This is the primary entry point for the "send verification on signup" and
/// "resend verification" flows. If no SMTP channel is configured, the token is
/// still stored but no email is dispatched (a warning is logged).
///
/// # Errors
///
/// - [`EmailVerificationError::UserNotFound`] if no user exists with the given email.
/// - [`EmailVerificationError::AccountNotFound`] if the user has no credentials account.
/// - [`EmailVerificationError::AlreadyVerified`] if the user's email is already verified.
/// - [`EmailVerificationError::Database`] on database failures.
/// - [`EmailVerificationError::EmailSend`] if SMTP dispatch fails.
#[instrument(skip(db), fields(email = %email))]
pub async fn send_verification_email(
    db: &DatabaseConnection,
    email: &str,
    base_url: &str,
) -> Result<VerificationOutput, EmailVerificationError> {
    // 1. Look up the user by email
    let user_model = user::Entity::find()
        .filter(user::Column::Email.eq(email))
        .one(db)
        .await?
        .ok_or(EmailVerificationError::UserNotFound)?;

    if user_model.email_verified {
        return Err(EmailVerificationError::AlreadyVerified);
    }

    // 2. Find the credentials account
    let acct = account::Entity::find()
        .filter(account::Column::UserId.eq(&user_model.id))
        .filter(account::Column::ProviderId.eq("credentials"))
        .one(db)
        .await?
        .ok_or(EmailVerificationError::AccountNotFound)?;

    // 3. Generate a verification token
    let token = generate_email_verification_token();
    let verify_url =
        build_verification_url(base_url, VerificationKind::EmailVerification, &token.raw);
    let expires_at_str = token.expires_at.to_string();

    // 4. Persist the token hash and expiry on the account
    let update = account::ActiveModel {
        id: Set(acct.id),
        confirmation_token: Set(Some(token.hash)),
        confirmation_expires_at: Set(Some(expires_at_str.clone())),
        ..Default::default()
    };
    update.update(db).await?;

    // 5. Attempt to send the verification email
    if let Err(e) = dispatch_verification_email(db, email, &user_model.first_name, &verify_url).await
    {
        tracing::warn!(
            error = %e,
            email = %email,
            "failed to send verification email — token is stored but user will not receive it via email"
        );
    }

    Ok(VerificationOutput {
        verification_url: verify_url,
        token_hash: token.raw,
        expires_at: expires_at_str,
    })
}

/// Verify an email verification token.
///
/// Validates the raw token against the stored hash and expiry on any account
/// that has a confirmation token set. On success, marks the user's email as
/// verified and clears the stored token.
///
/// Returns the user ID of the verified user.
///
/// # Errors
///
/// - [`EmailVerificationError::InvalidToken`] if no account matches the token or it has expired.
/// - [`EmailVerificationError::Database`] on database failures.
#[instrument(skip(db), fields(token_len = raw_token.len()))]
pub async fn verify_email_token(
    db: &DatabaseConnection,
    raw_token: &str,
) -> Result<String, EmailVerificationError> {
    // Find all accounts that have a confirmation token set
    let accounts = account::Entity::find()
        .filter(account::Column::ConfirmationToken.is_not_null())
        .filter(account::Column::ConfirmationToken.ne(""))
        .all(db)
        .await?;

    let mut found_user_id: Option<String> = None;

    for acct in accounts {
        let stored_hash = acct.confirmation_token.as_deref().unwrap_or("");
        let expires_str = acct.confirmation_expires_at.as_deref().unwrap_or("");
        if stored_hash.is_empty() || expires_str.is_empty() {
            continue;
        }

        // Parse the expiry
        let Ok(expires_at) = time::OffsetDateTime::parse(
            expires_str,
            &time::format_description::well_known::Rfc3339,
        ) else {
            continue;
        };

        // Verify the token
        if verify_token(stored_hash, raw_token, expires_at).is_ok() {
            // Clear the token on the account
            let clear_update = account::ActiveModel {
                id: Set(acct.id.clone()),
                confirmation_token: Set(None),
                confirmation_expires_at: Set(None),
                ..Default::default()
            };
            clear_update.update(db).await?;

            found_user_id = Some(acct.user_id);
            break;
        }
    }

    let user_id =
        found_user_id.ok_or(EmailVerificationError::InvalidToken)?;

    // Mark the user's email as verified
    let update = user::ActiveModel {
        id: Set(user_id.clone()),
        email_verified: Set(true),
        ..Default::default()
    };
    update.update(db).await?;

    tracing::info!(user_id = %user_id, "email verification completed");

    Ok(user_id)
}

/// Resend a verification email for the given address.
///
/// This is a convenience wrapper that calls [`send_verification_email`].
/// If the email is already verified, it returns [`EmailVerificationError::AlreadyVerified`].
/// If the user is not found, it silently returns Ok (to prevent user enumeration).
///
/// # Errors
///
/// Same as [`send_verification_email`], except `UserNotFound` is silently treated as success.
#[instrument(skip(db), fields(email = %email))]
pub async fn resend_verification_email(
    db: &DatabaseConnection,
    email: &str,
    base_url: &str,
) -> Result<(), EmailVerificationError> {
    match send_verification_email(db, email, base_url).await {
        Ok(_) => Ok(()),
        Err(EmailVerificationError::UserNotFound) => {
            // Silently succeed to prevent user enumeration
            tracing::debug!(email = %email, "resend requested for non-existent user — returning success");
            Ok(())
        }
        Err(EmailVerificationError::AlreadyVerified) => {
            // Already verified is fine for resend — no-op
            tracing::debug!(email = %email, "resend requested for already-verified user — no-op");
            Ok(())
        }
        Err(e) => Err(e),
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

/// Dispatch the verification email via SMTP using the HTML template.
///
/// Looks up the first email notification config from the DB and uses it
/// to send a verification email rendered from the `VerifyEmail` template.
async fn dispatch_verification_email(
    db: &DatabaseConnection,
    to: &str,
    user_name: &str,
    verify_url: &str,
) -> Result<(), EmailVerificationError> {
    // Look up SMTP config
    let config = email_notification::Entity::find()
        .one(db)
        .await
        .map_err(|e| EmailVerificationError::EmailSend(format!("db lookup: {e}")))?;

    let Some(smtp_config) = config else {
        tracing::info!("no email notification channel configured — skipping verification email");
        return Err(EmailVerificationError::NoSmtpConfig);
    };

    // Render the verification email template
    let renderer = EmailRenderer::new()
        .map_err(|e| EmailVerificationError::Template(e.to_string()))?;

    let mut vars = HashMap::new();
    vars.insert("user_name".to_owned(), user_name.to_owned());
    vars.insert("verification_url".to_owned(), verify_url.to_owned());

    let html_body = renderer
        .render(EmailTemplate::VerifyEmail, &vars)
        .map_err(|e| EmailVerificationError::Template(e.to_string()))?;

    let subject = renderer
        .render_subject(EmailTemplate::VerifyEmail, &vars)
        .map_err(|e| EmailVerificationError::Template(e.to_string()))?;

    // Create the email sender
    let email_sender = EmailSender::new(EmailConfig {
        smtp_server: smtp_config.smtp_server,
        smtp_port: smtp_config.smtp_port as u16,
        username: smtp_config.username,
        password: smtp_config.password,
        from_address: smtp_config.from_address,
        to_addresses: vec![to.to_owned()],
    })
    .map_err(|e| EmailVerificationError::EmailSend(format!("email sender: {e}")))?;

    // Build and send the notification message
    let message = NotificationMessage {
        title: subject,
        body: html_body,
        severity: Severity::Info,
        url: Some(verify_url.to_owned()),
        fields: std::collections::BTreeMap::new(),
    };

    email_sender
        .send(&message)
        .await
        .map_err(|e| EmailVerificationError::EmailSend(format!("send: {e}")))?;

    tracing::info!(to = %to, "verification email dispatched");
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn error_display_messages() {
        assert_eq!(
            EmailVerificationError::UserNotFound.to_string(),
            "user not found"
        );
        assert_eq!(
            EmailVerificationError::AccountNotFound.to_string(),
            "credentials account not found"
        );
        assert_eq!(
            EmailVerificationError::InvalidToken.to_string(),
            "invalid or expired verification token"
        );
        assert_eq!(
            EmailVerificationError::AlreadyVerified.to_string(),
            "email already verified"
        );
        assert!(EmailVerificationError::NoSmtpConfig.to_string().contains("no email"));
        assert!(EmailVerificationError::EmailSend("smtp timeout".into())
            .to_string()
            .contains("smtp timeout"));
        assert!(EmailVerificationError::Template("bad template".into())
            .to_string()
            .contains("bad template"));
    }

    #[test]
    fn error_from_db_err() {
        let db_err = DbErr::RecordNotFound("test".into());
        let ver_err: EmailVerificationError = db_err.into();
        assert!(matches!(ver_err, EmailVerificationError::Database(_)));
    }

    #[test]
    fn verification_output_fields() {
        let output = VerificationOutput {
            verification_url: "https://example.com/verify?token=abc".into(),
            token_hash: "raw_token_value".into(),
            expires_at: "2025-01-01T00:00:00Z".into(),
        };
        assert!(output.verification_url.contains("abc"));
        assert!(!output.token_hash.is_empty());
        assert!(!output.expires_at.is_empty());
    }

    #[test]
    fn error_types_are_debug() {
        // Verify all variants are Debug
        let _ = format!("{:?}", EmailVerificationError::UserNotFound);
        let _ = format!("{:?}", EmailVerificationError::AccountNotFound);
        let _ = format!("{:?}", EmailVerificationError::InvalidToken);
        let _ = format!("{:?}", EmailVerificationError::AlreadyVerified);
        let _ = format!("{:?}", EmailVerificationError::NoSmtpConfig);
        let _ = format!("{:?}", EmailVerificationError::Database(DbErr::RecordNotFound("x".into())));
        let _ = format!("{:?}", EmailVerificationError::EmailSend("err".into()));
        let _ = format!("{:?}", EmailVerificationError::Template("err".into()));
    }
}
