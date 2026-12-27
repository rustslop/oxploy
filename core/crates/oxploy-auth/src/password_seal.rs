use argon2::Argon2;
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use rand::RngCore as _;

use crate::encryption::{decrypt, encrypt};
use crate::error::AuthError;

const SALT_BYTES: usize = 16;

/// Text encrypted under a password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordSealed {
    /// The salt of the key derivation, in base64.
    pub salt: String,
    /// The encrypted text.
    pub ciphertext: String,
}

fn key_of(password: &str, salt: &[u8]) -> Result<[u8; 32], AuthError> {
    let mut key = [0u8; 32];
    Argon2::default()
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| AuthError::Encryption { reason: format!("key derivation failed: {e}") })?;
    Ok(key)
}

/// Encrypt `plaintext` under `password`.
pub fn seal_with_password(password: &str, plaintext: &str) -> Result<PasswordSealed, AuthError> {
    let mut salt = [0u8; SALT_BYTES];
    rand::rng().fill_bytes(&mut salt);
    let key = key_of(password, &salt)?;
    Ok(PasswordSealed { salt: BASE64.encode(salt), ciphertext: encrypt(&key, plaintext)? })
}

/// Decrypt what [`seal_with_password`] made.
pub fn open_with_password(password: &str, sealed: &PasswordSealed) -> Result<String, AuthError> {
    let salt = BASE64
        .decode(&sealed.salt)
        .map_err(|e| AuthError::Encryption { reason: format!("the salt is not base64: {e}") })?;
    let key = key_of(password, &salt)?;
    decrypt(&key, &sealed.ciphertext)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn only_the_password_opens_it() {
        let sealed = seal_with_password("correct horse", "TOKEN=abc").unwrap();
        assert!(!sealed.ciphertext.contains("TOKEN"));
        assert_eq!(open_with_password("correct horse", &sealed).unwrap(), "TOKEN=abc");
        assert!(open_with_password("wrong horse", &sealed).is_err());
    }
}
