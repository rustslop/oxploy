//! The first-run setup token (IAM-037).
//!
//! A fresh panel makes one token, shows it once, and lets only whoever holds
//! it create the first administrator. Only its SHA-256 is stored.

use ring::digest;

use crate::error::AuthError;

/// The alphabet of a token: no `0`, `O`, `1` or `I`, which are read wrong.
const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// Groups in a token.
const GROUPS: usize = 4;

/// Characters in a group.
const GROUP_LEN: usize = 6;

/// A token as it is shown and typed: four groups of six, with dashes.
///
/// # Errors
///
/// Returns [`AuthError::ApiKeyGeneration`] if the random bytes cannot be made.
pub fn generate_setup_token() -> Result<String, AuthError> {
    use rand::Rng;

    let mut rng = rand::rng();
    let mut out = String::with_capacity(GROUPS * (GROUP_LEN + 1));
    for group in 0..GROUPS {
        if group > 0 {
            out.push('-');
        }
        for _ in 0..GROUP_LEN {
            let index = rng.random_range(0..ALPHABET.len());
            out.push(char::from(ALPHABET[index]));
        }
    }
    Ok(out)
}

/// A token as typed, reduced to what is stored the hash of: upper case, with
/// the dashes and spaces left out.
#[must_use]
pub fn normalize_setup_token(raw: &str) -> String {
    raw.chars().filter(|c| *c != '-' && !c.is_whitespace()).flat_map(char::to_uppercase).collect()
}

/// The SHA-256 of a token, as a hex string, for storage.
#[must_use]
pub fn hash_setup_token(raw: &str) -> String {
    hex::encode(digest::digest(&digest::SHA256, normalize_setup_token(raw).as_bytes()))
}

/// Whether a token as typed is one this module makes: wrong lengths are
/// refused before a hash is computed.
#[must_use]
pub fn is_setup_token_shaped(raw: &str) -> bool {
    normalize_setup_token(raw).len() == GROUPS * GROUP_LEN
}
