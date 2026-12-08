//! The codes of a CLI sign-in approved in a browser (IAM-036).
//!
//! The CLI holds a device code that nobody else sees, and shows a short user
//! code to type or follow into a signed-in browser. Only the SHA-256 of the
//! device code is stored.

use ring::digest;

use crate::error::AuthError;

/// Bytes of randomness in a device code.
const DEVICE_CODE_BYTES: usize = 32;

/// Characters in a user code, before the dash.
const USER_CODE_LEN: usize = 8;

/// The alphabet of a user code: no `0`, `O`, `1` or `I`, which are read wrong.
const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// Make a device code.
///
/// # Errors
///
/// Returns [`AuthError::ApiKeyGeneration`] if the random bytes cannot be made.
pub fn generate_device_code() -> Result<String, AuthError> {
    use base64::Engine;
    use rand::RngCore;

    let mut bytes = vec![0u8; DEVICE_CODE_BYTES];
    rand::rng().fill_bytes(&mut bytes);
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&bytes))
}

/// The SHA-256 of a device code, as a hex string, for storage.
#[must_use]
pub fn hash_device_code(code: &str) -> String {
    hex::encode(digest::digest(&digest::SHA256, code.as_bytes()))
}

/// Make a user code: eight characters with a dash in the middle.
///
/// # Errors
///
/// Returns [`AuthError::ApiKeyGeneration`] if the random bytes cannot be made.
pub fn generate_user_code() -> Result<String, AuthError> {
    use rand::Rng;

    let mut rng = rand::rng();
    let mut out = String::with_capacity(USER_CODE_LEN + 1);
    for index in 0..USER_CODE_LEN {
        if index == USER_CODE_LEN / 2 {
            out.push('-');
        }
        let pick = rng.random_range(0..ALPHABET.len());
        out.push(char::from(ALPHABET[pick]));
    }
    Ok(out)
}

/// A user code as it is shown: the eight characters with a dash in the middle.
#[must_use]
pub fn format_user_code(normalized: &str) -> String {
    match normalized.char_indices().find(|(index, _)| *index == 4) {
        Some((index, _)) => format!("{}-{}", &normalized[..index], &normalized[index..]),
        None => normalized.to_owned(),
    }
}

/// A user code as typed, reduced to what is looked up: upper case, with the
/// dash and the spaces left out.
#[must_use]
pub fn normalize_user_code(raw: &str) -> String {
    raw.chars().filter(|c| *c != '-' && !c.is_whitespace()).flat_map(char::to_uppercase).collect()
}
