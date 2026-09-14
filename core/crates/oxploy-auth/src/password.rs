//! Password hashing and verification using Argon2id.
//!
//! Uses the Argon2id algorithm with OWASP-recommended parameters for
//! secure password storage. All errors are handled gracefully without
//! panicking.
//!
//! J-38 (run 6): the former file-level `#![allow(clippy::expect_used,
//! clippy::redundant_closure)]` is scoped down to the single reasoned
//! `expect` in [`argon2_config`] — the crate-wide deny stays enforceable
//! everywhere else in this module.

use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{
        Error as HashError, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
        rand_core::OsRng,
    },
};

use crate::error::AuthError;

/// Length of the random salt embedded in the PHC hash (documented for reference).
const _SALT_LENGTH: usize = 16;

/// Argon2id parameters following OWASP recommendations.
///
/// - m=19456 KiB (19 MiB)
/// - t=2 iterations
/// - p=1 parallelism
/// - Version: 0x13 (RFC 9106)
// The expect guards a compile-time-constant `Params::new` call: the OWASP
// parameters above are valid by construction (m/t/p within range, output
// length 32), so a panic here can only mean the argon2 crate contract broke.
#[expect(clippy::expect_used, reason = "static OWASP params are valid by construction")]
fn argon2_config() -> Argon2<'static> {
    let params = Params::new(19456, 2, 1, Some(32)).expect("OWASP Argon2id params are valid");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Hash a plaintext password using Argon2id.
///
/// Generates a random salt and returns the PHC-formatted hash string
/// suitable for storage in a database.
///
/// # Errors
///
/// Returns [`AuthError::PasswordHashing`] if the hashing operation fails.
pub fn hash_password(password: &str) -> Result<String, AuthError> {
    let salt = SaltString::generate(&mut OsRng);
    let argon2 = argon2_config();

    let hash = argon2
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| AuthError::PasswordHashing { reason: e.to_string() })?;

    Ok(hash.to_string())
}

/// Verify a plaintext password against a stored Argon2id hash.
///
/// Returns `Ok(true)` if the password matches, `Ok(false)` if it doesn't.
/// Returns an error only if the hash format is invalid or verification
/// encounters an unexpected failure.
///
/// # Errors
///
/// Returns [`AuthError::PasswordVerification`] if the stored hash is malformed
/// or if the verification process encounters an internal error.
pub fn verify_password(password: &str, hash: &str) -> Result<bool, AuthError> {
    let parsed_hash = PasswordHash::new(hash).map_err(|e| AuthError::PasswordVerification {
        reason: format!("invalid hash format: {e}"),
    })?;

    let argon2 = argon2_config();

    match argon2.verify_password(password.as_bytes(), &parsed_hash) {
        Ok(()) => Ok(true),
        Err(HashError::Password) => Ok(false),
        Err(e) => {
            Err(AuthError::PasswordVerification { reason: format!("verification failed: {e}") })
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn test_hash_and_verify_password() {
        let password = "secure_password_123!";
        let hash = hash_password(password).map_err(|e| e.to_string()).unwrap();

        let result = verify_password(password, &hash).map_err(|e| e.to_string());
        assert!(result.is_ok());
        assert!(result.unwrap());
    }

    #[test]
    fn test_wrong_password() {
        let password = "correct_password";
        let hash = hash_password(password).map_err(|e| e.to_string()).unwrap();

        let result = verify_password("wrong_password", &hash).map_err(|e| e.to_string());
        assert!(result.is_ok());
        assert!(!result.unwrap());
    }

    #[test]
    fn test_empty_password() {
        let password = "";
        let hash = hash_password(password).map_err(|e| e.to_string()).unwrap();

        let result = verify_password("", &hash).map_err(|e| e.to_string());
        assert!(result.is_ok());
        assert!(result.unwrap());
    }

    #[test]
    fn test_invalid_hash_format() {
        let result = verify_password("password", "not-a-valid-hash");
        assert!(result.is_err());
    }

    #[test]
    fn test_hash_is_deterministic_in_format() {
        let password = "test_password";
        let hash1 = hash_password(password).map_err(|e| e.to_string()).unwrap();
        let hash2 = hash_password(password).map_err(|e| e.to_string()).unwrap();

        // Different hashes due to random salt
        assert_ne!(hash1, hash2);

        // Both should verify correctly
        assert!(verify_password(password, &hash1).unwrap());
        assert!(verify_password(password, &hash2).unwrap());
    }

    #[test]
    fn test_unicode_password() {
        let password = "пароль-密码-🔑";
        let hash = hash_password(password).map_err(|e| e.to_string()).unwrap();

        let result = verify_password(password, &hash).map_err(|e| e.to_string());
        assert!(result.is_ok());
        assert!(result.unwrap());
    }
}
