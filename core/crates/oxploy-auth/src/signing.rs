//! Ed25519 signing of what one instance hands to another (SRV-022, P11.S09).
//!
//! An instance keeps one key pair. What it sends to another instance is
//! signed with the private half, and the public half travels beside the
//! signature, so that the other instance can check it and keep the key.

use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use ring::signature::KeyPair as _;
use ring::{rand, signature};

use crate::error::AuthError;

fn refused(reason: impl std::fmt::Display) -> AuthError {
    AuthError::Encryption { reason: reason.to_string() }
}

/// The signing key pair of an instance.
pub struct SigningKey {
    key: signature::Ed25519KeyPair,
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SigningKey")
    }
}

impl SigningKey {
    /// Make a key pair, and return its private half as PKCS#8 bytes.
    ///
    /// # Errors
    ///
    /// When the system's source of random bytes cannot be read.
    pub fn generate() -> Result<Vec<u8>, AuthError> {
        signature::Ed25519KeyPair::generate_pkcs8(&rand::SystemRandom::new())
            .map(|document| document.as_ref().to_vec())
            .map_err(|_| refused("a signing key could not be made"))
    }

    /// The key pair of a private half, as [`Self::generate`] returned it.
    ///
    /// # Errors
    ///
    /// When the bytes are not an Ed25519 key in PKCS#8.
    pub fn from_pkcs8(pkcs8: &[u8]) -> Result<Self, AuthError> {
        signature::Ed25519KeyPair::from_pkcs8(pkcs8)
            .map(|key| Self { key })
            .map_err(|_| refused("the stored signing key cannot be read"))
    }

    /// The public half, base64.
    #[must_use]
    pub fn public_key(&self) -> String {
        BASE64.encode(self.key.public_key().as_ref())
    }

    /// Sign `message`, and return the signature base64.
    #[must_use]
    pub fn sign(&self, message: &[u8]) -> String {
        BASE64.encode(self.key.sign(message).as_ref())
    }
}

/// Whether `signature`, base64, is the signature of `message` by the key
/// `public_key`, base64.
///
/// # Errors
///
/// When either is not base64, or the key is not an Ed25519 public key.
pub fn verify_signature(
    public_key: &str,
    message: &[u8],
    signature: &str,
) -> Result<bool, AuthError> {
    let key = BASE64.decode(public_key).map_err(|_| refused("the signing key is not base64"))?;
    let signed = BASE64.decode(signature).map_err(|_| refused("the signature is not base64"))?;
    let key = ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key);
    Ok(key.verify(message, &signed).is_ok())
}
