//! Impersonation helpers for admin-to-user session management.
//!
//! Provides functions for creating impersonation sessions and checking
//! impersonation status. Impersonation is tracked via the `impersonated_by`
//! field on [`Session`](crate::session::Session).

use oxploy_domain::id::UserId;

/// Check whether a session is an impersonation session.
#[must_use]
pub fn is_impersonated(impersonated_by: &Option<UserId>) -> bool {
    impersonated_by.is_some()
}

/// Ensure the current context is not an impersonation session.
///
/// Use this to prevent privilege-escalation chains (admin impersonating
/// another admin to perform owner-level actions).
///
/// # Errors
///
/// Returns [`AuthError::PermissionDenied`] if the session is impersonated.
pub fn require_not_impersonated(impersonated_by: &Option<UserId>) -> Result<(), crate::error::AuthError> {
    if impersonated_by.is_some() {
        return Err(crate::error::AuthError::permission_denied(
            "elevate",
            "impersonation_context",
        ));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn is_impersonated_true() {
        assert!(is_impersonated(&Some(UserId::new())));
    }

    #[test]
    fn is_impersonated_false() {
        assert!(!is_impersonated(&None));
    }

    #[test]
    fn require_not_impersonated_ok() {
        assert!(require_not_impersonated(&None).is_ok());
    }

    #[test]
    fn require_not_impersonated_err() {
        assert!(require_not_impersonated(&Some(UserId::new())).is_err());
    }
}
