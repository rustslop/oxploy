//! Notification error types.

use thiserror::Error;

/// Errors that can occur during notification operations.
#[derive(Debug, Error)]
pub enum NotificationError {
    /// An HTTP request to an external notification service failed.
    #[error("HTTP request failed for {channel}: {status} - {body}")]
    Http {
        /// The notification channel that failed.
        channel: String,
        /// HTTP status code.
        status: u16,
        /// Response body excerpt.
        body: String,
    },

    /// Channel configuration is invalid or incomplete.
    #[error("Invalid {channel} configuration: {reason}")]
    Config {
        /// The notification channel.
        channel: String,
        /// Human-readable reason.
        reason: String,
    },

    /// Template rendering failed.
    #[error("Failed to render {channel} template: {reason}")]
    Template {
        /// The notification channel.
        channel: String,
        /// Human-readable reason.
        reason: String,
    },

    /// Sending the notification failed.
    #[error("Failed to send {channel} notification: {reason}")]
    Send {
        /// The notification channel.
        channel: String,
        /// Human-readable reason.
        reason: String,
    },
}

impl NotificationError {
    /// Create an HTTP error from a response status and body.
    pub fn http(channel: impl Into<String>, status: u16, body: impl Into<String>) -> Self {
        Self::Http { channel: channel.into(), status, body: body.into() }
    }

    /// Create a configuration error.
    pub fn config(channel: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Config { channel: channel.into(), reason: reason.into() }
    }

    /// Create a template error.
    pub fn template(channel: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Template { channel: channel.into(), reason: reason.into() }
    }

    /// Create a send error.
    pub fn send(channel: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Send { channel: channel.into(), reason: reason.into() }
    }
}
