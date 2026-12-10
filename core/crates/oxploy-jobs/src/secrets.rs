//! Secret-at-rest encryption and decryption for job workers.
//!
//! Mirrors the `enc:`-prefix semantics of `oxploy-api::crypto` so job
//! workers (backup scheduler, restore, a cascade that gives a compose its
//! magic variables) can read and write stored S3 / database / env
//! credentials without depending on the API crate. The key is read from
//! `OXPLOY_DATA_KEY` (hex-encoded 32 bytes) on each use, so live key
//! rotation is picked up without a restart.
//!
//! Maps to: dokploy/packages/server/src/utils/encryption.ts (decrypt path)

const ENC_PREFIX: &str = "enc:";

/// Environment variable holding the hex-encoded AES-256 key.
const DATA_KEY_ENV: &str = "OXPLOY_DATA_KEY";

/// Decrypt a stored field value using the key from `OXPLOY_DATA_KEY`.
///
/// Values without the `enc:` prefix are returned unchanged (gradual
/// migration from plaintext). When no key is configured, `enc:`-prefixed
/// ciphertext cannot be decrypted and an error is returned — callers
/// should treat that as a configuration problem, not a data problem.
///
/// # Errors
///
/// Returns the underlying [`oxploy_auth::AuthError`] when the key is
/// missing/invalid or the ciphertext cannot be decrypted.
pub fn decrypt_stored(value: &str) -> Result<String, oxploy_auth::AuthError> {
    if !value.starts_with(ENC_PREFIX) {
        return Ok(value.to_owned());
    }
    let hex = std::env::var(DATA_KEY_ENV).unwrap_or_default();
    if hex.is_empty() {
        return Err(oxploy_auth::AuthError::Encryption {
            reason: format!("{DATA_KEY_ENV} is not set; cannot decrypt stored secret"),
        });
    }
    let key = oxploy_auth::parse_key(&hex)?;
    decrypt_stored_with(&key, value)
}

/// The data key of the process, when `OXPLOY_DATA_KEY` holds a usable one:
/// 32 bytes in hex. `None` when it is unset or malformed, as the API then
/// stores its secrets unsealed.
#[must_use]
pub fn data_key() -> Option<Vec<u8>> {
    let hex = std::env::var(DATA_KEY_ENV).unwrap_or_default();
    if hex.is_empty() {
        return None;
    }
    oxploy_auth::parse_key(&hex).ok().filter(|key| key.len() == 32)
}

/// Decrypt a stored field value with the key given, where the caller holds
/// the data key itself instead of reading it from `OXPLOY_DATA_KEY`: the API
/// keeps the key of its state.
///
/// Values without the `enc:` prefix are returned unchanged.
///
/// # Errors
///
/// Returns the underlying [`oxploy_auth::AuthError`] when the ciphertext
/// cannot be decrypted with `key`.
pub fn decrypt_stored_with(key: &[u8], value: &str) -> Result<String, oxploy_auth::AuthError> {
    let Some(ciphertext) = value.strip_prefix(ENC_PREFIX) else {
        return Ok(value.to_owned());
    };
    oxploy_auth::decrypt(key, ciphertext)
}

/// Encrypt a value before it is stored, using the key from `OXPLOY_DATA_KEY`,
/// as the API's `encrypt_value` does: with no key configured the value is
/// stored as it is, and with one as `enc:` and the ciphertext.
///
/// # Errors
///
/// Returns the underlying [`oxploy_auth::AuthError`] when the key does not
/// parse or the value cannot be encrypted.
pub fn encrypt_stored(value: &str) -> Result<String, oxploy_auth::AuthError> {
    let hex = std::env::var(DATA_KEY_ENV).unwrap_or_default();
    if hex.is_empty() {
        return Ok(value.to_owned());
    }
    let key = oxploy_auth::parse_key(&hex)?;
    let ciphertext = oxploy_auth::encrypt(&key, value)?;
    Ok(format!("{ENC_PREFIX}{ciphertext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plaintext_passes_through() {
        assert_eq!(decrypt_stored("plain").unwrap_or_default(), "plain");
    }

    // The `enc:`-prefix + missing-key paths are not unit-tested: asserting
    // them requires mutating process-global env vars, which is `unsafe` in
    // edition 2024 and denied crate-wide (`unsafe_code`). The round-trip is
    // covered by oxploy-auth's own encrypt/decrypt tests.
}
