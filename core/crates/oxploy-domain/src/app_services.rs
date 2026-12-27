//! Application services (P24): email, KV, blob, flags — pure helpers.
//!
//! Per-project settings carry one service token (the SDK credential) and
//! the per-feature configuration. The database, HTTP, SMTP/S3/Redis I/O
//! live in the crates that own them; this module keeps the deterministic
//! pieces: token generation, quota checks, flag evaluation, DKIM helpers
//! and validation.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use rand::Rng;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

fn never_matches() -> Regex {
    Regex::new("a^").unwrap_or_else(|_| never_matches())
}

/// Hex SHA-256 of text.
pub fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

/// A fresh per-project service token (the SDK credential).
pub fn new_service_token() -> String {
    let bytes: [u8; 24] = rand::rng().random();
    format!("oxs_{}", hex::encode(bytes))
}

/// Which email provider sends a project's messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailProvider {
    /// SMTP (any server, including a local sink).
    Smtp,
    /// Amazon SES (API).
    Ses,
}

impl EmailProvider {
    /// Parse from the stored string.
    /// Parse from the stored string.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "smtp" => Some(Self::Smtp),
            "ses" => Some(Self::Ses),
            _ => None,
        }
    }
    /// The stored string.
    /// The stored string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Smtp => "smtp",
            Self::Ses => "ses",
        }
    }
}

/// Delivery status of a transactional message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailStatus {
    /// Accepted for sending.
    Queued,
    /// Handed to the provider / SMTP server.
    Sent,
    /// Provider confirmed delivery.
    Delivered,
    /// Provider reported a bounce.
    Bounced,
    /// Sending failed.
    Failed,
    /// Not sent: the address is on the suppression list.
    Suppressed,
}

impl EmailStatus {
    /// Parse from the stored string.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "queued" => Some(Self::Queued),
            "sent" => Some(Self::Sent),
            "delivered" => Some(Self::Delivered),
            "bounced" => Some(Self::Bounced),
            "failed" => Some(Self::Failed),
            "suppressed" => Some(Self::Suppressed),
            _ => None,
        }
    }
    /// The stored string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Sent => "sent",
            Self::Delivered => "delivered",
            Self::Bounced => "bounced",
            Self::Failed => "failed",
            Self::Suppressed => "suppressed",
        }
    }
}

/// One email delivery/tracking event kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmailEventKind {
    /// Handed to the provider.
    Sent,
    /// Delivered.
    Delivered,
    /// Bounced.
    Bounced,
    /// Not taken by the provider.
    Failed,
    /// Recipient opened (tracking pixel).
    Opened,
    /// Recipient clicked a tracked link.
    Clicked,
    /// Complaint.
    Complaint,
}

impl EmailEventKind {
    /// Parse from the stored string.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "sent" => Some(Self::Sent),
            "delivered" => Some(Self::Delivered),
            "bounced" => Some(Self::Bounced),
            "failed" => Some(Self::Failed),
            "opened" => Some(Self::Opened),
            "clicked" => Some(Self::Clicked),
            "complaint" => Some(Self::Complaint),
            _ => None,
        }
    }
    /// The stored string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sent => "sent",
            Self::Delivered => "delivered",
            Self::Bounced => "bounced",
            Self::Failed => "failed",
            Self::Opened => "opened",
            Self::Clicked => "clicked",
            Self::Complaint => "complaint",
        }
    }
}

/// A validated email address (small check: has one @ and a dot).
pub fn looks_like_email(value: &str) -> bool {
    let v = value.trim();
    let Some((local, domain)) = v.rsplit_once('@') else {
        return false;
    };
    !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

fn header_name_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9-]+$").unwrap_or_else(|_| never_matches()))
}

/// A DNS-safe DKIM selector.
pub fn valid_dkim_selector(value: &str) -> bool {
    let v = value.trim();
    !v.is_empty() && v.len() <= 63 && header_name_re().is_match(v)
}

/// The DKIM DNS TXT record name for a selector and domain.
pub fn dkim_record_name(selector: &str, domain: &str) -> String {
    format!("{}._domainkey.{}", selector.trim(), domain.trim().trim_end_matches('.'))
}

/// Build the DKIM TXT record value for an RSA public key (DER/SPKI base64).
pub fn dkim_txt_value(public_key_base64: &str) -> String {
    format!("v=DKIM1; k=rsa; p={}", public_key_base64.trim())
}

/// Sanitize a blob/key name: no path traversal, no empty.
pub fn valid_key_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && n.len() <= 512
        && !n.contains('\u{0}')
        && !n.contains("..")
        && !n.starts_with('/')
}

/// Whether a KV/blob write fits a project's quota (bytes used + incoming <= quota).
pub fn within_quota(used: i64, quota: i64, incoming: i64) -> bool {
    quota > 0 && used.saturating_add(incoming) <= quota
}

/// Feature flag kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlagKind {
    /// On or off.
    Boolean,
    /// Percentage rollout (0..=100), stable per subject.
    Percentage,
}

impl FlagKind {
    /// Parse from the stored string.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "boolean" => Some(Self::Boolean),
            "percentage" => Some(Self::Percentage),
            _ => None,
        }
    }
    /// The stored string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Boolean => "boolean",
            Self::Percentage => "percentage",
        }
    }
}

/// Evaluate a flag for a subject (user) id. Boolean returns `enabled`.
/// Percentage is stable for one subject: hash(flag_key, subject) mod 100 < percent.
pub fn evaluate_flag(
    kind: FlagKind,
    enabled: bool,
    percentage: i32,
    flag_key: &str,
    subject: &str,
) -> bool {
    if !enabled {
        return false;
    }
    match kind {
        FlagKind::Boolean => true,
        FlagKind::Percentage => {
            let pct = percentage.clamp(0, 100).cast_unsigned();
            if pct == 0 {
                return false;
            }
            if pct >= 100 {
                return true;
            }
            let digest = Sha256::digest(format!("{flag_key}\u{0}{subject}").as_bytes());
            let mut buf = [0u8; 4];
            buf.copy_from_slice(&digest[..4]);
            let n = u32::from_be_bytes(buf) % 100;
            n < pct
        }
    }
}

/// A flag snapshot entry returned to SDKs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlagSnapshot {
    /// Flag key.
    pub key: String,
    /// Flag kind (boolean or percentage).
    pub kind: String,
    /// Whether the flag is enabled.
    pub enabled: bool,
    /// Rollout percentage (0..=100).
    pub percentage: i32,
}

/// Evaluate a whole snapshot for a subject, returning key -> bool.
pub fn evaluate_snapshot(flags: &[FlagSnapshot], subject: &str) -> BTreeMap<String, bool> {
    let mut out = BTreeMap::new();
    for f in flags {
        let kind = FlagKind::parse(&f.kind).unwrap_or(FlagKind::Boolean);
        out.insert(f.key.clone(), evaluate_flag(kind, f.enabled, f.percentage, &f.key, subject));
    }
    out
}

/// Canonicalize a header value for DKIM relaxed header canonicalization.
pub fn dkim_canonicalize_header(name: &str, value: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    let val = value.replace("\r\n", " ").replace('\n', " ");
    let mut collapsed = String::with_capacity(val.len());
    let mut last_space = false;
    for ch in val.chars() {
        if ch == ' ' || ch == '\t' {
            if !last_space {
                collapsed.push(' ');
                last_space = true;
            }
        } else {
            collapsed.push(ch);
            last_space = false;
        }
    }
    let val = collapsed.trim().to_string();
    format!("{lower}:{val}")
}

/// Relaxed body canonicalization for DKIM.
pub fn dkim_canonicalize_body(body: &str) -> String {
    let normalized = body.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    for line in normalized.split('\n') {
        let mut collapsed = String::with_capacity(line.len());
        let mut last_space = false;
        for ch in line.chars() {
            if ch == ' ' || ch == '\t' {
                if !last_space {
                    collapsed.push(' ');
                    last_space = true;
                }
            } else {
                collapsed.push(ch);
                last_space = false;
            }
        }
        lines.push(collapsed.trim_end().to_string());
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return "\r\n".to_string();
    }
    let mut out = lines.join("\r\n");
    out.push_str("\r\n");
    out
}

/// Body hash (base64 of sha256 of canonicalized body) for DKIM.
pub fn dkim_body_hash_base64(body: &str) -> String {
    use base64::Engine;
    let canon = dkim_canonicalize_body(body);
    let digest = Sha256::digest(canon.as_bytes());
    base64::engine::general_purpose::STANDARD.encode(digest)
}

/// Build the DKIM-Signature header value (without the b= signature value).
pub fn dkim_signature_header_value_unsigned(
    selector: &str,
    domain: &str,
    signed_headers: &str,
    body_hash_b64: &str,
) -> String {
    format!(
        "v=1; a=rsa-sha256; c=relaxed/relaxed; d={domain}; s={selector}; h={signed_headers}; bh={body_hash_b64}; b="
    )
}

/// A quota description for error messages.
pub fn quota_exceeded_message(kind: &str) -> String {
    format!("{kind} quota exceeded")
}

/// Clamp a percentage to 0..=100.
pub fn clamp_percentage(value: i32) -> i32 {
    value.clamp(0, 100)
}

/// Default KV quota in bytes (64 MiB).
pub const DEFAULT_KV_QUOTA_BYTES: i64 = 64 * 1024 * 1024;
/// Default blob quota in bytes (256 MiB).
pub const DEFAULT_BLOB_QUOTA_BYTES: i64 = 256 * 1024 * 1024;
/// Maximum single KV value size (256 KiB).
pub const MAX_KV_VALUE_BYTES: i64 = 256 * 1024;
/// Maximum single blob upload size (10 MiB) for the simple API.
pub const MAX_BLOB_BYTES: i64 = 10 * 1024 * 1024;

/// Validate a flag key.
pub fn valid_flag_key(key: &str) -> bool {
    let k = key.trim();
    !k.is_empty()
        && k.len() <= 128
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

/// A simple check that an environment name is safe to store.
pub fn valid_env_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty()
        && n.len() <= 64
        && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_has_prefix_and_length() {
        let t = new_service_token();
        assert!(t.starts_with("oxs_"));
        assert!(t.len() > 20);
        assert_ne!(t, new_service_token());
    }

    #[test]
    fn quota_allows_within_limit_and_rejects_overflow() {
        assert!(within_quota(100, 1000, 200));
        assert!(within_quota(0, 10, 10));
        assert!(!within_quota(900, 1000, 200));
        assert!(!within_quota(0, 0, 1));
        assert!(!within_quota(0, -1, 1));
    }

    #[test]
    fn flag_boolean() {
        assert!(evaluate_flag(FlagKind::Boolean, true, 0, "f", "u1"));
        assert!(!evaluate_flag(FlagKind::Boolean, false, 0, "f", "u1"));
    }

    #[test]
    fn flag_percentage_is_stable_per_subject() {
        let a1 = evaluate_flag(FlagKind::Percentage, true, 50, "checkout", "user-1");
        let a2 = evaluate_flag(FlagKind::Percentage, true, 50, "checkout", "user-1");
        assert_eq!(a1, a2);
        let b1 = evaluate_flag(FlagKind::Percentage, true, 50, "checkout", "user-2");
        let b2 = evaluate_flag(FlagKind::Percentage, true, 50, "checkout", "user-2");
        assert_eq!(b1, b2);
        assert!(!evaluate_flag(FlagKind::Percentage, true, 0, "k", "u"));
        assert!(evaluate_flag(FlagKind::Percentage, true, 100, "k", "u"));
        assert!(!evaluate_flag(FlagKind::Percentage, false, 100, "k", "u"));
    }

    #[test]
    fn flag_percentage_distributes_reasonably() {
        let mut on = 0;
        for i in 0..200 {
            if evaluate_flag(FlagKind::Percentage, true, 50, "exp", &format!("user-{i}")) {
                on += 1;
            }
        }
        assert!(on > 40 && on < 160, "50% rollout should be roughly half, got {on}/200");
    }

    #[test]
    fn evaluate_snapshot_returns_map() {
        let flags = vec![
            FlagSnapshot { key: "a".into(), kind: "boolean".into(), enabled: true, percentage: 0 },
            FlagSnapshot { key: "b".into(), kind: "boolean".into(), enabled: false, percentage: 0 },
        ];
        let m = evaluate_snapshot(&flags, "u1");
        assert_eq!(m.get("a"), Some(&true));
        assert_eq!(m.get("b"), Some(&false));
    }

    #[test]
    fn dkim_body_hash_empty_is_crlf_hash() {
        use base64::Engine;
        let h = dkim_body_hash_base64("");
        let expected =
            base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(b"\r\n"));
        assert_eq!(h, expected);
    }

    #[test]
    fn dkim_canonicalize_relaxed_header() {
        assert_eq!(dkim_canonicalize_header("Subject", " Hello   World "), "subject:Hello World");
    }

    #[test]
    fn valid_key_name_rules() {
        assert!(valid_key_name("foo"));
        assert!(valid_key_name("a/b/c.txt"));
        assert!(!valid_key_name(""));
        assert!(!valid_key_name("../etc/passwd"));
        assert!(!valid_key_name("/abs"));
    }

    #[test]
    fn valid_flag_key_rules() {
        assert!(valid_flag_key("my-flag_1"));
        assert!(!valid_flag_key(""));
        assert!(!valid_flag_key("has space"));
    }

    #[test]
    fn email_validation_basic() {
        assert!(looks_like_email("a@b.com"));
        assert!(!looks_like_email("nope"));
        assert!(!looks_like_email("@b.com"));
    }
}
