//! Terminal WebSocket message types.
//!
//! Defines the protocol for client-to-server messages on the bidirectional
//! terminal WebSocket endpoints (`/ws/terminal` and `/ws/docker-container-terminal`).
//!
//! Maps to: custom Oxploy extension — Dokploy has no structured WS message protocol;
//! it forwards raw bytes only. Oxploy adds a structured JSON protocol so the client
//! can send control messages (resize) alongside raw terminal input.

#![deny(unsafe_code)]

use serde::{Deserialize, Serialize};

/// A message sent from the client to the server over a terminal WebSocket.
///
/// The client can either send raw UTF-8/bytes (which are forwarded directly
/// to the PTY/Docker exec stdin) or a structured JSON control message.
///
/// # Protocol
///
/// - **Raw input**: plain text or binary WebSocket frames are forwarded as-is
///   to the terminal's stdin.
/// - **Control messages**: JSON text frames starting with `{` are parsed as
///   [`TerminalClientMessage`]. Currently only the `resize` variant is defined.
///
/// # Examples
///
/// ```json
/// {"type": "resize", "cols": 120, "rows": 40}
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalClientMessage {
    /// Resize the terminal PTY/window to the given dimensions.
    ///
    /// Sent by the admin SPA's xterm.js `onResize` callback when the
    /// browser window is resized. The server propagates the new dimensions
    /// to the SSH PTY channel (`window_change` message) or the Docker exec
    /// instance (`resize_exec` API call).
    Resize {
        /// New column count (width in characters).
        cols: u16,
        /// New row count (height in rows).
        rows: u16,
    },
}

/// Attempt to parse a text WebSocket message as a terminal control message.
///
/// Returns `None` if the text is not valid JSON or does not match the expected
/// control message format. In that case the text should be forwarded to the
/// terminal stdin as raw input.
///
/// # Examples
/// ```
/// use oxploy_domain::terminal::{TerminalClientMessage, parse_terminal_message};
///
/// let msg = parse_terminal_message(r#"{"type":"resize","cols":120,"rows":40}"#);
/// assert_eq!(
///     msg,
///     Some(TerminalClientMessage::Resize { cols: 120, rows: 40 })
/// );
///
/// // Not a control message — raw terminal input
/// let msg = parse_terminal_message("ls -la\n");
/// assert_eq!(msg, None);
/// ```
pub fn parse_terminal_message(text: &str) -> Option<TerminalClientMessage> {
    // Fast path: control messages always start with '{'
    let trimmed = text.trim_start();
    if !trimmed.starts_with('{') {
        return None;
    }
    serde_json::from_str(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[test]
    fn parse_resize_message() {
        let msg = parse_terminal_message(r#"{"type":"resize","cols":120,"rows":40}"#);
        assert_eq!(msg, Some(TerminalClientMessage::Resize { cols: 120, rows: 40 }));
    }

    #[test]
    fn parse_resize_message_with_whitespace() {
        let msg = parse_terminal_message(r#"  {"type": "resize", "cols": 80, "rows": 24}"#);
        assert_eq!(msg, Some(TerminalClientMessage::Resize { cols: 80, rows: 24 }));
    }

    #[rstest]
    #[case("ls -la\n")]
    #[case("hello world")]
    #[case("")]
    #[case("clear")]
    #[case("vim ~/.bashrc")]
    #[case("{\"notatype\": \"resize\"}")] // missing `type` tag
    #[case("{\"type\": \"unknown\"}")]    // unknown variant
    fn raw_input_is_not_parsed_as_control(#[case] input: &str) {
        assert_eq!(parse_terminal_message(input), None);
    }

    #[test]
    fn resize_serialization_roundtrip() {
        let msg = TerminalClientMessage::Resize { cols: 200, rows: 50 };
        let json = serde_json::to_string(&msg).expect("serialize");
        let parsed: TerminalClientMessage =
            serde_json::from_str(&json).expect("deserialize");
        assert_eq!(msg, parsed);
    }

    #[test]
    fn resize_message_serialized_format() {
        let msg = TerminalClientMessage::Resize { cols: 120, rows: 40 };
        let json = serde_json::to_string(&msg).expect("serialize");
        // Verify the JSON uses snake_case tag and correct field names
        assert!(json.contains(r#""type":"resize""#), "unexpected JSON: {json}");
        assert!(json.contains(r#""cols":120"#), "unexpected JSON: {json}");
        assert!(json.contains(r#""rows":40"#), "unexpected JSON: {json}");
    }

    #[test]
    fn resize_with_minimum_dimensions() {
        let msg = parse_terminal_message(r#"{"type":"resize","cols":1,"rows":1}"#);
        assert_eq!(msg, Some(TerminalClientMessage::Resize { cols: 1, rows: 1 }));
    }

    #[test]
    fn resize_with_large_dimensions() {
        let msg = parse_terminal_message(r#"{"type":"resize","cols":1000,"rows":500}"#);
        assert_eq!(msg, Some(TerminalClientMessage::Resize { cols: 1000, rows: 500 }));
    }

    #[test]
    fn resize_zero_cols_not_parsed() {
        // Zero cols should still parse (validation is at the handler level)
        let msg = parse_terminal_message(r#"{"type":"resize","cols":0,"rows":24}"#);
        assert_eq!(msg, Some(TerminalClientMessage::Resize { cols: 0, rows: 24 }));
    }

    #[test]
    fn invalid_json_returns_none() {
        let msg = parse_terminal_message(r#"{invalid json}"#);
        assert_eq!(msg, None);
    }

    #[test]
    fn partial_resize_object_returns_none() {
        // Missing `rows` field
        let msg = parse_terminal_message(r#"{"type":"resize","cols":80}"#);
        assert_eq!(msg, None);
    }
}
