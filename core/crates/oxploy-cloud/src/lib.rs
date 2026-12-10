#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod digitalocean;
pub mod hetzner;
pub mod hostinger;
mod http;
mod read;
pub mod vultr;

use std::fmt;

use serde::{Deserialize, Serialize};
use tracing::instrument;

/// The label a server is given that says which server of Oxploy it is.
pub const LABEL_SERVER_ID: &str = "oxploy-server-id";

/// Why a call to a cloud provider did not do what was asked.
#[derive(Debug, thiserror::Error)]
pub enum CloudError {
    /// The provider's API could not be reached at all.
    #[error("the {provider} API could not be reached: {source}")]
    Transport {
        /// The provider.
        provider: &'static str,
        /// What went wrong on the way.
        #[source]
        source: reqwest::Error,
    },
    /// The provider's API did not answer in time.
    #[error("the {provider} API did not answer in time")]
    Timeout {
        /// The provider.
        provider: &'static str,
    },
    /// The token does not reach the account.
    #[error("{provider} did not accept the token: {message}")]
    Unauthorized {
        /// The provider.
        provider: &'static str,
        /// What it said.
        message: String,
    },
    /// The request was refused: it would be refused again.
    #[error("the {provider} API refused the request ({code}): {message}")]
    Refused {
        /// The provider.
        provider: &'static str,
        /// The HTTP status of the answer.
        status: u16,
        /// The code the provider gave.
        code: String,
        /// What it said.
        message: String,
    },
    /// The provider could not do it now, and may another time.
    #[error("the {provider} API could not do it ({code}): {message}")]
    Failed {
        /// The provider.
        provider: &'static str,
        /// The HTTP status of the answer.
        status: u16,
        /// The code the provider gave.
        code: String,
        /// What it said.
        message: String,
    },
    /// The provider has no such server.
    #[error("there is no such server at {provider}")]
    NotFound {
        /// The provider.
        provider: &'static str,
    },
    /// The provider rate limited the token, again after waiting.
    #[error("the {provider} API is rate limiting this token; ask again in about {} second(s)", retry_after_secs.unwrap_or(60))]
    RateLimited {
        /// The provider.
        provider: &'static str,
        /// How long the provider asked to wait.
        retry_after_secs: Option<u64>,
    },
    /// The answer was not what the API documents.
    #[error("the {provider} API answered something other than what was asked for: {message}")]
    Protocol {
        /// The provider.
        provider: &'static str,
        /// What was wrong with it.
        message: String,
    },
    /// The provider took the order and has not made the server: nothing was
    /// refused, and it may say later that there is one.
    #[error("the {provider} API took the order and has not made the server ({code}): {message}")]
    Accepted {
        /// The provider.
        provider: &'static str,
        /// The HTTP status of the answer.
        status: u16,
        /// The code the provider gave.
        code: String,
        /// What it said.
        message: String,
    },
    /// The provider gives its servers no label or tag, so one cannot be
    /// looked for by a label.
    #[error(
        "the {provider} API gives a server no label or tag, so one cannot be looked for by its label"
    )]
    NoLabels {
        /// The provider.
        provider: &'static str,
    },
    /// The HTTP client could not be made.
    #[error("the HTTP client for {provider} could not be made: {source}")]
    Client {
        /// The provider.
        provider: &'static str,
        /// Why.
        #[source]
        source: reqwest::Error,
    },
}

impl CloudError {
    /// Whether the request was refused for a reason another attempt would
    /// meet as well: a token that is not accepted, or an input the provider
    /// will not take. What was asked for was not done. A call that failed
    /// any other way may still have been granted.
    #[must_use]
    pub fn is_definitive(&self) -> bool {
        matches!(self, Self::Unauthorized { .. } | Self::Refused { .. })
    }

    /// Whether the provider said it has no such server.
    #[must_use]
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound { .. })
    }

    /// Whether the provider took an order whose server it has not made:
    /// [`CloudError::Accepted`], which says that none is known of yet.
    #[must_use]
    pub fn is_accepted(&self) -> bool {
        matches!(self, Self::Accepted { .. })
    }
}

/// A cloud that creates a server for Oxploy to manage.
///
/// Every call goes through one of these, and each method of
/// [`CloudClient`] dispatches on it with a `match`: a provider added behind
/// the enum is one more arm in each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudProvider {
    /// Hetzner Cloud.
    Hetzner,
    /// Vultr.
    Vultr,
    /// DigitalOcean.
    DigitalOcean,
    /// Hostinger.
    Hostinger,
}

impl CloudProvider {
    /// Every provider, in the order a form lists them.
    pub const ALL: [Self; 4] = [Self::Hetzner, Self::Vultr, Self::DigitalOcean, Self::Hostinger];

    /// The provider a request names, as [`CloudProvider::as_str`] spells it.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim() {
            "hetzner" => Some(Self::Hetzner),
            "vultr" => Some(Self::Vultr),
            "digitalocean" => Some(Self::DigitalOcean),
            "hostinger" => Some(Self::Hostinger),
            _ => None,
        }
    }

    /// The name the column stores and JSON sends.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hetzner => "hetzner",
            Self::Vultr => "vultr",
            Self::DigitalOcean => "digitalocean",
            Self::Hostinger => "hostinger",
        }
    }

    /// How the provider is named to a user.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hetzner => "Hetzner",
            Self::Vultr => "Vultr",
            Self::DigitalOcean => "DigitalOcean",
            Self::Hostinger => "Hostinger",
        }
    }

    /// How the server of Oxploy `server_id` is marked at this provider, for
    /// someone looking for it there by hand.
    #[must_use]
    pub fn marked(self, server_id: &str) -> String {
        match self {
            Self::Hetzner => format!("a server labelled {LABEL_SERVER_ID}={server_id}"),
            Self::Vultr => format!("an instance tagged {LABEL_SERVER_ID}:{server_id}"),
            Self::DigitalOcean => format!("a droplet tagged {LABEL_SERVER_ID}:{server_id}"),
            Self::Hostinger => format!(
                "a virtual machine Hostinger gives no label or tag: look for one bought when the \
                 job started, in hPanel, and remember that it is {server_id} at Oxploy"
            ),
        }
    }

    /// Whether a cloud-init script given to the provider may be a
    /// cloud-config. Hostinger runs a shell script alone.
    #[must_use]
    pub const fn takes_cloud_config(self) -> bool {
        matches!(self, Self::Hetzner | Self::Vultr | Self::DigitalOcean)
    }

    /// What deleting a server at this provider does where it does not
    /// delete it now: `None` where it does.
    #[must_use]
    pub const fn delete_note(self) -> Option<&'static str> {
        match self {
            Self::Hostinger => Some(
                "Hostinger was asked not to renew the virtual machine: it stays, and is reachable, \
                 until the period paid for ends",
            ),
            Self::Hetzner | Self::Vultr | Self::DigitalOcean => None,
        }
    }

    /// A client that speaks to an account of the provider with `token`.
    ///
    /// # Errors
    ///
    /// [`CloudError::Client`] when the HTTP client cannot be built.
    pub fn client(self, token: impl Into<String>) -> Result<CloudClient, CloudError> {
        CloudClient::new(self, token.into())
    }
}

impl fmt::Display for CloudProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A client for one account of one cloud provider.
///
/// Its `Debug` does not print the token, and no method logs it.
#[derive(Clone)]
pub struct CloudClient {
    provider: CloudProvider,
    token: String,
    http: http::Http,
}

impl fmt::Debug for CloudClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CloudClient").field("provider", &self.provider).finish_non_exhaustive()
    }
}

impl CloudClient {
    /// The client for the account of `provider` that `token` reaches.
    ///
    /// # Errors
    ///
    /// [`CloudError::Client`] when the HTTP client cannot be built.
    pub fn new(provider: CloudProvider, token: String) -> Result<Self, CloudError> {
        Ok(Self { provider, token, http: http::Http::new(provider)? })
    }

    /// Which provider this client speaks to.
    #[must_use]
    pub const fn provider(&self) -> CloudProvider {
        self.provider
    }

    fn hetzner(&self) -> hetzner::Hetzner<'_> {
        hetzner::Hetzner::new(&self.http, &self.token)
    }

    fn vultr(&self) -> vultr::Vultr<'_> {
        vultr::Vultr::new(&self.http, &self.token)
    }

    fn digitalocean(&self) -> digitalocean::DigitalOcean<'_> {
        digitalocean::DigitalOcean::new(&self.http, &self.token)
    }

    fn hostinger(&self) -> hostinger::Hostinger<'_> {
        hostinger::Hostinger::new(&self.http, &self.token)
    }

    /// Ask the provider whether the token reaches the account.
    ///
    /// # Errors
    ///
    /// [`CloudError::Unauthorized`] when the token is not accepted, and the
    /// other variants of [`CloudError`] when the API could not answer.
    #[instrument(skip_all, fields(provider = self.provider.as_str()))]
    pub async fn validate(&self) -> Result<(), CloudError> {
        match self.provider {
            CloudProvider::Hetzner => self.hetzner().validate().await,
            CloudProvider::Vultr => self.vultr().validate().await,
            CloudProvider::DigitalOcean => self.digitalocean().validate().await,
            CloudProvider::Hostinger => self.hostinger().validate().await,
        }
    }

    /// The regions a server can be created in.
    ///
    /// # Errors
    ///
    /// Any variant of [`CloudError`].
    #[instrument(skip_all, fields(provider = self.provider.as_str()))]
    pub async fn regions(&self) -> Result<Vec<Region>, CloudError> {
        match self.provider {
            CloudProvider::Hetzner => self.hetzner().regions().await,
            CloudProvider::Vultr => self.vultr().regions().await,
            CloudProvider::DigitalOcean => self.digitalocean().regions().await,
            CloudProvider::Hostinger => self.hostinger().regions().await,
        }
    }

    /// The sizes a server can be created with: those that can be ordered,
    /// in `region` where one is named and in any region otherwise.
    ///
    /// # Errors
    ///
    /// Any variant of [`CloudError`].
    #[instrument(skip_all, fields(provider = self.provider.as_str(), region = ?region))]
    pub async fn sizes(&self, region: Option<&str>) -> Result<Vec<ServerSize>, CloudError> {
        match self.provider {
            CloudProvider::Hetzner => self.hetzner().sizes(region).await,
            CloudProvider::Vultr => self.vultr().sizes(region).await,
            CloudProvider::DigitalOcean => self.digitalocean().sizes(region).await,
            CloudProvider::Hostinger => self.hostinger().sizes(region).await,
        }
    }

    /// The system images a server can start from.
    ///
    /// # Errors
    ///
    /// Any variant of [`CloudError`].
    #[instrument(skip_all, fields(provider = self.provider.as_str()))]
    pub async fn images(&self) -> Result<Vec<Image>, CloudError> {
        match self.provider {
            CloudProvider::Hetzner => self.hetzner().images().await,
            CloudProvider::Vultr => self.vultr().images().await,
            CloudProvider::DigitalOcean => self.digitalocean().images().await,
            CloudProvider::Hostinger => self.hostinger().images().await,
        }
    }

    /// The SSH keys of the account.
    ///
    /// # Errors
    ///
    /// Any variant of [`CloudError`].
    #[instrument(skip_all, fields(provider = self.provider.as_str()))]
    pub async fn ssh_keys(&self) -> Result<Vec<SshKeyRef>, CloudError> {
        match self.provider {
            CloudProvider::Hetzner => self.hetzner().ssh_keys().await,
            CloudProvider::Vultr => self.vultr().ssh_keys().await,
            CloudProvider::DigitalOcean => self.digitalocean().ssh_keys().await,
            CloudProvider::Hostinger => self.hostinger().ssh_keys().await,
        }
    }

    /// The key of the account that holds `public_key`, uploaded as `name`
    /// where the account has none.
    ///
    /// # Errors
    ///
    /// Any variant of [`CloudError`].
    #[instrument(skip_all, fields(provider = self.provider.as_str()))]
    pub async fn ensure_ssh_key(
        &self,
        name: &str,
        public_key: &str,
    ) -> Result<SshKeyRef, CloudError> {
        match self.provider {
            CloudProvider::Hetzner => self.hetzner().ensure_ssh_key(name, public_key).await,
            CloudProvider::Vultr => self.vultr().ensure_ssh_key(name, public_key).await,
            CloudProvider::DigitalOcean => {
                self.digitalocean().ensure_ssh_key(name, public_key).await
            }
            CloudProvider::Hostinger => {
                std::future::ready(Ok(hostinger::Hostinger::key_to_give(name, public_key))).await
            }
        }
    }

    /// Create a server, and say which one the provider made.
    ///
    /// The provider is asked once. A call that fails without a refusal may
    /// still have created the server: [`CloudClient::find_servers`] says, by
    /// the labels it was asked with.
    ///
    /// # Errors
    ///
    /// Any variant of [`CloudError`].
    #[instrument(skip_all, fields(provider = self.provider.as_str()))]
    pub async fn create_server(
        &self,
        request: &CreateServer<'_>,
    ) -> Result<CloudServer, CloudError> {
        match self.provider {
            CloudProvider::Hetzner => self.hetzner().create_server(request).await,
            CloudProvider::Vultr => self.vultr().create_server(request).await,
            CloudProvider::DigitalOcean => self.digitalocean().create_server(request).await,
            CloudProvider::Hostinger => self.hostinger().create_server(request).await,
        }
    }

    /// The servers of the account that carry the label `label` with the
    /// value `value`.
    ///
    /// # Errors
    ///
    /// [`CloudError::NoLabels`] where the provider gives its servers no
    /// label or tag, and the other variants of [`CloudError`] when the API
    /// could not answer.
    #[instrument(skip_all, fields(provider = self.provider.as_str(), label))]
    pub async fn find_servers(
        &self,
        label: &str,
        value: &str,
    ) -> Result<Vec<CloudServer>, CloudError> {
        match self.provider {
            CloudProvider::Hetzner => self.hetzner().find_servers(label, value).await,
            CloudProvider::Vultr => self.vultr().find_servers(label, value).await,
            CloudProvider::DigitalOcean => self.digitalocean().find_servers(label, value).await,
            CloudProvider::Hostinger => {
                std::future::ready(Err(hostinger::Hostinger::no_labels())).await
            }
        }
    }

    /// What the provider says of the server `id`.
    ///
    /// # Errors
    ///
    /// [`CloudError::NotFound`] when the provider has no such server, and
    /// the other variants of [`CloudError`] when the API could not answer.
    #[instrument(skip_all, fields(provider = self.provider.as_str(), server_id))]
    pub async fn server(&self, id: &str) -> Result<CloudServer, CloudError> {
        match self.provider {
            CloudProvider::Hetzner => self.hetzner().server(id).await,
            CloudProvider::Vultr => self.vultr().server(id).await,
            CloudProvider::DigitalOcean => self.digitalocean().server(id).await,
            CloudProvider::Hostinger => self.hostinger().server(id).await,
        }
    }

    /// Delete the server `id` at the provider. One that is gone already is
    /// gone.
    ///
    /// # Errors
    ///
    /// Any variant of [`CloudError`] other than [`CloudError::NotFound`].
    #[instrument(skip_all, fields(provider = self.provider.as_str(), server_id))]
    pub async fn delete_server(&self, id: &str) -> Result<(), CloudError> {
        match self.provider {
            CloudProvider::Hetzner => self.hetzner().delete_server(id).await,
            CloudProvider::Vultr => self.vultr().delete_server(id).await,
            CloudProvider::DigitalOcean => self.digitalocean().delete_server(id).await,
            CloudProvider::Hostinger => self.hostinger().delete_server(id).await,
        }
    }
}

/// A region a server can be created in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Region {
    /// Its name at the provider, as a request names it: `fsn1`.
    pub name: String,
    /// The city it is in.
    pub city: String,
    /// The country it is in, as two letters.
    pub country: String,
}

/// A size a server can be created with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerSize {
    /// Its name at the provider, as a request names it: `cx22`.
    pub name: String,
    /// Its CPU cores.
    pub cores: u32,
    /// Its memory, in mebibytes.
    pub memory_mb: u32,
    /// Its disk, in gibibytes.
    pub disk_gb: u32,
    /// The architectures its machines run: `x86`, `arm64`, or both.
    pub architecture: String,
    /// The regions it can be ordered in.
    pub regions: Vec<String>,
}

/// A system image a server can start from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    /// Its name at the provider, as a request names it: `ubuntu-24.04`.
    pub name: String,
    /// The distribution: `ubuntu`, `debian`, `fedora` or another.
    pub os: String,
    /// The version of that distribution, where the provider says.
    pub version: Option<String>,
    /// The architecture it runs on.
    pub architecture: String,
}

/// An SSH key of the account at the provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshKeyRef {
    /// Its id at the provider.
    pub id: String,
    /// Its name there.
    pub name: String,
    /// The public key it holds.
    pub public_key: String,
}

/// What the provider says of a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloudServerStatus {
    /// Created, and not yet handed to the guest.
    Initializing,
    /// Switching on.
    Starting,
    /// Running.
    Running,
    /// Switching off.
    Stopping,
    /// Switched off.
    Off,
    /// Being deleted.
    Deleting,
    /// Its image is being replaced.
    Rebuilding,
    /// Being moved to another location.
    Migrating,
    /// The provider says nothing of it: there is no such server.
    Gone,
    /// A state this does not know.
    Unknown,
}

impl CloudServerStatus {
    /// The name the column stores and JSON sends.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Initializing => "initializing",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Stopping => "stopping",
            Self::Off => "off",
            Self::Deleting => "deleting",
            Self::Rebuilding => "rebuilding",
            Self::Migrating => "migrating",
            Self::Gone => "gone",
            Self::Unknown => "unknown",
        }
    }
}

/// A server the provider made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloudServer {
    /// Its id at the provider.
    pub id: String,
    /// Its name there.
    pub name: String,
    /// What the provider last said of it.
    pub status: CloudServerStatus,
    /// Its public IPv4 address, once the provider gave it one.
    pub ipv4: Option<String>,
    /// The region it is in.
    pub region: String,
    /// Its size.
    pub size: String,
    /// The image it was made from, as the provider names it now.
    pub image: String,
    /// When the provider made it, as it says.
    pub created: Option<String>,
}

/// What is asked of a provider when a server is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreateServer<'a> {
    /// The name the server is given there, a hostname.
    pub name: &'a str,
    /// The region: one of [`CloudClient::regions`].
    pub region: &'a str,
    /// The size: one of [`CloudClient::sizes`].
    pub size: &'a str,
    /// The image: one of [`CloudClient::images`].
    pub image: &'a str,
    /// The keys at the provider the server may be logged in with.
    pub ssh_key_ids: &'a [&'a str],
    /// The cloud-init script the server runs as it starts, if any.
    pub cloud_init: Option<&'a str>,
    /// The labels the server carries, so that it can be found again.
    pub labels: &'a [(&'a str, &'a str)],
}
