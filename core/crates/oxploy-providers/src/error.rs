//! Error types for the providers layer.

#![allow(clippy::redundant_closure)]

/// Errors that can occur when interacting with external providers.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ProviderError {
    /// The provider API returned an error response.
    #[error("API error from {provider}: {status} - {message}")]
    Api {
        /// The provider that returned the error.
        provider: String,
        /// HTTP status code.
        status: u16,
        /// Error message from the provider.
        message: String,
    },

    /// Authentication or authorization failed.
    #[error("authentication failed for {provider}: {reason}")]
    Auth {
        /// The provider that rejected the credentials.
        provider: String,
        /// Reason for the auth failure.
        reason: String,
    },

    /// The requested resource was not found.
    #[error("resource not found in {provider}: {resource}")]
    NotFound {
        /// The provider queried.
        provider: String,
        /// The resource that was not found.
        resource: String,
    },

    /// Rate limit exceeded.
    #[error("rate limit exceeded for {provider}: {details}")]
    RateLimit {
        /// The provider that rate-limited the request.
        provider: String,
        /// Details about the rate limit.
        details: String,
    },

    /// A network-level error occurred.
    #[error("network error contacting {provider}: {reason}")]
    Network {
        /// The provider that could not be reached.
        provider: String,
        /// Description of the network error.
        #[source]
        reason: Box<dyn std::error::Error + Send + Sync + 'static>,
    },

    /// Deserialization / parsing error.
    #[error("failed to parse response from {provider}: {reason}")]
    Parse {
        /// The provider whose response could not be parsed.
        provider: String,
        /// Reason for the parse failure.
        reason: String,
    },

    /// Webhook signature verification failed.
    #[error("invalid webhook signature for {provider}: {reason}")]
    InvalidSignature {
        /// The provider whose webhook signature could not be verified.
        provider: String,
        /// Reason for the verification failure.
        reason: String,
    },
}

/// Helper to wrap a reqwest error into a [`ProviderError`].
pub fn reqwest_to_provider_error(provider: &str, err: reqwest::Error) -> ProviderError {
    if let Some(status) = err.status() {
        let code = status.as_u16();
        if code == 401 || code == 403 {
            return ProviderError::Auth { provider: provider.to_owned(), reason: err.to_string() };
        }
        if code == 404 {
            return ProviderError::NotFound {
                provider: provider.to_owned(),
                resource: err.url().map(|u| u.to_string()).unwrap_or_default(),
            };
        }
        if code == 429 {
            return ProviderError::RateLimit {
                provider: provider.to_owned(),
                details: err.to_string(),
            };
        }
        ProviderError::Api { provider: provider.to_owned(), status: code, message: err.to_string() }
    } else {
        ProviderError::Network { provider: provider.to_owned(), reason: Box::new(err) }
    }
}
