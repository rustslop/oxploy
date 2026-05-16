#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod bitbucket;
pub mod error;
pub mod gitea;
pub mod github;
pub mod gitlab;
pub mod registry;
pub mod webhook;
pub mod webhook_utils;

pub use bitbucket::BitbucketClient;
pub use error::{ProviderError, reqwest_to_provider_error};
pub use gitea::GiteaClient;
pub use github::GitHubClient;
pub use gitlab::GitLabClient;
pub use registry::RegistryClient;
pub use webhook::{GitProvider, Webhook, WebhookEvent, WebhookEventKind};
pub use webhook_utils::{
    extract_commit_message, extract_image_name, extract_image_tag, extract_image_tag_from_request,
    should_skip_ci,
};
