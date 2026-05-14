//! Encryption helpers for secrets at rest.
//!
//! Wraps the `oxploy_auth` AES-256-GCM primitives with graceful degradation:
//! if `OXPLOY_DATA_KEY` is not set, fields are stored as plaintext.
//! All encryption/decryption is marked with a `enc:` prefix so the code can
//! distinguish encrypted from plaintext values.

use oxploy_auth::{decrypt, encrypt};

/// Prefix prepended to every encrypted value.
const ENC_PREFIX: &str = "enc:";

/// Encrypt a field value. Returns plaintext unchanged if no key is provided.
///
/// # Errors
///
/// Returns an error if encryption fails (invalid key, etc).
pub fn encrypt_value(
    key: Option<&Vec<u8>>,
    plaintext: &str,
) -> Result<String, oxploy_auth::AuthError> {
    let Some(k) = key else {
        return Ok(plaintext.to_owned());
    };
    let ciphertext = encrypt(k, plaintext)?;
    Ok(format!("{ENC_PREFIX}{ciphertext}"))
}

/// Decrypt a field value. Passes through plaintext unchanged.
///
/// If the value starts with `enc:`, it is decrypted. Otherwise it is returned
/// as-is (supports gradual migration from plaintext to encrypted).
///
/// # Errors
///
/// Returns an error if decryption fails (wrong key, corrupted ciphertext).
pub fn decrypt_value(key: Option<&Vec<u8>>, value: &str) -> Result<String, oxploy_auth::AuthError> {
    let Some(ciphertext) = value.strip_prefix(ENC_PREFIX) else {
        return Ok(value.to_owned());
    };
    let Some(k) = key else {
        return Ok(value.to_owned());
    };
    decrypt(k, ciphertext)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxploy_auth::generate_key;

    #[test]
    fn roundtrip() {
        let hex = generate_key();
        let key = oxploy_auth::parse_key(&hex).unwrap();
        let encrypted = encrypt_value(Some(&key), "hello world").unwrap();
        assert!(encrypted.starts_with(ENC_PREFIX));
        let decrypted = decrypt_value(Some(&key), &encrypted).unwrap();
        assert_eq!(decrypted, "hello world");
    }

    #[test]
    fn no_key_passes_through() {
        let encrypted = encrypt_value(None, "plaintext").unwrap();
        assert_eq!(encrypted, "plaintext");
        let decrypted = decrypt_value(None, "plaintext").unwrap();
        assert_eq!(decrypted, "plaintext");
    }

    #[test]
    fn plaintext_without_prefix_passes_through() {
        let hex = generate_key();
        let key = oxploy_auth::parse_key(&hex).unwrap();
        let result = decrypt_value(Some(&key), "not-encrypted").unwrap();
        assert_eq!(result, "not-encrypted");
    }
}
