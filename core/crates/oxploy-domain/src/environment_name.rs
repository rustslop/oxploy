const BIDI: [char; 14] = [
    '\u{061c}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}', '\u{202a}', '\u{202b}', '\u{202c}',
    '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
];

/// Longest environment name, in characters.
pub const MAX_CHARS: usize = 255;

/// The trimmed name an environment is stored under.
///
/// # Errors
///
/// Returns why the name is refused: empty, too long, or holding a control or
/// bidirectional formatting character.
pub fn normalize(name: &str) -> Result<String, &'static str> {
    if name.chars().any(|c| c.is_control() || BIDI.contains(&c)) {
        return Err("an environment name holds no control or direction characters");
    }
    let name = name.trim();
    if name.is_empty() {
        return Err("an environment name is not empty");
    }
    if name.chars().count() > MAX_CHARS {
        return Err("an environment name is at most 255 characters");
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn a_name_is_trimmed_and_holds_no_hidden_characters() {
        assert_eq!(normalize("  staging ").as_deref(), Ok("staging"));
        for bad in ["", "   ", "a\nb", "a\tb", "a\0b", "prod\u{202e}", "\u{2066}prod"] {
            assert!(normalize(bad).is_err(), "{bad:?}");
        }
        assert!(normalize(&"a".repeat(256)).is_err());
        assert!(normalize(&"é".repeat(255)).is_ok());
    }
}
