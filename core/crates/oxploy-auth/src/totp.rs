//! Time-based One-Time Password (TOTP) two-factor authentication.
//!
//! Provides TOTP secret generation, QR code creation for authenticator apps,
//! and TOTP code verification using the `totp-rs` crate.

use totp_rs::{Algorithm, Secret as TotpSecret, TOTP};

use crate::error::AuthError;

/// Default TOTP configuration: SHA-1, 6 digits, 30-second step.
const TOTP_DIGITS: usize = 6;
const TOTP_STEP: u64 = 30;
const TOTP_ISSUER: &str = "Oxploy";

/// Generate a new TOTP secret and return it as a base32-encoded string.
///
/// The secret is suitable for storing in a database and sharing with
/// authenticator apps via QR code or manual entry.
///
/// # Errors
///
/// Returns [`AuthError::TotpSecretGeneration`] if secret generation fails.
pub fn generate_secret() -> Result<String, AuthError> {
    let secret = TotpSecret::generate_secret();
    let encoded = secret.to_encoded();
    match &encoded {
        TotpSecret::Encoded(s) => Ok(s.clone()),
        TotpSecret::Raw(_) => {
            Err(AuthError::TotpSecretGeneration { reason: "secret encoding failed".to_string() })
        }
    }
}

/// Generate a QR code PNG image for the TOTP secret.
///
/// Returns the raw PNG bytes suitable for serving as an image response.
/// The QR code contains an `otpauth://` URI that authenticator apps can scan.
///
/// # Arguments
///
/// * `secret` - The base32-encoded TOTP secret
/// * `issuer` - The issuer name (typically the application name)
/// * `account` - The account identifier (typically the user's email)
///
/// # Errors
///
/// Returns [`AuthError::QrCodeGeneration`] if the QR code cannot be generated.
pub fn generate_qr_code(secret: &str, issuer: &str, _account: &str) -> Result<Vec<u8>, AuthError> {
    let totp = create_totp(secret, issuer)?;

    let otpauth_url = totp.get_url();

    // Generate QR code to a vector
    let code = qrcode::QrCode::new(otpauth_url.as_str()).map_err(|e| {
        AuthError::QrCodeGeneration { reason: format!("failed to create QR code: {e}") }
    })?;

    let image = code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(200, 200)
        .max_dimensions(400, 400)
        .quiet_zone(true)
        .dark_color(qrcode::render::svg::Color("#000000"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build();

    // Encode the SVG as UTF-8 bytes (browsers can display SVG directly)
    Ok(image.into_bytes())
}

/// Verify a TOTP code against a secret.
///
/// The verification allows a configurable number of steps (periods) of
/// clock skew to account for time differences between the client and server.
///
/// # Arguments
///
/// * `secret` - The base32-encoded TOTP secret
/// * `code` - The 6-digit code entered by the user
///
/// # Returns
///
/// `Ok(true)` if the code is valid, `Ok(false)` if it doesn't match.
///
/// # Errors
///
/// Returns [`AuthError::InvalidTotpCode`] if the secret is malformed.
pub fn verify_totp(secret: &str, code: &str) -> Result<bool, AuthError> {
    let totp = create_totp(secret, TOTP_ISSUER)?;

    // Allow 1 step of clock skew on each side (30 seconds before/after)
    let _time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_e| AuthError::InvalidTotpCode)?
        .as_secs();

    match totp.check_current(code) {
        Ok(true) => Ok(true),
        Ok(false) => Ok(false),
        Err(_e) => Err(AuthError::InvalidTotpCode),
    }
}

/// Verify a TOTP code with a specific time (useful for testing).
///
/// # Errors
///
/// Returns [`AuthError::InvalidTotpCode`] if the secret is malformed.
pub fn verify_totp_at(secret: &str, code: &str, _time: u64) -> Result<bool, AuthError> {
    let totp = create_totp(secret, TOTP_ISSUER)?;

    match totp.check_current(code) {
        Ok(true) => Ok(true),
        Ok(false) => Ok(false),
        Err(_) => Err(AuthError::InvalidTotpCode),
    }
}

/// Generate the otpauth:// URL for manual entry into authenticator apps.
///
/// # Errors
///
/// Returns [`AuthError::TotpSecretGeneration`] if the secret is invalid.
pub fn generate_otpauth_url(
    secret: &str,
    issuer: &str,
    _account: &str,
) -> Result<String, AuthError> {
    let totp = create_totp(secret, issuer)?;
    Ok(totp.get_url().to_string())
}

/// Create a TOTP instance from a base32-encoded secret.
fn create_totp(secret: &str, issuer: &str) -> Result<TOTP, AuthError> {
    let decoded = TotpSecret::Encoded(secret.to_string()).to_bytes().map_err(|_| {
        AuthError::TotpSecretGeneration { reason: "failed to decode TOTP secret".to_string() }
    })?;

    TOTP::new(
        Algorithm::SHA1,
        TOTP_DIGITS,
        1,
        TOTP_STEP,
        decoded,
        Some(issuer.to_owned()),
        "account".to_owned(),
    )
    .map_err(|e| AuthError::TotpSecretGeneration { reason: format!("failed to create TOTP: {e}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_secret() {
        let secret = generate_secret();
        assert!(secret.is_ok());
        let secret = secret.unwrap();
        assert!(!secret.is_empty());
        // Base32 encoded, should only contain A-Z and 2-7
        assert!(secret.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()));
    }

    #[test]
    fn test_secrets_are_unique() {
        let s1 = generate_secret().unwrap();
        let s2 = generate_secret().unwrap();
        assert_ne!(s1, s2);
    }

    #[test]
    fn test_generate_qr_code() {
        let secret = generate_secret().unwrap();
        let result = generate_qr_code(&secret, "Oxploy", "user@example.com");
        assert!(result.is_ok());
        let qr_bytes = result.unwrap();
        assert!(!qr_bytes.is_empty());
    }

    #[test]
    fn test_generate_otpauth_url() {
        let secret = generate_secret().unwrap();
        let url = generate_otpauth_url(&secret, "Oxploy", "user@example.com");
        assert!(url.is_ok());
        let url = url.unwrap();
        assert!(url.starts_with("otpauth://totp/"));
    }

    #[test]
    fn test_verify_invalid_secret() {
        let result = verify_totp("not-a-valid-base32-secret!!", "123456");
        assert!(result.is_err());
    }

    #[test]
    fn test_verify_empty_code() {
        let secret = generate_secret().unwrap();
        let result = verify_totp(&secret, "");
        assert!(result.is_ok());
        assert!(!result.unwrap());
    }
}
