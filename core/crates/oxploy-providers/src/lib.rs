#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod azure;
pub mod bitbucket;
pub mod connection;
pub mod error;
pub mod file;
pub mod gitea;
pub mod github;
pub mod github_app;
pub mod gitlab;
pub mod registry;
pub mod soft_serve;
pub mod token_refresh;
pub mod vault;
pub mod webhook;

pub use azure::AzureDevOpsClient;
pub use bitbucket::{APP_PASSWORD_DEPRECATION, BitbucketClient, CLONE_TOKEN_USER};
pub use connection::{ConnectionFailure, Refusal};
pub use error::{ProviderError, reqwest_to_provider_error};
pub use gitea::GiteaClient;
pub use github::{GitHubClient, Proposal};
pub use github_app::{AppPermissions, ManifestApp, REQUIRED_PERMISSIONS};
pub use gitlab::GitLabClient;
pub use registry::RegistryClient;
pub use soft_serve::SoftServeWebhookPayload;
pub use token_refresh::{OAuthToken, RefreshError, TokenAccount, TokenError, TokenState};
pub use vault::{SecretManager, SecretManagerClient, VaultError};
pub use webhook::{
    GitProvider, RegistryPush, SignatureHash, Webhook, WebhookEvent, WebhookEventKind,
};
