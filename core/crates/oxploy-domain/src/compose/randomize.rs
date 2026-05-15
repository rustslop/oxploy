//! Maps to: dokploy/packages/server/src/utils/docker/compose.ts (generateRandomHash)
//!
//! Suffix generation for compose randomization.

use rand::Rng;

/// Generate an 8-character lowercase hex suffix.
///
/// Maps to: dokploy `crypto.randomBytes(4).toString("hex")`
#[must_use]
pub fn generate_random_suffix() -> String {
    let mut rng = rand::rng();
    let bytes: [u8; 4] = rng.random();
    hex::encode(bytes)
}

/// Apply a suffix to a name: `{name}-{suffix}`.
#[must_use]
pub fn add_suffix(name: &str, suffix: &str) -> String {
    format!("{name}-{suffix}")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn generate_random_suffix_is_8_hex_chars() {
        let suffix = generate_random_suffix();
        assert_eq!(suffix.len(), 8);
        assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn generate_random_suffix_is_lowercase() {
        let suffix = generate_random_suffix();
        assert_eq!(suffix, suffix.to_lowercase());
    }

    #[test]
    fn add_suffix_basic() {
        assert_eq!(add_suffix("myapp", "a1b2c3d4"), "myapp-a1b2c3d4");
    }
}
