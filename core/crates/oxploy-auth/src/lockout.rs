//! Account lockout tracking after consecutive failed authentication attempts.
//!
//! Tracks failed login attempts per account and enforces a temporary lockout
//! after a configurable threshold is exceeded.

use crate::error::AuthError;

/// Default maximum failed attempts before lockout.
pub const DEFAULT_MAX_ATTEMPTS: u32 = 5;

/// Default lockout duration in seconds (15 minutes).
pub const DEFAULT_LOCKOUT_SECS: u64 = 900;

/// Tracks failed authentication attempts for a single account.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AccountLockout {
    /// Number of consecutive failed attempts.
    failed_attempts: u32,
    /// Maximum attempts before lockout triggers.
    max_attempts: u32,
    /// Timestamp (epoch seconds) when the lockout expires, if active.
    locked_until: Option<u64>,
    /// Lockout duration in seconds.
    lockout_duration_secs: u64,
}

impl AccountLockout {
    /// Create a new lockout tracker with default settings.
    #[must_use]
    pub fn new() -> Self {
        Self {
            failed_attempts: 0,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            locked_until: None,
            lockout_duration_secs: DEFAULT_LOCKOUT_SECS,
        }
    }

    /// Create a lockout tracker with custom thresholds.
    #[must_use]
    pub fn with_config(max_attempts: u32, lockout_duration_secs: u64) -> Self {
        Self {
            failed_attempts: 0,
            max_attempts,
            locked_until: None,
            lockout_duration_secs,
        }
    }

    /// Check if the account is currently locked.
    ///
    /// Returns `Err(AuthError::AccountLocked)` if locked, `Ok(())` if not.
    /// Automatically clears an expired lockout.
    pub fn check(&mut self, now_secs: u64) -> Result<(), AuthError> {
        if let Some(until) = self.locked_until {
            if now_secs < until {
                return Err(AuthError::AccountLocked);
            }
            // Lockout expired — reset
            self.locked_until = None;
            self.failed_attempts = 0;
        }
        Ok(())
    }

    /// Record a failed authentication attempt.
    ///
    /// If the attempt count exceeds the threshold, the account is locked.
    pub fn record_failure(&mut self, now_secs: u64) {
        self.failed_attempts += 1;
        if self.failed_attempts >= self.max_attempts {
            self.locked_until = Some(now_secs + self.lockout_duration_secs);
        }
    }

    /// Record a successful authentication — resets the failure counter.
    pub fn record_success(&mut self) {
        self.failed_attempts = 0;
        self.locked_until = None;
    }

    /// Get the current number of consecutive failed attempts.
    #[must_use]
    pub fn failed_attempts(&self) -> u32 {
        self.failed_attempts
    }

    /// Get the lockout expiry timestamp, if locked.
    #[must_use]
    pub fn locked_until(&self) -> Option<u64> {
        self.locked_until
    }

    /// Check if currently locked without mutating state.
    #[must_use]
    pub fn is_locked(&self, now_secs: u64) -> bool {
        self.locked_until.is_some_and(|until| now_secs < until)
    }
}

impl Default for AccountLockout {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn new_account_is_not_locked() {
        let lockout = AccountLockout::new();
        assert!(!lockout.is_locked(0));
        assert_eq!(lockout.failed_attempts(), 0);
    }

    #[test]
    fn failures_below_threshold_do_not_lock() {
        let mut lockout = AccountLockout::new();
        for _ in 0..4 {
            lockout.record_failure(100);
        }
        assert!(!lockout.is_locked(100));
        assert_eq!(lockout.failed_attempts(), 4);
    }

    #[test]
    fn failures_at_threshold_trigger_lockout() {
        let mut lockout = AccountLockout::new();
        for _ in 0..5 {
            lockout.record_failure(100);
        }
        assert!(lockout.is_locked(100));
        assert!(lockout.is_locked(999));
        assert!(!lockout.is_locked(1001)); // DEFAULT_LOCKOUT_SECS = 900
    }

    #[test]
    fn check_returns_error_when_locked() {
        let mut lockout = AccountLockout::new();
        for _ in 0..5 {
            lockout.record_failure(100);
        }
        assert!(lockout.check(500).is_err());
    }

    #[test]
    fn check_clears_expired_lockout() {
        let mut lockout = AccountLockout::new();
        for _ in 0..5 {
            lockout.record_failure(100);
        }
        assert!(lockout.check(1001).is_ok());
        assert_eq!(lockout.failed_attempts(), 0);
    }

    #[test]
    fn success_resets_counter() {
        let mut lockout = AccountLockout::new();
        lockout.record_failure(100);
        lockout.record_failure(100);
        lockout.record_success();
        assert_eq!(lockout.failed_attempts(), 0);
        assert!(!lockout.is_locked(100));
    }

    #[test]
    fn custom_config() {
        let mut lockout = AccountLockout::with_config(3, 60);
        lockout.record_failure(100);
        lockout.record_failure(100);
        lockout.record_failure(100);
        assert!(lockout.is_locked(100));
        assert!(!lockout.is_locked(161)); // 60s lockout
    }
}
