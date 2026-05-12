//! User banning — temporary or permanent suspension with reason tracking.
//!
//! Supports banning users for a fixed duration (temporary) or indefinitely
//! (permanent). Each ban records a reason and the admin who issued it.

use serde::{Deserialize, Serialize};

use crate::error::AuthError;

/// A user ban record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserBan {
    /// Whether the ban is permanent (no expiry).
    pub permanent: bool,
    /// Timestamp (epoch seconds) when the ban expires, if temporary.
    pub expires_at: Option<u64>,
    /// Reason for the ban.
    pub reason: String,
    /// ID of the admin who issued the ban.
    pub banned_by: String,
    /// Timestamp (epoch seconds) when the ban was issued.
    pub issued_at: u64,
}

impl UserBan {
    /// Create a permanent ban.
    #[must_use]
    pub fn permanent(reason: String, banned_by: String, now_secs: u64) -> Self {
        Self {
            permanent: true,
            expires_at: None,
            reason,
            banned_by,
            issued_at: now_secs,
        }
    }

    /// Create a temporary ban that expires after `duration_secs`.
    #[must_use]
    pub fn temporary(reason: String, banned_by: String, now_secs: u64, duration_secs: u64) -> Self {
        Self {
            permanent: false,
            expires_at: Some(now_secs + duration_secs),
            reason,
            banned_by,
            issued_at: now_secs,
        }
    }

    /// Check if the ban is currently active.
    ///
    /// Permanent bans are always active. Temporary bans are active until
    /// `now_secs` exceeds `expires_at`.
    #[must_use]
    pub fn is_active(&self, now_secs: u64) -> bool {
        if self.permanent {
            return true;
        }
        self.expires_at.is_some_and(|expires| now_secs < expires)
    }

    /// Check the ban and return an error if active.
    ///
    /// Returns `Ok(())` if not banned or the ban has expired.
    pub fn check(&self, now_secs: u64) -> Result<(), AuthError> {
        if self.is_active(now_secs) {
            return Err(AuthError::AccountDisabled);
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn permanent_ban_is_always_active() {
        let ban = UserBan::permanent("abuse".into(), "admin1".into(), 100);
        assert!(ban.is_active(100));
        assert!(ban.is_active(999_999_999));
        assert!(ban.permanent);
        assert!(ban.expires_at.is_none());
    }

    #[test]
    fn temporary_ban_expires() {
        let ban = UserBan::temporary("spam".into(), "admin1".into(), 100, 3600);
        assert!(ban.is_active(100));
        assert!(ban.is_active(3699));
        assert!(!ban.is_active(3701));
        assert!(!ban.permanent);
        assert_eq!(ban.expires_at, Some(3700));
    }

    #[test]
    fn check_returns_error_when_active() {
        let ban = UserBan::permanent("abuse".into(), "admin1".into(), 100);
        assert!(ban.check(100).is_err());
    }

    #[test]
    fn check_returns_ok_when_expired() {
        let ban = UserBan::temporary("spam".into(), "admin1".into(), 100, 60);
        assert!(ban.check(200).is_ok());
    }

    #[test]
    fn ban_records_reason_and_admin() {
        let ban = UserBan::permanent("terms violation".into(), "admin42".into(), 1000);
        assert_eq!(ban.reason, "terms violation");
        assert_eq!(ban.banned_by, "admin42");
        assert_eq!(ban.issued_at, 1000);
    }

    #[test]
    fn ban_serde_roundtrip() {
        let ban = UserBan::temporary("spam".into(), "admin1".into(), 100, 3600);
        let json = serde_json::to_string(&ban).unwrap();
        let back: UserBan = serde_json::from_str(&json).unwrap();
        assert_eq!(back.reason, "spam");
        assert_eq!(back.expires_at, Some(3700));
        assert!(!back.permanent);
    }
}
