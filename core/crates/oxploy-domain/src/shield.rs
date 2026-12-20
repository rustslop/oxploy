//! Attack-mode shield (P25.S02, EDG-003): signed proof-of-work challenges
//! that need no database, and clearance tokens.
//!
//! A challenge token binds the scope (a project id), the visitor identity
//! (computed from the connection, never from a request body), the
//! difficulty and the issue time, and is signed with HMAC-SHA256. Solving
//! it — finding a nonce whose hash with the token has enough leading
//! zero bits — earns a clearance token bound to the same scope and
//! visitor, valid for 24 hours. Replaying another visitor's token fails
//! because the visitor is inside the signed payload.
//!
//! The shape follows Temps' `temps-shield` Phase 1 (ADR 066), Copyright
//! Temps Contributors, licensed MIT OR Apache-2.0; the code here was
//! written for Oxploy (see `NOTICE`).

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

type HmacSha256 = Hmac<Sha256>;

/// How long a challenge token stays valid, in seconds (10 minutes: long
/// enough to solve on a slow device, short enough to limit replay).
pub const CHALLENGE_TTL_SECS: u64 = 600;
/// How long a clearance token stays valid, in seconds (24 hours).
pub const CLEARANCE_TTL_SECS: u64 = 86_400;
/// The cookie the clearance token travels in.
pub const CLEARANCE_COOKIE: &str = "oxploy_edge_clearance";
/// The difficulty when a project asks for attack mode without naming one
/// (~16k hashes on average: a fraction of a second in a browser).
pub const DEFAULT_DIFFICULTY: u8 = 14;
/// The hardest difficulty accepted (about 16M hashes: never on a phone,
/// so the write path refuses more).
pub const MAX_DIFFICULTY: u8 = 24;

/// Why a challenge or clearance token was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ShieldError {
    /// The token is not two base64url parts, or its payload is not the
    /// shape this module issues.
    #[error("malformed token")]
    Malformed,
    /// The signature does not match.
    #[error("bad signature")]
    BadSignature,
    /// The token was issued for another scope or visitor.
    #[error("token is for another scope or visitor")]
    WrongBinding,
    /// The token is past its TTL (or predates the clock).
    #[error("token expired")]
    Expired,
    /// The claimed solution does not carry enough leading zero bits.
    #[error("proof of work does not meet the difficulty")]
    InsufficientWork,
}

/// Seconds since the Unix epoch, saturating at zero.
#[must_use]
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The visitor identity: a hash of the client IP and user agent, so it is
/// computed from the connection and cannot be claimed in a request body.
#[must_use]
pub fn visitor_id(client_ip: &str, user_agent: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(client_ip.as_bytes());
    hasher.update(b"|");
    hasher.update(user_agent.as_bytes());
    let digest = hasher.finalize();
    hex::encode(&digest[..16])
}

fn mac_bytes(key: &[u8], payload: &str) -> Vec<u8> {
    // HMAC accepts any key length, so the error branch is unreachable in
    // practice; fall back to a plain keyed hash rather than panicking.
    if let Ok(mut mac) = HmacSha256::new_from_slice(key) {
        mac.update(payload.as_bytes());
        return mac.finalize().into_bytes().to_vec();
    }
    let mut hasher = Sha256::new();
    hasher.update(key);
    hasher.update(payload.as_bytes());
    hasher.finalize().to_vec()
}

fn sign(key: &[u8], payload: &str) -> String {
    URL_SAFE_NO_PAD.encode(mac_bytes(key, payload))
}

fn verify_signature(key: &[u8], payload: &str, signature: &str) -> bool {
    let Ok(given) = URL_SAFE_NO_PAD.decode(signature) else { return false };
    let expected = mac_bytes(key, payload);
    // Constant-time comparison of equal-length digests.
    given.len() == expected.len()
        && given.iter().zip(expected.iter()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

fn token(payload: &str, key: &[u8]) -> String {
    format!("{}.{}", URL_SAFE_NO_PAD.encode(payload.as_bytes()), sign(key, payload))
}

/// Sign an arbitrary payload (the gate cookie and handoff token of
/// P25.S03 ride on the same HMAC as the shield tokens).
#[must_use]
pub fn issue_signed(key: &[u8], payload: &str) -> String {
    token(payload, key)
}

/// Verify a signed payload and return it, or `None` when the signature
/// does not match or the token is malformed.
#[must_use]
pub fn verify_signed(key: &[u8], signed_token: &str) -> Option<String> {
    let (payload, signature) = split_token(signed_token).ok()?;
    verify_signature(key, &payload, &signature).then_some(payload)
}

fn split_token(token: &str) -> Result<(String, String), ShieldError> {
    let (payload_b64, signature) = token.split_once('.').ok_or(ShieldError::Malformed)?;
    let payload = URL_SAFE_NO_PAD
        .decode(payload_b64)
        .map_err(|_| ShieldError::Malformed)
        .and_then(|bytes| String::from_utf8(bytes).map_err(|_| ShieldError::Malformed))?;
    Ok((payload, signature.to_owned()))
}

/// A verified challenge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge {
    /// The scope it was issued for.
    pub scope: String,
    /// Leading zero bits a solution must carry.
    pub difficulty: u8,
    /// Issue time, seconds since the epoch.
    pub issued_at: u64,
}

/// Issue a challenge token. `nonce` is 16 random bytes from the caller, so
/// this stays pure (and testable with a fixed nonce).
#[must_use]
pub fn issue_challenge(
    key: &[u8],
    scope: &str,
    visitor: &str,
    difficulty: u8,
    now: u64,
    nonce: &[u8],
) -> String {
    let difficulty = difficulty.clamp(1, MAX_DIFFICULTY);
    let payload = format!("v1|{scope}|{visitor}|{difficulty}|{now}|{}", hex::encode(nonce));
    token(&payload, key)
}

/// Read the difficulty out of an (unverified) challenge token, for the
/// page that must solve it. `None` when the token is not a challenge.
#[must_use]
pub fn challenge_difficulty(challenge: &str) -> Option<u8> {
    let (payload, _) = split_token(challenge).ok()?;
    let mut parts = payload.split('|');
    if parts.next()? != "v1" {
        return None;
    }
    let _ = parts.next()?;
    let _ = parts.next()?;
    parts.next()?.parse().ok()
}

/// The scope named in an (unverified) challenge token, for routing a
/// solve to the right project before verification. `None` when the
/// token is not a challenge token.
#[must_use]
pub fn challenge_scope(challenge: &str) -> Option<String> {
    let (payload, _) = split_token(challenge).ok()?;
    let mut parts = payload.split('|');
    if parts.next()? != "v1" {
        return None;
    }
    parts.next().map(ToOwned::to_owned)
}

/// Leading zero bits of a 32-byte hash.
#[must_use]
pub fn leading_zero_bits(hash: &[u8]) -> u32 {
    let mut bits = 0u32;
    for byte in hash {
        bits += byte.leading_zeros();
        if *byte != 0 {
            break;
        }
    }
    bits
}

/// Whether `solution` solves `challenge` at `difficulty`:
/// `sha256(challenge:solution)` carries at least `difficulty` leading
/// zero bits.
#[must_use]
pub fn proof_of_work_ok(challenge: &str, solution: u64, difficulty: u8) -> bool {
    let mut hasher = Sha256::new();
    hasher.update(format!("{challenge}:{solution}").as_bytes());
    leading_zero_bits(&hasher.finalize()) >= u32::from(difficulty)
}

/// Find a solution for `challenge` (the grind a browser, a script and
/// the tests share). Linear from zero; the expected work is
/// `2^difficulty` hashes.
#[must_use]
pub fn grind(challenge: &str, difficulty: u8) -> u64 {
    let mut solution = 0u64;
    while !proof_of_work_ok(challenge, solution, difficulty) {
        solution += 1;
    }
    solution
}

/// Verify a challenge token's signature, binding and age.
///
/// # Errors
///
/// [`ShieldError`] says which check failed.
pub fn verify_challenge(
    key: &[u8],
    challenge: &str,
    scope: &str,
    visitor: &str,
    now: u64,
) -> Result<Challenge, ShieldError> {
    let (payload, signature) = split_token(challenge)?;
    if !verify_signature(key, &payload, &signature) {
        return Err(ShieldError::BadSignature);
    }
    let mut parts = payload.split('|');
    if parts.next() != Some("v1") {
        return Err(ShieldError::Malformed);
    }
    let token_scope = parts.next().ok_or(ShieldError::Malformed)?;
    let token_visitor = parts.next().ok_or(ShieldError::Malformed)?;
    let difficulty: u8 = parts.next().and_then(|p| p.parse().ok()).ok_or(ShieldError::Malformed)?;
    let issued_at: u64 = parts.next().and_then(|p| p.parse().ok()).ok_or(ShieldError::Malformed)?;
    if token_scope != scope || token_visitor != visitor {
        return Err(ShieldError::WrongBinding);
    }
    if now < issued_at || now - issued_at > CHALLENGE_TTL_SECS {
        return Err(ShieldError::Expired);
    }
    Ok(Challenge { scope: scope.to_owned(), difficulty, issued_at })
}

/// Verify a solved challenge and mint the clearance token for it.
///
/// # Errors
///
/// [`ShieldError`] when the challenge is forged, expired, bound to
/// another visitor, or the solution is short of the difficulty.
pub fn redeem_challenge(
    key: &[u8],
    challenge: &str,
    solution: u64,
    scope: &str,
    visitor: &str,
    now: u64,
) -> Result<String, ShieldError> {
    let verified = verify_challenge(key, challenge, scope, visitor, now)?;
    if !proof_of_work_ok(challenge, solution, verified.difficulty) {
        return Err(ShieldError::InsufficientWork);
    }
    let payload = format!("c1|{scope}|{visitor}|{now}|{}", now + CLEARANCE_TTL_SECS);
    Ok(token(&payload, key))
}

/// Whether `clearance` (the cookie value) is a live clearance for this
/// scope and visitor.
#[must_use]
pub fn verify_clearance(key: &[u8], clearance: &str, scope: &str, visitor: &str, now: u64) -> bool {
    let Ok((payload, signature)) = split_token(clearance) else { return false };
    if !verify_signature(key, &payload, &signature) {
        return false;
    }
    // Field order: c1|scope|visitor|issued|expires.
    let mut parts = payload.split('|');
    if parts.next() != Some("c1") {
        return false;
    }
    let (token_scope, token_visitor, expires) =
        (parts.next(), parts.next(), parts.nth(1).and_then(|p| p.parse::<u64>().ok()));
    let Some(expires) = expires else { return false };
    matches!((token_scope, token_visitor), (Some(s), Some(v)) if s == scope && v == visitor)
        && now <= expires
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &[u8] = b"test-key-test-key-test-key-1234";
    const NOW: u64 = 1_800_000_000;

    fn issue() -> String {
        issue_challenge(KEY, "proj1", "visitorA", 10, NOW, &[7u8; 16])
    }

    #[test]
    fn solved_challenge_earns_clearance() {
        let challenge = issue();
        let solution = grind(&challenge, 10);
        assert!(proof_of_work_ok(&challenge, solution, 10));
        let redeemed = redeem_challenge(KEY, &challenge, solution, "proj1", "visitorA", NOW + 5);
        assert!(redeemed.is_ok(), "redeems: {redeemed:?}");
        let clearance = redeemed.unwrap_or_default();
        assert!(verify_clearance(KEY, &clearance, "proj1", "visitorA", NOW + 60));
        // A day later it has expired.
        assert!(!verify_clearance(
            KEY,
            &clearance,
            "proj1",
            "visitorA",
            NOW + 5 + CLEARANCE_TTL_SECS + 1
        ));
    }

    #[test]
    fn replay_from_another_visitor_fails() {
        let challenge = issue();
        let solution = grind(&challenge, 10);
        // Another visitor presenting the first visitor's solved challenge.
        assert_eq!(
            redeem_challenge(KEY, &challenge, solution, "proj1", "visitorB", NOW + 5),
            Err(ShieldError::WrongBinding)
        );
        // And a clearance minted for A does not clear B.
        let redeemed = redeem_challenge(KEY, &challenge, solution, "proj1", "visitorA", NOW + 5);
        assert!(redeemed.is_ok(), "redeems: {redeemed:?}");
        let clearance = redeemed.unwrap_or_default();
        assert!(!verify_clearance(KEY, &clearance, "proj1", "visitorB", NOW + 60));
        assert!(!verify_clearance(KEY, &clearance, "other-project", "visitorA", NOW + 60));
    }

    #[test]
    fn forgery_and_short_work_fail() {
        let challenge = issue();
        // Tampered signature (payload intact).
        let mut forged_chars: Vec<char> = challenge.chars().collect();
        let last = forged_chars.len() - 1;
        forged_chars[last] = if forged_chars[last] == 'A' { 'B' } else { 'A' };
        let forged: String = forged_chars.into_iter().collect();
        assert_eq!(
            redeem_challenge(KEY, &forged, 0, "proj1", "visitorA", NOW + 5),
            Err(ShieldError::BadSignature)
        );
        // A solution that does not meet the difficulty. Find one below it.
        let mut short = 0u64;
        while proof_of_work_ok(&challenge, short, 10) {
            short += 1;
        }
        assert_eq!(
            redeem_challenge(KEY, &challenge, short, "proj1", "visitorA", NOW + 5),
            Err(ShieldError::InsufficientWork)
        );
        // Wrong key.
        assert_eq!(
            redeem_challenge(
                b"another-key-another-key-123456",
                &challenge,
                0,
                "proj1",
                "visitorA",
                NOW + 5
            ),
            Err(ShieldError::BadSignature)
        );
        // Expired challenge.
        let solution = grind(&challenge, 10);
        assert_eq!(
            redeem_challenge(
                KEY,
                &challenge,
                solution,
                "proj1",
                "visitorA",
                NOW + CHALLENGE_TTL_SECS + 1
            ),
            Err(ShieldError::Expired)
        );
        assert_eq!(challenge_difficulty(&challenge), Some(10));
        assert_eq!(challenge_difficulty("nonsense"), None);
    }

    #[test]
    fn visitor_identity_is_stable_and_specific() {
        let a = visitor_id("203.0.113.9", "Mozilla/5.0");
        assert_eq!(a, visitor_id("203.0.113.9", "Mozilla/5.0"));
        assert_ne!(a, visitor_id("203.0.113.10", "Mozilla/5.0"));
        assert_ne!(a, visitor_id("203.0.113.9", "curl/8.0"));
        assert_eq!(a.len(), 32);
    }
}
