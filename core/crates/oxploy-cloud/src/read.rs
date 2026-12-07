//! Reading what a provider's answer says. The providers say most of it
//! alike, and these read it the same way for each.

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use crate::{CloudError, SshKeyRef};

/// A text field of `object` that is not empty.
pub fn text<'a>(object: &'a Value, key: &str) -> Option<&'a str> {
    object.get(key).and_then(Value::as_str).filter(|value| !value.is_empty())
}

/// The id `value` holds, as text whether it is a number or a string.
pub fn id_text(value: &Value) -> Option<String> {
    if let Some(number) = value.as_u64() {
        return Some(number.to_string());
    }
    value.as_str().filter(|id| !id.is_empty()).map(str::to_owned)
}

/// The id `value` names, as the whole number a provider takes in a request.
pub fn number(value: &str) -> Option<u64> {
    value.trim().parse::<u64>().ok()
}

/// The provider's answer without what was asked for.
pub fn missing(provider: &'static str, what: &str) -> CloudError {
    CloudError::Protocol { provider, message: format!("no {what} in the answer") }
}

/// The type and the key itself, without the comment that may follow: what
/// makes a public key the one uploaded.
pub fn key_body(public_key: &str) -> Option<String> {
    let mut fields = public_key.split_whitespace();
    Some(format!("{} {}", fields.next()?, fields.next()?))
}

/// The key of an answer, or of a row of the list: its public key is under
/// `key_field`, as the provider names it.
pub fn key_of(
    key: &Value,
    key_field: &str,
    provider: &'static str,
) -> Result<SshKeyRef, CloudError> {
    Ok(SshKeyRef {
        id: id_text(key.get("id").ok_or_else(|| missing(provider, "ssh key id"))?)
            .ok_or_else(|| missing(provider, "ssh key id"))?,
        name: text(key, "name").unwrap_or_default().to_owned(),
        public_key: text(key, key_field).unwrap_or_default().to_owned(),
    })
}

/// The key of the account that holds `public_key`: one of those `list`
/// reads, or the one `upload` makes where the account has none.
///
/// A key that is there already is not uploaded again. An upload that is
/// refused was not made, unless another request of Oxploy made it in the
/// meantime: the account is read once more before the refusal stands.
pub async fn ensure_ssh_key<'a>(
    public_key: &str,
    list: impl Fn() -> Pin<Box<dyn Future<Output = Result<Vec<SshKeyRef>, CloudError>> + Send + 'a>>
    + Send
    + 'a,
    upload: impl FnOnce() -> Pin<Box<dyn Future<Output = Result<SshKeyRef, CloudError>> + Send + 'a>>
    + Send
    + 'a,
) -> Result<SshKeyRef, CloudError> {
    let wanted = key_body(public_key);
    let holds =
        |keys: Vec<SshKeyRef>| keys.into_iter().find(|key| key_body(&key.public_key) == wanted);
    if let Some(found) = holds(list().await?) {
        return Ok(found);
    }
    match upload().await {
        Ok(uploaded) => Ok(uploaded),
        Err(error @ CloudError::Refused { .. }) => holds(list().await?).ok_or(error),
        Err(error) => Err(error),
    }
}

/// A number of the answer as `u32`, where the answer holds one.
pub fn counted(object: &Value, key: &str) -> u32 {
    object
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|number| u32::try_from(number).ok())
        .unwrap_or(0)
}

/// The memory Hetzner gives, in mebibytes: it gives it in mebibytes where
/// the number is 1024 or more and in gibibytes otherwise, with a decimal
/// where a gibibyte is not whole. The other providers give megabytes, read
/// with [`counted`].
pub fn memory_mb(value: &Value) -> u32 {
    if let Some(number) = value.as_u64() {
        let mb = if number >= 1024 { number } else { number * 1024 };
        return u32::try_from(mb).unwrap_or(u32::MAX);
    }
    let text = value.to_string();
    let Some((whole, fraction)) = text.split_once('.') else {
        return 0;
    };
    let places = 10u64.pow(u32::try_from(fraction.len()).unwrap_or(u32::MAX).min(18));
    let (Ok(whole), Ok(fraction)) = (whole.parse::<u64>(), fraction.parse::<u64>()) else {
        return 0;
    };
    let Some(mb) = fraction
        .checked_mul(1024)
        .and_then(|part| whole.checked_mul(1024)?.checked_add(part / places))
    else {
        return u32::MAX;
    };
    u32::try_from(mb).unwrap_or(u32::MAX)
}

/// The version of a distribution, as the name of its image says it: the
/// first word that starts with a digit, with the numeric words after it:
/// `Ubuntu 24.04 x64` and `ubuntu-24-04-x64` both give `24.04`.
pub fn version_in(name: &str) -> Option<String> {
    let words: Vec<&str> = name.split([' ', '-']).collect();
    let first = words.iter().position(|word| word.starts_with(|c: char| c.is_ascii_digit()))?;
    let numbers: Vec<&str> = words[first..]
        .iter()
        .take_while(|word| word.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .copied()
        .collect();
    (1..=3).contains(&numbers.len()).then(|| numbers.join("."))
}

/// The architecture a provider names: `x86`, `arm64`, or what it said.
pub fn architecture(named: &str) -> String {
    match named {
        "x86" | "x64" | "amd64" => "x86".to_owned(),
        "arm64" | "aarch64" => "arm64".to_owned(),
        other => other.to_owned(),
    }
}

/// A value in a query: its letters and digits, and every other character as
/// itself escaped.
pub fn encoded(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_string()
            } else {
                format!("%{byte:02X}", byte = u8::try_from(c).unwrap_or(b'?'))
            }
        })
        .collect()
}
