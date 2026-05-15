//! Two-factor authentication recovery codes.
//!
//! Generates single-use backup codes that can be used to regain access
//! if the user loses their TOTP device. Codes are argon2-hashed before
//! storage, matching the spec's security requirements.

use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use rand::RngCore;

use crate::error::AuthError;

/// Number of recovery codes to generate.
const CODE_COUNT: usize = 10;

/// Bytes of randomness per recovery code.
const CODE_BYTES: usize = 5;

/// Generate a set of recovery codes.
///
/// Returns plaintext codes (to show the user once) and argon2-hashed
/// versions (for database storage).
///
/// # Errors
///
/// Returns [`AuthError::Internal`] if hashing fails.
pub fn generate_recovery_codes() -> Result<RecoveryCodeSet, AuthError> {
    let mut plaintext = Vec::with_capacity(CODE_COUNT);
    let mut hashed = Vec::with_capacity(CODE_COUNT);

    let argon2 = Argon2::default();

    for _ in 0..CODE_COUNT {
        let code = generate_one_code();
        let mut salt_bytes = [0u8; 16];
        rand::rng().fill_bytes(&mut salt_bytes);
        let salt = SaltString::encode_b64(&salt_bytes)
            .map_err(|e| AuthError::Internal(format!("salt encode: {e}")))?;
        let hash = argon2
            .hash_password(code.as_bytes(), &salt)
            .map_err(|e| AuthError::Internal(format!("argon2 hash: {e}")))?
            .to_string();

        plaintext.push(code);
        hashed.push(hash);
    }

    Ok(RecoveryCodeSet { plaintext, hashed })
}

/// Verify a plaintext recovery code against a list of hashed codes.
///
/// Returns the index of the matching hash if found, so the caller can
/// remove the used code from the database.
///
/// # Errors
///
/// Returns [`AuthError::InvalidCredentials`] if no hash matches.
pub fn verify_recovery_code(code: &str, hashed_codes: &[String]) -> Result<usize, AuthError> {
    let argon2 = Argon2::default();

    for (i, hash_str) in hashed_codes.iter().enumerate() {
        let parsed = argon2::PasswordHash::new(hash_str)
            .map_err(|e| AuthError::Internal(format!("invalid hash at index {i}: {e}")))?;

        if argon2.verify_password(code.as_bytes(), &parsed).is_ok() {
            return Ok(i);
        }
    }

    Err(AuthError::InvalidCredentials)
}

/// A set of recovery codes with both plaintext and hashed versions.
#[derive(Debug)]
pub struct RecoveryCodeSet {
    /// Plaintext codes to show the user once.
    pub plaintext: Vec<String>,
    /// Argon2-hashed codes for database storage.
    pub hashed: Vec<String>,
}

/// Generate a single recovery code as 10 hex characters (5 bytes).
fn generate_one_code() -> String {
    let mut bytes = [0u8; CODE_BYTES];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn generate_produces_correct_count() {
        let set = generate_recovery_codes().unwrap();
        assert_eq!(set.plaintext.len(), CODE_COUNT);
        assert_eq!(set.hashed.len(), CODE_COUNT);
    }

    #[test]
    fn codes_are_hex_and_unique() {
        let set = generate_recovery_codes().unwrap();
        let mut seen = std::collections::HashSet::new();
        for code in &set.plaintext {
            assert_eq!(code.len(), CODE_BYTES * 2);
            assert!(code.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(seen.insert(code.clone()), "duplicate code generated");
        }
    }

    #[test]
    fn hashed_codes_are_argon2_format() {
        let set = generate_recovery_codes().unwrap();
        for hash in &set.hashed {
            assert!(hash.starts_with("$argon2"));
        }
    }

    #[test]
    fn verify_accepts_valid_code() {
        let set = generate_recovery_codes().unwrap();
        let idx = verify_recovery_code(&set.plaintext[3], &set.hashed).unwrap();
        assert_eq!(idx, 3);
    }

    #[test]
    fn verify_rejects_wrong_code() {
        let set = generate_recovery_codes().unwrap();
        let result = verify_recovery_code("deadbeef01", &set.hashed);
        assert!(result.is_err());
    }

    #[test]
    fn verify_rejects_empty_list() {
        let result = verify_recovery_code("anycode", &[]);
        assert!(result.is_err());
    }

    #[test]
    fn verify_returns_correct_index() {
        let set = generate_recovery_codes().unwrap();
        for i in 0..CODE_COUNT {
            let idx = verify_recovery_code(&set.plaintext[i], &set.hashed).unwrap();
            assert_eq!(idx, i);
        }
    }
}
