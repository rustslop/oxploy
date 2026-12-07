//! Vultr: the instances it makes for Oxploy.
//!
//! Its API is JSON over HTTPS, reached with the token as a bearer, and its
//! lists are paged by a cursor that the page before names. Ids are text
//! there, and the operating system of an instance is chosen by a number.
//! Built from the public API reference of Vultr.

use base64::Engine as _;
use reqwest::Method;
use serde_json::{Value, json};

use crate::http::Http;
use crate::read::{
    architecture, counted, encoded, ensure_ssh_key, id_text, key_of, missing, number, text,
    version_in,
};
use crate::{
    CloudError, CloudServer, CloudServerStatus, CreateServer, Image, Region, ServerSize, SshKeyRef,
};

/// Where the API is.
pub(crate) const API_BASE: &str = "https://api.vultr.com/v2";

/// The environment variable that names another place for the API, so that
/// a stand-in can be used: by the tests of this crate, and by a test bed.
pub const API_BASE_ENV: &str = "OXPLOY_VULTR_API_BASE";

/// How the provider is named in an error.
const NAME: &str = "Vultr";

/// The client for one account.
pub(crate) struct Vultr<'a> {
    http: &'a Http,
    token: &'a str,
}

impl std::fmt::Debug for Vultr<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vultr").finish_non_exhaustive()
    }
}

impl<'a> Vultr<'a> {
    /// The client of the account that `token` reaches.
    pub(crate) fn new(http: &'a Http, token: &'a str) -> Self {
        Self { http, token }
    }

    /// Ask for the account: the call succeeds when the token reaches it.
    pub(crate) async fn validate(&self) -> Result<(), CloudError> {
        self.http.call(Method::GET, "/account", self.token, None).await.map(|_| ())
    }

    /// The regions, each by its id.
    pub(crate) async fn regions(&self) -> Result<Vec<Region>, CloudError> {
        let regions = self.http.list("/regions", "regions", self.token).await?;
        regions
            .iter()
            .map(|region| {
                Ok(Region {
                    name: text(region, "id").ok_or_else(|| missing(NAME, "region id"))?.to_owned(),
                    city: text(region, "city").unwrap_or_default().to_owned(),
                    country: text(region, "country").unwrap_or_default().to_owned(),
                })
            })
            .collect()
    }

    /// The plans, each where its locations are: a plan that names none can
    /// be ordered anywhere.
    pub(crate) async fn sizes(&self, region: Option<&str>) -> Result<Vec<ServerSize>, CloudError> {
        let plans = self.http.list("/plans", "plans", self.token).await?;
        Ok(plans
            .iter()
            .filter(|plan| text(plan, "id").is_some())
            .filter(|plan| offered(plan, region))
            .map(|plan| ServerSize {
                name: text(plan, "id").unwrap_or_default().to_owned(),
                cores: counted(plan, "cpu"),
                memory_mb: counted(plan, "ram"),
                disk_gb: counted(plan, "disk"),
                architecture: String::new(),
                regions: locations(plan),
            })
            .collect())
    }

    /// The operating systems that are not Windows, each by its id, as a
    /// request names one.
    pub(crate) async fn images(&self) -> Result<Vec<Image>, CloudError> {
        let systems = self.http.list("/os", "os", self.token).await?;
        Ok(systems
            .iter()
            .filter(|system| system.get("windows").and_then(Value::as_bool) != Some(true))
            .filter_map(|system| {
                let name = text(system, "name")?;
                Some(Image {
                    name: id_text(system.get("id")?)?,
                    os: text(system, "family").unwrap_or_default().to_owned(),
                    version: version_in(name),
                    architecture: architecture(text(system, "arch").unwrap_or_default()),
                })
            })
            .collect())
    }

    /// The keys of the account.
    pub(crate) async fn ssh_keys(&self) -> Result<Vec<SshKeyRef>, CloudError> {
        let keys = self.http.list("/ssh-keys", "ssh_keys", self.token).await?;
        keys.iter().map(|key| key_of(key, "ssh_key", NAME)).collect()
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
        let body = json!({ "name": name, "ssh_key": public_key.trim() });
        let answer = self.http.call(Method::POST, "/ssh-keys", self.token, Some(&body)).await?;
        key_of(answer.get("ssh_key").ok_or_else(|| missing(NAME, "ssh key"))?, "ssh_key", NAME)
    }

    /// Create an instance, with the keys, the cloud-init script and the tag
    /// it was asked with. Its label and its hostname are its name.
    pub(crate) async fn create_server(
        &self,
        request: &CreateServer<'_>,
    ) -> Result<CloudServer, CloudError> {
        let os_id = number(request.image).ok_or_else(|| CloudError::Protocol {
            provider: NAME,
            message: format!(
                "the image \"{}\" is not the id of an operating system",
                request.image
            ),
        })?;
        let mut body = json!({
            "label": request.name,
            "hostname": request.name,
            "region": request.region,
            "plan": request.size,
            "os_id": os_id,
            "sshkey_id": request.ssh_key_ids,
            "enable_ipv6": true,
            "disable_public_ipv4": false,
            "tags": tags(request),
        });
        if let Some(script) = request.cloud_init {
            body["user_data"] =
                Value::String(base64::engine::general_purpose::STANDARD.encode(script.as_bytes()));
        }
        let answer = self.http.call(Method::POST, "/instances", self.token, Some(&body)).await?;
        parse_instance(answer.get("instance").ok_or_else(|| missing(NAME, "instance"))?)
    }

    /// The instances that carry the tag `label` with `value`. The API lists
    /// them all, so they are told apart here.
    pub(crate) async fn find_servers(
        &self,
        label: &str,
        value: &str,
    ) -> Result<Vec<CloudServer>, CloudError> {
        let wanted = format!("{label}:{value}");
        let instances = self.http.list("/instances", "instances", self.token).await?;
        instances
            .iter()
            .filter(|instance| {
                instance.get("tags").and_then(Value::as_array).is_some_and(|tags| {
                    tags.iter().any(|tag| tag.as_str() == Some(wanted.as_str()))
                })
            })
            .map(parse_instance)
            .collect()
    }

    /// What the provider says of the instance `id`.
    pub(crate) async fn server(&self, id: &str) -> Result<CloudServer, CloudError> {
        let answer = self
            .http
            .call(Method::GET, &format!("/instances/{}", encoded(id)), self.token, None)
            .await?;
        parse_instance(answer.get("instance").ok_or_else(|| missing(NAME, "instance"))?)
    }

    /// Delete the instance `id`. One that is gone already is gone.
    pub(crate) async fn delete_server(&self, id: &str) -> Result<(), CloudError> {
        let path = format!("/instances/{}", encoded(id));
        match self.http.call(Method::DELETE, &path, self.token, None).await {
            Ok(_) | Err(CloudError::NotFound { .. }) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// Whether a plan can be ordered in `region`: a plan that names no location
/// can be ordered anywhere.
fn offered(plan: &Value, region: Option<&str>) -> bool {
    let here = locations(plan);
    region.is_none_or(|region| here.is_empty() || here.iter().any(|at| at == region))
}

/// The locations a plan can be ordered in, as it says them.
fn locations(plan: &Value) -> Vec<String> {
    plan.get("locations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|location| !location.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The tags an instance is given for the labels it was asked with, each as
/// `label:value`.
fn tags(request: &CreateServer<'_>) -> Vec<String> {
    request.labels.iter().map(|(label, value)| format!("{label}:{value}")).collect()
}

/// The instance of an answer, read by what may be missing while it is made.
fn parse_instance(instance: &Value) -> Result<CloudServer, CloudError> {
    let at = |key: &str| text(instance, key).unwrap_or_default();
    Ok(CloudServer {
        id: id_text(instance.get("id").ok_or_else(|| missing(NAME, "instance id"))?)
            .ok_or_else(|| missing(NAME, "instance id"))?,
        name: at("label").to_owned(),
        status: status_of(instance),
        // `0.0.0.0` is what it says until the instance has an address.
        ipv4: (at("main_ip") != "0.0.0.0").then(|| at("main_ip").to_owned()),
        region: at("region").to_owned(),
        size: at("plan").to_owned(),
        image: instance.get("os_id").and_then(id_text).unwrap_or_default(),
        created: text(instance, "date_created").map(str::to_owned),
    })
}

/// The state the provider names: an instance that is off is off whatever
/// its making says; otherwise `status` is read first, then the finer
/// `server_status`, then `power_status`.
fn status_of(instance: &Value) -> CloudServerStatus {
    if text(instance, "power_status") == Some("stopped") {
        return CloudServerStatus::Off;
    }
    ["status", "server_status", "power_status"]
        .iter()
        .find_map(|key| text(instance, key).and_then(named))
        .unwrap_or(CloudServerStatus::Unknown)
}

/// The state a word of the provider names, where it names one.
fn named(word: &str) -> Option<CloudServerStatus> {
    match word {
        "pending" | "installing" | "installingbooting" | "reinstalling" | "reinstallingbooting" => {
            Some(CloudServerStatus::Initializing)
        }
        "booting" | "starting" => Some(CloudServerStatus::Starting),
        "ok" | "active" | "running" => Some(CloudServerStatus::Running),
        "stopping" => Some(CloudServerStatus::Stopping),
        "stopped" | "off" | "halted" => Some(CloudServerStatus::Off),
        "beingdestroyed" => Some(CloudServerStatus::Deleting),
        _ => None,
    }
}
