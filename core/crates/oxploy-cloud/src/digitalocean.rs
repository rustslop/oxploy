//! DigitalOcean: the droplets it makes for Oxploy.
//!
//! Its API is JSON over HTTPS, reached with the token as a bearer, and its
//! lists are paged. A region, a size and an image are each named by a slug,
//! and a droplet is tagged so that it can be found again. Built from the
//! public OpenAPI specification of DigitalOcean.

use reqwest::Method;
use serde_json::{Value, json};

use crate::http::Http;
use crate::read::{
    architecture, counted, encoded, ensure_ssh_key, id_text, key_of, missing, text, version_in,
};
use crate::{
    CloudError, CloudServer, CloudServerStatus, CreateServer, Image, Region, ServerSize, SshKeyRef,
};

/// Where the API is.
pub(crate) const API_BASE: &str = "https://api.digitalocean.com/v2";

/// The environment variable that names another place for the API, so that
/// a stand-in can be used: by the tests of this crate, and by a test bed.
pub const API_BASE_ENV: &str = "OXPLOY_DIGITALOCEAN_API_BASE";

/// How the provider is named in an error.
const NAME: &str = "DigitalOcean";

/// The client for one account.
pub(crate) struct DigitalOcean<'a> {
    http: &'a Http,
    token: &'a str,
}

impl std::fmt::Debug for DigitalOcean<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DigitalOcean").finish_non_exhaustive()
    }
}

impl<'a> DigitalOcean<'a> {
    /// The client of the account that `token` reaches.
    pub(crate) fn new(http: &'a Http, token: &'a str) -> Self {
        Self { http, token }
    }

    /// Ask for the account: the call succeeds when the token reaches it.
    pub(crate) async fn validate(&self) -> Result<(), CloudError> {
        self.http.call(Method::GET, "/account", self.token, None).await.map(|_| ())
    }

    /// The regions droplets can be made in, each by its slug.
    pub(crate) async fn regions(&self) -> Result<Vec<Region>, CloudError> {
        let regions = self.http.list("/regions", "regions", self.token).await?;
        Ok(regions
            .iter()
            .filter(|region| region.get("available").and_then(Value::as_bool) != Some(false))
            .filter_map(|region| {
                Some(Region {
                    name: text(region, "slug")?.to_owned(),
                    city: text(region, "name").unwrap_or_default().to_owned(),
                    country: String::new(),
                })
            })
            .collect())
    }

    /// The sizes droplets can be made with, each in the regions it says.
    pub(crate) async fn sizes(&self, region: Option<&str>) -> Result<Vec<ServerSize>, CloudError> {
        let sizes = self.http.list("/sizes", "sizes", self.token).await?;
        Ok(sizes
            .iter()
            .filter(|size| size.get("available").and_then(Value::as_bool) != Some(false))
            .filter(|size| text(size, "slug").is_some())
            .filter(|size| {
                region.is_none_or(|region| slugs(size, "regions").iter().any(|at| at == region))
            })
            .map(|size| ServerSize {
                name: text(size, "slug").unwrap_or_default().to_owned(),
                cores: counted(size, "vcpus"),
                memory_mb: counted(size, "memory"),
                disk_gb: counted(size, "disk"),
                architecture: String::new(),
                regions: slugs(size, "regions"),
            })
            .collect())
    }

    /// The public system images, each by its slug, as a request names one.
    pub(crate) async fn images(&self) -> Result<Vec<Image>, CloudError> {
        let images = self.http.list("/images?type=distribution", "images", self.token).await?;
        Ok(images
            .iter()
            .filter(|image| image.get("public").and_then(Value::as_bool) != Some(false))
            .filter_map(|image| {
                let slug = text(image, "slug")?;
                Some(Image {
                    architecture: architecture_of(slug),
                    name: slug.to_owned(),
                    os: text(image, "distribution")
                        .or_else(|| text(image, "name"))
                        .unwrap_or_default()
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase(),
                    version: version_in(slug),
                })
            })
            .collect())
    }

    /// The keys of the account.
    pub(crate) async fn ssh_keys(&self) -> Result<Vec<SshKeyRef>, CloudError> {
        let keys = self.http.list("/account/keys", "ssh_keys", self.token).await?;
        keys.iter().map(|key| key_of(key, "public_key", NAME)).collect()
    }

    /// The key of the account that holds `public_key`, uploaded as `name`
    /// where the account has none.
    pub(crate) async fn ensure_ssh_key(
        &self,
        name: &str,
        public_key: &str,
    ) -> Result<SshKeyRef, CloudError> {
        ensure_ssh_key(
            public_key,
            || Box::pin(self.ssh_keys()),
            || Box::pin(self.upload_key(name, public_key)),
        )
        .await
    }

    /// Upload `public_key` as `name`, and say which key it is now.
    async fn upload_key(&self, name: &str, public_key: &str) -> Result<SshKeyRef, CloudError> {
        let body = json!({ "name": name, "public_key": public_key.trim() });
        let answer = self.http.call(Method::POST, "/account/keys", self.token, Some(&body)).await?;
        key_of(answer.get("ssh_key").ok_or_else(|| missing(NAME, "ssh key"))?, "public_key", NAME)
    }

    /// Create a droplet, with the keys, the cloud-init script and the tags
    /// it was asked with. The answer says which droplet is being made.
    pub(crate) async fn create_server(
        &self,
        request: &CreateServer<'_>,
    ) -> Result<CloudServer, CloudError> {
        let keys: Vec<Value> = request
            .ssh_key_ids
            .iter()
            .map(|id| id.parse::<u64>().map_or_else(|_| Value::from(*id), Value::from))
            .collect();
        let mut body = json!({
            "name": request.name,
            "region": request.region,
            "size": request.size,
            "image": request.image,
            "ssh_keys": keys,
            "tags": tags(request),
        });
        if let Some(script) = request.cloud_init {
            body["user_data"] = Value::String(script.to_owned());
        }
        let answer = self.http.call(Method::POST, "/droplets", self.token, Some(&body)).await?;
        parse_droplet(answer.get("droplet").ok_or_else(|| missing(NAME, "droplet"))?)
    }

    /// The droplets that carry the tag `label` with `value`, as the API
    /// lists them for that tag.
    pub(crate) async fn find_servers(
        &self,
        label: &str,
        value: &str,
    ) -> Result<Vec<CloudServer>, CloudError> {
        let path = format!("/droplets?tag_name={}", encoded(&format!("{label}:{value}")));
        self.http.list(&path, "droplets", self.token).await?.iter().map(parse_droplet).collect()
    }

    /// What the provider says of the droplet `id`.
    pub(crate) async fn server(&self, id: &str) -> Result<CloudServer, CloudError> {
        let answer = self
            .http
            .call(Method::GET, &format!("/droplets/{}", encoded(id)), self.token, None)
            .await?;
        parse_droplet(answer.get("droplet").ok_or_else(|| missing(NAME, "droplet"))?)
    }

    /// Delete the droplet `id`. One that is gone already is gone.
    pub(crate) async fn delete_server(&self, id: &str) -> Result<(), CloudError> {
        let path = format!("/droplets/{}", encoded(id));
        match self.http.call(Method::DELETE, &path, self.token, None).await {
            Ok(_) | Err(CloudError::NotFound { .. }) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// The tags a droplet is given for the labels it was asked with, each as
/// `label:value`: a tag is `env:prod` as the API writes one.
fn tags(request: &CreateServer<'_>) -> Vec<String> {
    request.labels.iter().map(|(label, value)| format!("{label}:{value}")).collect()
}

/// The architecture an image's slug ends with, where it ends with one:
/// `ubuntu-24-04-x64` is `x86`.
fn architecture_of(slug: &str) -> String {
    match slug.rsplit('-').next() {
        Some("x64" | "amd64" | "arm64" | "aarch64" | "x86") => {
            architecture(slug.rsplit('-').next().unwrap_or_default())
        }
        _ => String::new(),
    }
}

/// The slugs under `key`, as the answer lists them.
fn slugs(object: &Value, key: &str) -> Vec<String> {
    object
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|slug| !slug.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The droplet of an answer, read by what may be missing while it is made.
fn parse_droplet(droplet: &Value) -> Result<CloudServer, CloudError> {
    Ok(CloudServer {
        id: id_text(droplet.get("id").ok_or_else(|| missing(NAME, "droplet id"))?)
            .ok_or_else(|| missing(NAME, "droplet id"))?,
        name: text(droplet, "name").unwrap_or_default().to_owned(),
        status: match text(droplet, "status") {
            Some("new") => CloudServerStatus::Initializing,
            Some("active") => CloudServerStatus::Running,
            Some("off" | "archive") => CloudServerStatus::Off,
            _ => CloudServerStatus::Unknown,
        },
        ipv4: droplet
            .pointer("/networks/v4")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|network| network.get("type").and_then(Value::as_str) == Some("public"))
            .and_then(|network| text(network, "ip_address"))
            .map(str::to_owned),
        region: droplet
            .pointer("/region/slug")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        size: text(droplet, "size_slug").unwrap_or_default().to_owned(),
        image: droplet
            .pointer("/image/slug")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        created: text(droplet, "created_at").map(str::to_owned),
    })
}
