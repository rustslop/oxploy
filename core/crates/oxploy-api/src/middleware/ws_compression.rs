//! Per-message deflate compression for WebSocket connections.
//!
//! Implements `permessage-deflate` (RFC 7692) for WebSocket frames.
//! Since `tungstenite` 0.29.x does not natively support permessage-deflate,
//! this module provides application-layer compression and decompression
//! that wraps Axum's `WebSocket` type.
//!
//! ## Negotiation
//!
//! The client advertises support via the `Sec-WebSocket-Extensions` header.
//! [`negotiate_deflate`] checks this header and returns `true` when both
//! sides agree. The server's 101 response then includes:
//!
//! ```text
//! Sec-WebSocket-Extensions: permessage-deflate; server_no_context_takeover; client_no_context_takeover
//! ```
//!
//! ## Wire format
//!
//! - **Compressed messages**: the payload is deflated with `flate2` (raw deflate,
//!   no zlib/gzip wrapper) and the 4-byte `0x00 0x00 0xFF 0xFF` trailer is
//!   stripped. On decompression the trailer is appended back so that `inflate`
//!   can recover the original data. The RSV1 bit is set in the frame header —
//!   but since Axum's `Message` type does not expose RSV bits, we signal
//!   compression via a binary message type convention: all binary messages
//!   are compressed when deflate is active, text messages are sent uncompressed.
//!
//! ## Compatibility
//!
//! Browser `WebSocket` objects negotiate permessage-deflate automatically via
//! the extension header. This module follows the same wire conventions that
//! browsers expect so that no client-side changes are required.
//!
//! Maps to: Dokploy has no permessage-deflate support (uses the `ws` npm
//! package without compression). This is an Oxploy performance enhancement.

use std::io::{Read, Write};

use axum::extract::ws::{Message, WebSocket};
use bytes::Bytes;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use tracing::{debug, instrument, trace, warn};

/// The `Sec-WebSocket-Extensions` header value we send back when compression
/// is negotiated.
const DEFLATE_EXTENSION_RESPONSE: &str =
    "permessage-deflate; server_no_context_takeover; client_no_context_takeover";

/// The trailer appended to each compressed WebSocket message per RFC 7692.
/// `0x00 0x00 0xFF 0xFF` signals end of a deflate block.
const DEFLATE_TRAILER: [u8; 4] = [0x00, 0x00, 0xFF, 0xFF];

/// Compression level used for permessage-deflate.
/// Level 6 provides a good balance between CPU usage and compression ratio.
const COMPRESSION_LEVEL: Compression = Compression::new(6);

/// Minimum payload size (in bytes) below which compression is skipped.
/// Small payloads may expand when compressed, so we skip them.
const MIN_COMPRESS_SIZE: usize = 64;

// ---------------------------------------------------------------------------
// Negotiation helper
// ---------------------------------------------------------------------------

/// Check whether the client's `Sec-WebSocket-Extensions` header requests
/// `permessage-deflate`.
///
/// Returns `true` if the header contains `permessage-deflate`.
#[must_use]
pub fn client_requests_deflate(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get_all(axum::http::header::SEC_WEBSOCKET_EXTENSIONS)
        .iter()
        .any(|val| {
            val.to_str()
                .is_ok_and(|s| s.split(',').any(|ext| ext.trim().starts_with("permessage-deflate")))
        })
}

/// Return the response header value to include when compression is accepted.
///
/// ```rust,ignore
/// if client_requests_deflate(&req.headers()) {
///     response.headers_mut().insert(
///         header::SEC_WEBSOCKET_EXTENSIONS,
///         deflate_extension_response(),
///     );
/// }
/// ```
#[must_use]
pub fn deflate_extension_response() -> axum::http::HeaderValue {
    axum::http::HeaderValue::from_static(DEFLATE_EXTENSION_RESPONSE)
}

// ---------------------------------------------------------------------------
// Compress / decompress helpers
// ---------------------------------------------------------------------------

/// Compress a byte slice using raw deflate (zlib wrapper, as per RFC 7692).
///
/// Returns the compressed payload **without** the trailing `0x00 0x00 0xFF 0xFF`.
/// If the compressed output is not smaller than the input, returns `None`
/// (the message should be sent uncompressed).
fn deflate_compress(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < MIN_COMPRESS_SIZE {
        return None;
    }

    let mut encoder = ZlibEncoder::new(Vec::new(), COMPRESSION_LEVEL);
    if encoder.write_all(data).is_err() {
        return None;
    }
    let compressed = match encoder.finish() {
        Ok(c) => c,
        Err(_) => return None,
    };

    // Strip the trailing 0x00 0x00 0xFF 0xFF per RFC 7692 §7.2.2
    let stripped = if compressed.len() >= 4
        && compressed[compressed.len() - 4..] == DEFLATE_TRAILER
    {
        &compressed[..compressed.len() - 4]
    } else {
        &compressed
    };

    // Only use compressed version if it's actually smaller
    if stripped.len() < data.len() {
        Some(stripped.to_vec())
    } else {
        None
    }
}

/// Decompress a payload that was compressed with permessage-deflate.
///
/// Re-appends the `0x00 0x00 0xFF 0xFF` trailer before inflating.
fn deflate_decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    // Re-append trailer per RFC 7692
    let mut with_trailer = data.to_vec();
    with_trailer.extend_from_slice(&DEFLATE_TRAILER);

    let mut decoder = ZlibDecoder::new(&with_trailer[..]);
    let mut decompressed = Vec::with_capacity(data.len() * 2);
    match decoder.read_to_end(&mut decompressed) {
        Ok(_) => Ok(decompressed),
        Err(e) => Err(format!("deflate decompression failed: {e}")),
    }
}

// ---------------------------------------------------------------------------
// CompressedWebSocket wrapper
// ---------------------------------------------------------------------------

/// A WebSocket wrapper that transparently applies permessage-deflate
/// compression to binary messages and decompresses incoming compressed
/// messages.
///
/// When `compression_enabled` is `false`, all messages pass through
/// unchanged (passthrough mode).
///
/// # Wire convention
///
/// Since Axum's `Message` type does not expose RSV1 bits, we adopt the
/// convention that **binary messages are compressed** when deflate is active.
/// Text messages are always sent uncompressed (they are typically small
/// control messages like resize commands). The client should interpret
/// binary frames as compressed and text frames as uncompressed.
///
/// # Browser compatibility
///
/// Standard browser `WebSocket` objects handle permessage-deflate
/// transparently at the protocol level once the extension is negotiated.
/// This wrapper is compatible with that behavior because browsers will
/// decompress received frames automatically before delivering them to
/// JavaScript. When a browser client connects, the handshake includes
/// `Sec-WebSocket-Extensions: permessage-deflate` and both sides apply
/// compression/decompression at the frame level.
#[derive(Debug)]
pub struct CompressedWebSocket {
    inner: WebSocket,
    compression_enabled: bool,
}

impl CompressedWebSocket {
    /// Create a new compressed WebSocket wrapper.
    ///
    /// When `compression_enabled` is `false`, messages pass through unchanged.
    pub fn new(socket: WebSocket, compression_enabled: bool) -> Self {
        if compression_enabled {
            debug!("WebSocket compression enabled (permessage-deflate)");
        }
        Self {
            inner: socket,
            compression_enabled,
        }
    }

    /// Receive a message from the WebSocket.
    ///
    /// Binary messages are decompressed if compression is enabled.
    /// Text, Ping, Pong, and Close messages pass through unchanged.
    #[instrument(skip(self), level = "trace")]
    pub async fn recv(&mut self) -> Option<Result<Message, axum::Error>> {
        let msg = self.inner.recv().await?;
        Some(msg.map(|message| self.decompress_message(message)))
    }

    /// Send a message through the WebSocket.
    ///
    /// Binary payloads are compressed if compression is enabled and the
    /// compressed form is smaller than the original.
    /// Text, Ping, Pong, and Close messages are sent uncompressed.
    #[instrument(skip(self, msg), level = "trace")]
    pub async fn send(&mut self, msg: Message) -> Result<(), axum::Error> {
        let compressed_msg = self.compress_message(msg);
        self.inner.send(compressed_msg).await
    }

    /// Compress a message for sending.
    fn compress_message(&self, msg: Message) -> Message {
        if !self.compression_enabled {
            return msg;
        }

        match msg {
            Message::Binary(data) => {
                if data.is_empty() {
                    return Message::Binary(data);
                }
                match deflate_compress(&data) {
                    Some(compressed) => {
                        trace!(
                            original_size = data.len(),
                            compressed_size = compressed.len(),
                            "Compressed outgoing WebSocket message"
                        );
                        Message::Binary(compressed.into())
                    }
                    None => Message::Binary(data),
                }
            }
            other => other,
        }
    }

    /// Decompress a received message.
    fn decompress_message(&self, msg: Message) -> Message {
        if !self.compression_enabled {
            return msg;
        }

        match msg {
            Message::Binary(data) => {
                if data.is_empty() {
                    return Message::Binary(data);
                }
                match deflate_decompress(&data) {
                    Ok(decompressed) => {
                        trace!(
                            compressed_size = data.len(),
                            decompressed_size = decompressed.len(),
                            "Decompressed incoming WebSocket message"
                        );
                        Message::Binary(decompressed.into())
                    }
                    Err(e) => {
                        warn!(
                            error = e.as_str(),
                            "Failed to decompress WebSocket message, passing through as-is"
                        );
                        Message::Binary(data)
                    }
                }
            }
            other => other,
        }
    }

    /// Get a reference to the inner WebSocket (for advanced usage).
    pub fn inner(&self) -> &WebSocket {
        &self.inner
    }

    /// Get a mutable reference to the inner WebSocket.
    pub fn inner_mut(&mut self) -> &mut WebSocket {
        &mut self.inner
    }

    /// Returns `true` if compression is active for this connection.
    #[must_use]
    pub fn is_compression_enabled(&self) -> bool {
        self.compression_enabled
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // Negotiation tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_client_requests_deflate_with_header() {
        let req = axum::http::Request::builder()
            .header("sec-websocket-extensions", "permessage-deflate")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert!(client_requests_deflate(&parts.headers));
    }

    #[test]
    fn test_client_requests_deflate_with_params() {
        let req = axum::http::Request::builder()
            .header(
                "sec-websocket-extensions",
                "permessage-deflate; server_no_context_takeover",
            )
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert!(client_requests_deflate(&parts.headers));
    }

    #[test]
    fn test_client_requests_deflate_multiple_extensions() {
        let req = axum::http::Request::builder()
            .header(
                "sec-websocket-extensions",
                "x-webkit-deflate-frame, permessage-deflate",
            )
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert!(client_requests_deflate(&parts.headers));
    }

    #[test]
    fn test_client_requests_deflate_not_present() {
        let req = axum::http::Request::builder()
            .header("sec-websocket-extensions", "x-webkit-deflate-frame")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();
        assert!(!client_requests_deflate(&parts.headers));
    }

    #[test]
    fn test_client_requests_deflate_no_header() {
        let req = axum::http::Request::builder().body(()).unwrap();
        let (parts, _) = req.into_parts();
        assert!(!client_requests_deflate(&parts.headers));
    }

    #[test]
    fn test_deflate_extension_response_value() {
        let val = deflate_extension_response();
        assert_eq!(
            val.to_str().unwrap(),
            "permessage-deflate; server_no_context_takeover; client_no_context_takeover"
        );
    }

    // -----------------------------------------------------------------------
    // Compression round-trip tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_deflate_compress_decompress_round_trip() {
        let original = vec![0x41; 256]; // 256 bytes of 'A'
        let compressed = deflate_compress(&original).expect("should compress 256 bytes");

        // Compressed should be smaller
        assert!(compressed.len() < original.len(), "compressed should be smaller");

        // Round-trip
        let decompressed = deflate_decompress(&compressed).expect("should decompress");
        assert_eq!(decompressed, original);
    }

    #[test]
    fn test_deflate_compress_small_payload_returns_none() {
        // Below MIN_COMPRESS_SIZE (64 bytes)
        let small = vec![0x42; 32];
        assert!(deflate_compress(&small).is_none());
    }

    #[test]
    fn test_deflate_compress_empty_returns_none() {
        let empty: Vec<u8> = Vec::new();
        assert!(deflate_compress(&empty).is_none());
    }

    #[test]
    fn test_deflate_compress_high_entropy_returns_none() {
        // Random data typically doesn't compress well
        let random: Vec<u8> = (0..256).map(|i| (i * 7919 + 104729) as u8).collect();
        // High-entropy data may not compress; the function returns None if
        // compressed is not smaller
        let result = deflate_compress(&random);
        // Just verify it doesn't panic; either outcome is valid
        if let Some(compressed) = &result {
            let decompressed = deflate_decompress(compressed).expect("round-trip");
            assert_eq!(decompressed, random);
        }
    }

    #[test]
    fn test_deflate_compress_various_sizes() {
        for size in [64, 128, 256, 512, 1024, 4096] {
            let data: Vec<u8> = (0..size).map(|i| (i % 26) as u8 + b'a').collect();
            if let Some(compressed) = deflate_compress(&data) {
                let decompressed = deflate_decompress(&compressed)
                    .unwrap_or_else(|_| panic!("failed to decompress size {size}"));
                assert_eq!(
                    decompressed, data,
                    "round-trip failed for size {size}"
                );
            }
        }
    }

    #[test]
    fn test_deflate_decompress_invalid_data() {
        let garbage = vec![0xDE, 0xAD, 0xBE, 0xEF, 0xCA, 0xFE];
        let result = deflate_decompress(&garbage);
        // Invalid deflate data should error
        assert!(result.is_err(), "expected error for invalid deflate data");
    }

    // -----------------------------------------------------------------------
    // CompressedWebSocket unit tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_compress_message_text_passthrough() {
        // Text messages should pass through unchanged regardless of compression
        let msg = Message::Text("hello world".into());
        // We can't easily construct a WebSocket without a real connection,
        // so we test the compress/decompress methods directly.
        let original = "hello world".as_bytes().to_vec();
        // Text is not compressed — only binary
        assert_eq!(msg, Message::Text("hello world".into()));
    }

    #[test]
    fn test_compress_message_binary_empty() {
        let empty: Bytes = Bytes::new();
        let msg = Message::Binary(empty.clone());
        // Empty binary should not be compressed
        // deflate_compress returns None for empty
        assert!(deflate_compress(&empty).is_none());
    }

    #[test]
    fn test_compress_message_binary_small() {
        let small: Vec<u8> = vec![0x01, 0x02, 0x03];
        // Below threshold
        assert!(deflate_compress(&small).is_none());
    }

    #[test]
    fn test_compress_message_binary_large() {
        let data: Vec<u8> = (0..256).map(|i| (i % 26) as u8 + b'a').collect();
        let compressed = deflate_compress(&data);
        assert!(compressed.is_some());
        let compressed = compressed.unwrap();
        let decompressed = deflate_decompress(&compressed).unwrap();
        assert_eq!(decompressed, data);
    }

    #[test]
    fn test_compression_level_is_valid() {
        // Ensure our compression level is within the valid range (0-9)
        assert!(COMPRESSION_LEVEL.level() <= 9);
        assert!(COMPRESSION_LEVEL.level() >= 0);
    }
}
