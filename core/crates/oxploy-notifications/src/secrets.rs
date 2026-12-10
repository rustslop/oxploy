//! Opening the credentials a notification channel stored sealed (P15.S03).
//!
//! The API seals a channel's credential with the data key of its state
//! before it is stored (`enc:` and the ciphertext, as `oxploy_api::crypto`
//! seals). This crate holds no state, so the fan-out opens a stored
//! credential with the key the process runs with, read from
//! `OXPLOY_DATA_KEY` on each use — the same key the API resolved at
//! startup, so live rotation is picked up without a restart.
//!
//! A value with no `enc:` prefix is returned as it is: a credential stored
//! before the sealing, in the clear, keeps working. A sealed value that no
//! key here can open is a configuration error for its channel and is never
//! handed on sealed: the ciphertext is not the credential.

use crate::error::NotificationError;

/// The prefix of a value sealed with the data key.
const ENC_PREFIX: &str = "enc:";

/// Environment variable holding the hex-encoded AES-256 data key.
const DATA_KEY_ENV: &str = "OXPLOY_DATA_KEY";

/// Open a stored credential of `channel` with the process data key.
///
/// # Errors
///
/// Returns [`NotificationError::Config`] when the value is sealed and
/// `OXPLOY_DATA_KEY` is unset or malformed, or the sealed value cannot be
/// opened with it. The error holds no credential.
pub fn open(channel: &'static str, value: &str) -> Result<String, NotificationError> {
    if !value.starts_with(ENC_PREFIX) {
        return Ok(value.to_owned());
    }
    let hex = std::env::var(DATA_KEY_ENV).unwrap_or_default();
    if hex.is_empty() {
        return Err(NotificationError::config(
            channel,
            format!(
                "its credential is stored sealed but {DATA_KEY_ENV} is not set, so it cannot \
                 be read back"
            ),
        ));
    }
    let key = oxploy_auth::parse_key(&hex).map_err(|error| {
        NotificationError::config(
            channel,
            format!(
                "its credential cannot be read back: {DATA_KEY_ENV} is not a usable key: {error}"
            ),
        )
    })?;
    open_with(Some(&key), channel, value)
}

/// Open a stored credential of `channel` with `key`, for a caller that
/// holds the data key itself instead of reading it from the process
/// environment.
///
/// A value with no `enc:` prefix is returned as it is, with or without a
/// key.
///
/// # Errors
///
/// Returns [`NotificationError::Config`] when the value is sealed and
/// `key` is [`None`], or the sealed value cannot be opened with it. The
/// error holds no credential.
pub fn open_with(
    key: Option<&[u8]>,
    channel: &'static str,
    value: &str,
) -> Result<String, NotificationError> {
    let Some(ciphertext) = value.strip_prefix(ENC_PREFIX) else {
        return Ok(value.to_owned());
    };
    let Some(key) = key else {
        return Err(NotificationError::config(
            channel,
            format!(
                "its credential is stored sealed but {DATA_KEY_ENV} is not set, so it cannot \
                 be read back"
            ),
        ));
    };
    oxploy_auth::decrypt(key, ciphertext).map_err(|error| {
        NotificationError::config(
            channel,
            format!("its stored credential cannot be read back: {error}"),
        )
    })
}

/// Open an optional stored credential of `channel` with the process data
/// key: [`None`] stays [`None`].
///
/// # Errors
///
/// As [`open`].
pub fn open_option(
    channel: &'static str,
    value: &Option<String>,
) -> Result<Option<String>, NotificationError> {
    value.as_deref().map(|value| open(channel, value)).transpose()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn sealed(key: &[u8], plaintext: &str) -> String {
        format!("{ENC_PREFIX}{}", oxploy_auth::encrypt(key, plaintext).unwrap())
    }

    #[test]
    fn plaintext_passes_through_with_and_without_a_key() {
        let key = oxploy_auth::parse_key(&oxploy_auth::generate_key()).unwrap();
        assert_eq!(open_with(None, "telegram", "plain-token").unwrap(), "plain-token");
        assert_eq!(open_with(Some(&key), "telegram", "plain-token").unwrap(), "plain-token");
    }

    #[test]
    fn sealed_value_opens_with_its_key() {
        let key = oxploy_auth::parse_key(&oxploy_auth::generate_key()).unwrap();
        let stored = sealed(&key, "bot-secret");
        assert!(stored.starts_with(ENC_PREFIX));
        assert_eq!(open_with(Some(&key), "telegram", &stored).unwrap(), "bot-secret");
    }

    #[test]
    fn sealed_value_without_a_key_is_refused() {
        let key = oxploy_auth::parse_key(&oxploy_auth::generate_key()).unwrap();
        let stored = sealed(&key, "bot-secret");
        let error = open_with(None, "telegram", &stored).unwrap_err();
        assert!(matches!(error, NotificationError::Config { .. }), "{error}");
        assert!(!error.to_string().contains("bot-secret"), "{error}");
    }

    #[test]
    fn sealed_value_under_another_key_is_refused() {
        let key = oxploy_auth::parse_key(&oxploy_auth::generate_key()).unwrap();
        let other = oxploy_auth::parse_key(&oxploy_auth::generate_key()).unwrap();
        let stored = sealed(&key, "bot-secret");
        let error = open_with(Some(&other), "telegram", &stored).unwrap_err();
        assert!(matches!(error, NotificationError::Config { .. }), "{error}");
    }

    #[test]
    fn open_option_keeps_none_and_opens_some() {
        assert_eq!(open_option("ntfy", &None).unwrap(), None);
        assert_eq!(open_option("ntfy", &Some("plain".to_owned())).unwrap(), Some("plain".into()));
    }
}
