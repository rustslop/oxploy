//! POSIX shell-word command and argument parsing.
//!
//! Splits custom container `command` and `args` strings into argv tokens
//! without invoking a host shell, rejecting unbalanced quotes and trailing
//! escapes so callers can fail fast with a `422` at save time.

use serde_json::Value;
use thiserror::Error;

/// Errors returned when parsing a shell-word command or argument list.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CommandParseError {
    /// A single-quoted segment reached end of input without a closing `'`.
    #[error("unclosed single quote in command")]
    UnclosedSingleQuote,
    /// A double-quoted segment reached end of input without a closing `"`.
    #[error("unclosed double quote in command")]
    UnclosedDoubleQuote,
    /// An unquoted trailing backslash had no character left to escape.
    #[error("trailing backslash escape in command")]
    TrailingBackslash,
    /// A JSON `args` value was neither a string nor an array of strings.
    #[error("args must be a command string or an array of strings")]
    InvalidArgsType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParseState {
    Normal,
    SingleQuote,
    DoubleQuote,
}

/// Split a command string into argv tokens using POSIX shell-word rules.
///
/// - Whitespace outside quotes separates words.
/// - Single quotes (`'...'`) preserve every character literally until the
///   matching `'`.
/// - Double quotes (`"..."`) preserve whitespace and single quotes literally,
///   and honor `\"`, `\\`, `\$`, `` \` ``, and `\<newline>` escapes (leaving
///   other backslashes intact per POSIX.1 §2.2.3).
/// - Outside quotes, `\<newline>` is dropped as a line continuation and
///   `\<char>` appends `<char>` literally.
/// - Adjacent quoted and unquoted segments concatenate into a single token
///   (`'don'\''t'` -> `["don't"]`).
/// - Empty or whitespace-only input yields an empty `Vec`.
///
/// # Errors
///
/// Returns [`CommandParseError::UnclosedSingleQuote`],
/// [`CommandParseError::UnclosedDoubleQuote`], or
/// [`CommandParseError::TrailingBackslash`] when the input has unbalanced
/// quotes or an incomplete escape.
pub fn parse_command(input: &str) -> Result<Vec<String>, CommandParseError> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_word = false;
    let mut state = ParseState::Normal;
    let mut chars = input.chars();

    while let Some(ch) = chars.next() {
        match state {
            ParseState::Normal => match ch {
                c if c.is_whitespace() => {
                    if in_word {
                        words.push(std::mem::take(&mut current));
                        in_word = false;
                    }
                }
                '\'' => {
                    in_word = true;
                    state = ParseState::SingleQuote;
                }
                '"' => {
                    in_word = true;
                    state = ParseState::DoubleQuote;
                }
                '\\' => match chars.next() {
                    Some('\n') => {}
                    Some(escaped) => {
                        in_word = true;
                        current.push(escaped);
                    }
                    None => return Err(CommandParseError::TrailingBackslash),
                },
                other => {
                    in_word = true;
                    current.push(other);
                }
            },
            ParseState::SingleQuote => {
                if ch == '\'' {
                    state = ParseState::Normal;
                } else {
                    current.push(ch);
                }
            }
            ParseState::DoubleQuote => match ch {
                '"' => {
                    state = ParseState::Normal;
                }
                '\\' => match chars.next() {
                    Some('\n') => {}
                    Some(escaped @ ('"' | '\\' | '$' | '`')) => {
                        current.push(escaped);
                    }
                    Some(other) => {
                        current.push('\\');
                        current.push(other);
                    }
                    None => return Err(CommandParseError::UnclosedDoubleQuote),
                },
                other => {
                    current.push(other);
                }
            },
        }
    }

    match state {
        ParseState::Normal => {
            if in_word {
                words.push(current);
            }
            Ok(words)
        }
        ParseState::SingleQuote => Err(CommandParseError::UnclosedSingleQuote),
        ParseState::DoubleQuote => Err(CommandParseError::UnclosedDoubleQuote),
    }
}

/// Parse a JSON `args` value into argv tokens.
///
/// - `null` yields an empty `Vec`.
/// - A JSON string is split with [`parse_command`].
/// - A JSON array must contain only strings, which are returned verbatim as
///   pre-tokenized argv elements.
///
/// # Errors
///
/// Returns a [`CommandParseError`] if a string has unbalanced quotes / a
/// trailing escape, or if the JSON value is not `null`, a string, or an array
/// of strings.
pub fn parse_args_json(value: &Value) -> Result<Vec<String>, CommandParseError> {
    match value {
        Value::Null => Ok(Vec::new()),
        Value::String(raw) => parse_command(raw),
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::String(s) => out.push(s.clone()),
                    _ => return Err(CommandParseError::InvalidArgsType),
                }
            }
            Ok(out)
        }
        _ => Err(CommandParseError::InvalidArgsType),
    }
}

/// Parse a serialized `args` string (either a JSON string array such as
/// `["-c", "echo hi"]` or a shell-word string such as `-c "echo hi"`).
///
/// # Errors
///
/// Returns a [`CommandParseError`] if a JSON array contains non-string
/// elements or if a shell-word string has unbalanced quotes or a trailing
/// escape.
pub fn parse_args_str(input: &str) -> Result<Vec<String>, CommandParseError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('[')
        && let Ok(val @ Value::Array(_)) = serde_json::from_str::<Value>(trimmed)
    {
        return parse_args_json(&val);
    }
    parse_command(input)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn command_parse_splits_plain_and_quoted_words() {
        assert_eq!(parse_command("echo hi").unwrap(), vec!["echo", "hi"]);
        assert_eq!(parse_command("echo 'hello world'").unwrap(), vec!["echo", "hello world"]);
        assert_eq!(parse_command(r#"echo "hello world""#).unwrap(), vec!["echo", "hello world"]);
        assert_eq!(
            parse_command("sh -c \"echo hi && sleep 100\"").unwrap(),
            vec!["sh", "-c", "echo hi && sleep 100"]
        );
        assert_eq!(parse_command("").unwrap(), Vec::<String>::new());
        assert_eq!(parse_command("   ").unwrap(), Vec::<String>::new());
        assert_eq!(parse_command("echo ''").unwrap(), vec!["echo", ""]);
    }

    #[test]
    fn command_parse_handles_escapes_and_concatenation() {
        assert_eq!(parse_command(r"echo a\ b").unwrap(), vec!["echo", "a b"]);
        assert_eq!(parse_command(r#"echo "a\"b""#).unwrap(), vec!["echo", "a\"b"]);
        assert_eq!(parse_command(r"echo 'don'\''t'").unwrap(), vec!["echo", "don't"]);
        assert_eq!(parse_command("echo a\\\nb").unwrap(), vec!["echo", "ab"]);
        assert_eq!(parse_command(r"echo $HOME").unwrap(), vec!["echo", "$HOME"]);
        assert_eq!(parse_command(r#"echo "\$HOME""#).unwrap(), vec!["echo", "$HOME"]);
        assert_eq!(parse_command(r"echo 'a\nb'").unwrap(), vec!["echo", r"a\nb"]);
    }

    #[test]
    fn command_parse_rejects_unbalanced_quotes_and_trailing_escape() {
        assert_eq!(parse_command("echo 'oops"), Err(CommandParseError::UnclosedSingleQuote));
        assert_eq!(parse_command("echo \"oops"), Err(CommandParseError::UnclosedDoubleQuote));
        assert_eq!(parse_command("echo \\"), Err(CommandParseError::TrailingBackslash));
        assert_eq!(parse_command("echo \"oops\\"), Err(CommandParseError::UnclosedDoubleQuote));
    }

    #[test]
    fn parse_args_json_and_str_accept_arrays_and_shell_words() {
        assert_eq!(parse_args_json(&serde_json::Value::Null).unwrap(), Vec::<String>::new());
        assert_eq!(
            parse_args_json(&serde_json::json!(["-c", "echo hi"])).unwrap(),
            vec!["-c", "echo hi"]
        );
        assert_eq!(parse_args_json(&serde_json::json!("sleep 100")).unwrap(), vec!["sleep", "100"]);
        assert_eq!(
            parse_args_json(&serde_json::json!([1, 2])),
            Err(CommandParseError::InvalidArgsType)
        );
        assert_eq!(
            parse_args_json(&serde_json::json!(42)),
            Err(CommandParseError::InvalidArgsType)
        );
        assert_eq!(parse_args_str("[\"-c\", \"echo hi\"]").unwrap(), vec!["-c", "echo hi"]);
        assert_eq!(parse_args_str("-c \"echo hi\"").unwrap(), vec!["-c", "echo hi"]);
        assert_eq!(parse_args_str(""), Ok(Vec::<String>::new()));
        assert!(parse_args_str("-c \"oops").is_err());
    }
}
