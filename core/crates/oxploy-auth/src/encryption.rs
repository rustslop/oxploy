//! Maps to: dokploy/packages/server/src/utils/encryption.ts
//!
//! AES-256-GCM encryption for secrets at rest.
//!
//! Uses the `OXPLOY_DATA_KEY` environment variable (hex-encoded 32-byte key)
//! to encrypt/decrypt sensitive data like TOTP secrets and OAuth tokens.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use rand::Rng;

use crate::error::AuthError;

/// Nonce size for AES-256-GCM (12 bytes).
const NONCE_SIZE: usize = 12;

/// Encrypt plaintext using AES-256-GCM.
///
/// Returns a base64-encoded string containing the nonce + ciphertext.
///
/// # Errors
///
/// Returns [`AuthError::Encryption`] if the key is invalid or encryption fails.
pub fn encrypt(key: &[u8], plaintext: &str) -> Result<String, AuthError> {
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let nonce_bytes: [u8; NONCE_SIZE] = rand::rng().random();
    let nonce = Nonce::from_slice(&nonce_bytes);

    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|e| AuthError::Encryption { reason: format!("encryption failed: {e}") })?;

    // Prepend nonce to ciphertext
    let mut combined = Vec::with_capacity(NONCE_SIZE + ciphertext.len());
    combined.extend_from_slice(&nonce_bytes);
    combined.extend_from_slice(&ciphertext);

    Ok(BASE64.encode(&combined))
}

/// Decrypt a base64-encoded nonce+ciphertext using AES-256-GCM.
///
/// # Errors
///
/// Returns [`AuthError::Encryption`] if the key is invalid or decryption fails.
pub fn decrypt(key: &[u8], encoded: &str) -> Result<String, AuthError> {
    let combined = BASE64
        .decode(encoded)
        .map_err(|e| AuthError::Encryption { reason: format!("base64 decode failed: {e}") })?;

    if combined.len() < NONCE_SIZE + 1 {
        return Err(AuthError::Encryption {
            reason: "ciphertext too short".to_string(),
        });
    }

    let (nonce_bytes, ciphertext) = combined.split_at(NONCE_SIZE);
    let nonce = Nonce::from_slice(nonce_bytes);

    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let plaintext = cipher
        .decrypt(nonce, ciphertext)
        .map_err(|e| AuthError::Encryption { reason: format!("decryption failed: {e}") })?;

    String::from_utf8(plaintext)
        .map_err(|e| AuthError::Encryption { reason: format!("utf8 decode failed: {e}") })
}

/// Generate a random 32-byte encryption key as hex string.
#[must_use]
pub fn generate_key() -> String {
    let key: [u8; 32] = rand::rng().random();
    hex::encode(key)
}

/// Parse a hex-encoded key string into bytes.
///
/// # Errors
///
/// Returns [`AuthError::Encryption`] if the hex string is invalid or wrong length.
pub fn parse_key(hex_key: &str) -> Result<Vec<u8>, AuthError> {
    hex::decode(hex_key).map_err(|e| AuthError::Encryption {
        reason: format!("invalid key hex: {e}"),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    fn test_key() -> Vec<u8> {
        let key = [42u8; 32];
        key.to_vec()
    }

    #[test]
    fn encrypt_decrypt_roundtrip() {
        let key = test_key();
        let plaintext = "hello world secret";
        let encrypted = encrypt(&key, plaintext).unwrap();
        let decrypted = decrypt(&key, &encrypted).unwrap();
        assert_eq!(decrypted, plaintext);
    }

    #[test]
    fn encrypt_produces_different_ciphertexts() {
        let key = test_key();
        let plaintext = "same input";
        let e1 = encrypt(&key, plaintext).unwrap();
        let e2 = encrypt(&key, plaintext).unwrap();
        assert_ne!(e1, e2); // different nonces
    }

    #[test]
    fn decrypt_with_wrong_key_fails() {
        let key = test_key();
        let wrong_key = [99u8; 32].to_vec();
        let encrypted = encrypt(&key, "secret").unwrap();
        assert!(decrypt(&wrong_key, &encrypted).is_err());
    }

    #[test]
    fn decrypt_garbage_fails() {
        let key = test_key();
        assert!(decrypt(&key, "not-base64!!!").is_err());
    }

    #[test]
    fn generate_key_is_32_bytes() {
        let hex = generate_key();
        let bytes = hex::decode(&hex).unwrap();
        assert_eq!(bytes.len(), 32);
    }

    #[test]
    fn parse_key_valid() {
        let hex = generate_key();
        let key = parse_key(&hex);
        assert!(key.is_ok());
        assert_eq!(key.unwrap().len(), 32);
    }

    #[test]
    fn parse_key_invalid_hex() {
        assert!(parse_key("zzzz").is_err());
    }

    #[test]
    fn encrypt_decrypt_unicode() {
        let key = test_key();
        let plaintext = "日本語テスト 🔑";
        let encrypted = encrypt(&key, plaintext).unwrap();
        let decrypted = decrypt(&key, &encrypted).unwrap();
        assert_eq!(decrypted, plaintext);
    }
}
