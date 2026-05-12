//! Two-factor authentication challenge flow.
//!
//! After a successful password check, if the user has TOTP enabled the
//! login handler returns `{ mfa_required: true }` instead of a session.
//! The client then calls the challenge endpoint with either a TOTP code
//! or a recovery code to complete authentication.

use crate::error::AuthError;
use crate::recovery::verify_recovery_code;
use crate::totp::verify_totp;

/// Result of the initial password check. If MFA is required the caller
/// must store the `ChallengeState` and issue a challenge.
#[derive(Debug, Clone)]
pub enum AuthStep {
    /// No 2FA configured — proceed directly to session creation.
    Success,
    /// 2FA is enabled — the client must provide a TOTP or recovery code.
    MfaRequired(ChallengeState),
}

/// Intermediate state for a pending 2FA challenge.
///
/// Created after password verification succeeds but before the session
/// is issued. Must be stored server-side (e.g., in a short-lived cache
/// keyed by a challenge token) and consumed exactly once.
#[derive(Debug, Clone)]
pub struct ChallengeState {
    /// The user ID that passed password verification.
    pub user_id: String,
    /// The user's TOTP secret (base32-encoded).
    pub totp_secret: String,
    /// Argon2-hashed recovery codes remaining for the user.
    pub recovery_codes: Vec<String>,
    /// Monotonically increasing challenge ID for replay protection.
    pub challenge_id: u64,
}

/// Verify a 2FA challenge response.
///
/// Accepts either a TOTP code (verified against the secret) or a recovery
/// code (verified against the hashed list). If a recovery code is used,
/// its index is returned so the caller can remove it from storage.
///
/// # Errors
///
/// - [`AuthError::InvalidCredentials`] if neither TOTP nor recovery code matches.
/// - [`AuthError::Internal`] if the recovery code hashes are malformed.
pub fn verify_challenge(
    state: &ChallengeState,
    response: &ChallengeResponse,
) -> Result<ChallengeOutcome, AuthError> {
    match response {
        ChallengeResponse::TotpCode(code) => {
            if verify_totp(&state.totp_secret, code).map_err(|e| AuthError::Internal(e.to_string()))? {
                Ok(ChallengeOutcome::Verified)
            } else {
                Err(AuthError::InvalidCredentials)
            }
        }
        ChallengeResponse::RecoveryCode(code) => {
            let idx = verify_recovery_code(code, &state.recovery_codes)?;
            Ok(ChallengeOutcome::VerifiedWithRecoveryCode(idx))
        }
    }
}

/// The response from the client to a 2FA challenge.
#[derive(Debug, Clone)]
pub enum ChallengeResponse {
    /// A 6-digit TOTP code from the authenticator app.
    TotpCode(String),
    /// A single-use recovery code.
    RecoveryCode(String),
}

/// Outcome of a successful 2FA challenge verification.
#[derive(Debug, Clone, Copy)]
pub enum ChallengeOutcome {
    /// 2FA verified via TOTP code.
    Verified,
    /// 2FA verified via recovery code; the index of the consumed code
    /// is returned so it can be removed from storage.
    VerifiedWithRecoveryCode(usize),
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::totp::generate_secret;

    #[test]
    fn wrong_totp_code_fails() {
        let state = ChallengeState {
            user_id: "user-1".into(),
            totp_secret: generate_secret().unwrap(),
            recovery_codes: vec![],
            challenge_id: 1,
        };

        let result = verify_challenge(&state, &ChallengeResponse::TotpCode("000000".into()));
        assert!(result.is_err());
    }

    #[test]
    fn recovery_code_validates() {
        let codes = crate::recovery::generate_recovery_codes().unwrap();
        let state = ChallengeState {
            user_id: "user-1".into(),
            totp_secret: generate_secret().unwrap(),
            recovery_codes: codes.hashed,
            challenge_id: 1,
        };

        let result = verify_challenge(
            &state,
            &ChallengeResponse::RecoveryCode(codes.plaintext[5].clone()),
        );
        assert!(result.is_ok());
        assert!(matches!(result.unwrap(), ChallengeOutcome::VerifiedWithRecoveryCode(5)));
    }

    #[test]
    fn wrong_recovery_code_fails() {
        let codes = crate::recovery::generate_recovery_codes().unwrap();
        let state = ChallengeState {
            user_id: "user-1".into(),
            totp_secret: generate_secret().unwrap(),
            recovery_codes: codes.hashed,
            challenge_id: 1,
        };

        let result = verify_challenge(
            &state,
            &ChallengeResponse::RecoveryCode("deadbeef01".into()),
        );
        assert!(result.is_err());
    }
}
