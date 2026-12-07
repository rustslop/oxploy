//! Hetzner Cloud: the servers it makes for Oxploy.
//!
//! Its API is JSON over HTTPS, reached with the token as a bearer, and its
//! lists are paged. Ids are numbers there and text here. Built from the
//! public API reference of Hetzner Cloud.

use base64::Engine as _;
use reqwest::Method;
use serde_json::{Value, json};

use crate::http::Http;
use crate::{
    CloudError, CloudServer, CloudServerStatus, CreateServer, Image, Region, ServerSize, SshKeyRef,
};

/// Where the API is.
pub(crate) const API_BASE: &str = "https://api.hetzner.cloud/v1";

/// The environment variable that names another place for the API, so that
/// a stand-in can be used: by the tests of this crate, and by a test bed.
pub const API_BASE_ENV: &str = "OXPLOY_HETZNER_API_BASE";

/// How the provider is named in an error.
const NAME: &str = "Hetzner";

/// The label a server is given that says which server of Oxploy it is.
pub const LABEL_SERVER_ID: &str = "oxploy-server-id";

/// The client for one account.
pub(crate) struct Hetzner<'a> {
    http: &'a Http,
    token: &'a str,
}

impl std::fmt::Debug for Hetzner<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hetzner").finish_non_exhaustive()
    }
}

impl<'a> Hetzner<'a> {
    /// The client of the account that `token` reaches.
    pub(crate) fn new(http: &'a Http, token: &'a str) -> Self {
        Self { http, token }
    }

    /// Ask for the first page of the servers: the call succeeds when the
    /// token reaches the account.
    pub(crate) async fn validate(&self) -> Result<(), CloudError> {
        self.http.list("/servers", "servers", self.token).await.map(|_| ())
    }

    /// The locations, as regions.
    pub(crate) async fn regions(&self) -> Result<Vec<Region>, CloudError> {
        let locations = self.http.list("/locations", "locations", self.token).await?;
        locations
            .iter()
            .map(|location| {
                Ok(Region {
                    name: text(location, "name")
                        .ok_or_else(|| missing("location name"))?
                        .to_owned(),
                    city: text(location, "city").unwrap_or_default().to_owned(),
                    country: text(location, "country").unwrap_or_default().to_owned(),
                })
            })
            .collect()
    }

    /// The server types that can be ordered: not deprecated, each in the
    /// locations where it is in stock.
    pub(crate) async fn sizes(&self, region: Option<&str>) -> Result<Vec<ServerSize>, CloudError> {
        let kinds = self.http.list("/server_types", "server_types", self.token).await?;
        Ok(kinds.iter().filter_map(|kind| size_of(kind, region)).collect())
    }

    /// The system images that are not deprecated.
    pub(crate) async fn images(&self) -> Result<Vec<Image>, CloudError> {
        let images = self.http.list("/images?type=system", "images", self.token).await?;
        Ok(images.iter().filter_map(image_of).collect())
    }

    /// The keys of the account.
    pub(crate) async fn ssh_keys(&self) -> Result<Vec<SshKeyRef>, CloudError> {
        let keys = self.http.list("/ssh_keys", "ssh_keys", self.token).await?;
        keys.iter().map(|key| key_of(key.get("ssh_key").unwrap_or(key))).collect()
    }

    /// The key of the account that holds `public_key`, uploaded as `name`
    /// where the account has none.
    pub(crate) async fn ensure_ssh_key(
        &self,
        name: &str,
        public_key: &str,
    ) -> Result<SshKeyRef, CloudError> {
        let wanted = key_body(public_key);
        let present = self.ssh_keys().await?;
        if let Some(found) = present.into_iter().find(|key| key_body(&key.public_key) == wanted) {
            return Ok(found);
        }
        let body = json!({ "name": name, "public_key": public_key.trim() });
        let uploaded = self.http.call(Method::POST, "/ssh_keys", self.token, Some(&body)).await;
        match uploaded {
            Ok(answer) => key_of(&answer),
            // Refused, and the key was not there before: it is there now if
            // another request of Oxploy uploaded it in the meantime.
            Err(error @ CloudError::Refused { .. }) => {
                let arrived = self
                    .ssh_keys()
                    .await?
                    .into_iter()
                    .find(|key| key_body(&key.public_key) == wanted);
                arrived.ok_or(error)
            }
            Err(error) => Err(error),
        }
    }

    /// Create a server, started at once, with the keys, the cloud-init
    /// script and the labels it was asked with.
    pub(crate) async fn create_server(
        &self,
        request: &CreateServer<'_>,
    ) -> Result<CloudServer, CloudError> {
        let keys: Vec<Value> = request
            .ssh_key_ids
            .iter()
            .map(|id| id.parse::<u64>().map_or_else(|_| Value::from(*id), Value::from))
            .collect();
        let labels: serde_json::Map<String, Value> = request
            .labels
            .iter()
            .map(|(key, value)| ((*key).to_owned(), Value::from(*value)))
            .collect();
        let mut body = json!({
            "name": request.name,
            "server_type": request.size,
            "image": request.image,
            "location": request.region,
            "start_after_create": true,
            "ssh_keys": keys,
            "labels": labels,
        });
        if let Some(script) = request.cloud_init {
            body["user_data"] =
                Value::String(base64::engine::general_purpose::STANDARD.encode(script.as_bytes()));
        }
        let answer = self.http.call(Method::POST, "/servers", self.token, Some(&body)).await?;
        parse_server(answer.get("server").ok_or_else(|| missing("server"))?)
    }

    /// The servers that carry `label` with `value`.
    pub(crate) async fn find_servers(
        &self,
        label: &str,
        value: &str,
    ) -> Result<Vec<CloudServer>, CloudError> {
        let path = format!("/servers?label_selector={}%3D{}", encoded(label), encoded(value));
        self.http.list(&path, "servers", self.token).await?.iter().map(parse_server).collect()
    }

    /// What the provider says of the server `id`.
    pub(crate) async fn server(&self, id: &str) -> Result<CloudServer, CloudError> {
        let answer = self
            .http
            .call(Method::GET, &format!("/servers/{}", encoded(id)), self.token, None)
            .await?;
        parse_server(answer.get("server").ok_or_else(|| missing("server"))?)
    }

    /// Delete the server `id`. One that is gone already is gone.
    pub(crate) async fn delete_server(&self, id: &str) -> Result<(), CloudError> {
        let path = format!("/servers/{}", encoded(id));
        match self.http.call(Method::DELETE, &path, self.token, None).await {
            Ok(_) | Err(CloudError::NotFound { .. }) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// A text field of `object` that is not empty.
fn text<'a>(object: &'a Value, key: &str) -> Option<&'a str> {
    object.get(key).and_then(Value::as_str).filter(|value| !value.is_empty())
}

/// The id `value` holds, as text whether it is a number or a string.
fn id_text(value: &Value) -> Option<String> {
    if let Some(number) = value.as_u64() {
        return Some(number.to_string());
    }
    value.as_str().filter(|id| !id.is_empty()).map(str::to_owned)
}

/// The provider's answer without what was asked for.
fn missing(what: &str) -> CloudError {
    CloudError::Protocol { provider: NAME, message: format!("no {what} in the answer") }
}

/// The type and the key itself, without the comment that may follow: what
/// makes a public key the one uploaded.
fn key_body(public_key: &str) -> Option<String> {
    let mut fields = public_key.split_whitespace();
    Some(format!("{} {}", fields.next()?, fields.next()?))
}

/// The key of an answer, or of a row of the list.
fn key_of(key: &Value) -> Result<SshKeyRef, CloudError> {
    Ok(SshKeyRef {
        id: id_text(key.get("id").ok_or_else(|| missing("ssh key id"))?)
            .ok_or_else(|| missing("ssh key id"))?,
        name: text(key, "name").unwrap_or_default().to_owned(),
        public_key: text(key, "public_key").unwrap_or_default().to_owned(),
    })
}

/// A server type, where it can be ordered.
fn size_of(kind: &Value, region: Option<&str>) -> Option<ServerSize> {
    if kind.get("deprecated").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let here: Vec<&str> = kind
        .get("locations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|at| at.get("deprecation").is_none_or(Value::is_null))
        .filter(|at| at.get("available").and_then(Value::as_bool).unwrap_or(true))
        .filter_map(|at| text(at, "location"))
        .collect();
    if here.is_empty() {
        return None;
    }
    if let Some(region) = region
        && !here.contains(&region)
    {
        return None;
    }
    Some(ServerSize {
        name: text(kind, "name")?.to_owned(),
        cores: counted(kind, "cores"),
        memory_mb: memory_mb(kind.get("memory").unwrap_or(&Value::Null)),
        disk_gb: counted(kind, "disk"),
        architecture: architectures(kind),
        regions: here.into_iter().map(str::to_owned).collect(),
    })
}

/// A number of the answer as `u32`, where the answer holds one.
fn counted(object: &Value, key: &str) -> u32 {
    object
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|number| u32::try_from(number).ok())
        .unwrap_or(0)
}

/// The memory in mebibytes. The API gives it in mebibytes where the number
/// is 1024 or more and in gibibytes otherwise, with a decimal where a
/// gibibyte is not whole.
fn memory_mb(value: &Value) -> u32 {
    if let Some(number) = value.as_u64() {
        let mb = if number >= 1024 { number } else { number * 1024 };
        return u32::try_from(mb).unwrap_or(u32::MAX);
    }
    let text = value.to_string();
    let Some((whole, fraction)) = text.split_once('.') else {
        return 0;
    };
    let places = 10u64.pow(u32::try_from(fraction.len()).unwrap_or(u32::MAX).min(18));
    let (Ok(whole), Ok(fraction)) = (whole.parse::<u64>(), fraction.parse::<u64>()) else {
        return 0;
    };
    let Some(mb) = fraction
        .checked_mul(1024)
        .and_then(|part| whole.checked_mul(1024)?.checked_add(part / places))
    else {
        return u32::MAX;
    };
    u32::try_from(mb).unwrap_or(u32::MAX)
}

/// The architectures a server type runs on: the object the API gives, or
/// the one string an older API gave.
fn architectures(kind: &Value) -> String {
    let Some(supports) = kind.get("architecture").filter(|value| value.is_object()) else {
        return text(kind, "architecture").unwrap_or_default().to_owned();
    };
    let mut list = Vec::new();
    if supports.get("x86").and_then(Value::as_bool) == Some(true) {
        list.push("x86");
    }
    if supports.get("arm64").and_then(Value::as_bool) == Some(true) {
        list.push("arm64");
    }
    list.join(",")
}

/// A system image that is not deprecated.
fn image_of(image: &Value) -> Option<Image> {
    if image.get("deprecated").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    Some(Image {
        name: text(image, "name")?.to_owned(),
        os: text(image, "os_flavor").unwrap_or_default().to_owned(),
        version: text(image, "os_version").map(str::to_owned),
        architecture: text(image, "architecture").unwrap_or_default().to_owned(),
    })
}

/// The server of an answer, read by what may be missing while it is created.
fn parse_server(server: &Value) -> Result<CloudServer, CloudError> {
    let at = |path: &str| server.pointer(path).and_then(Value::as_str).unwrap_or_default();
    Ok(CloudServer {
        id: id_text(server.get("id").ok_or_else(|| missing("server id"))?)
            .ok_or_else(|| missing("server id"))?,
        name: at("/name").to_owned(),
        status: status_of(at("/status")),
        ipv4: server
            .pointer("/public_net/ipv4/ip")
            .and_then(Value::as_str)
            .filter(|ip| !ip.is_empty())
            .map(str::to_owned),
        region: ["/datacenter/location/name", "/datacenter/name"]
            .iter()
            .filter_map(|path| server.pointer(path).and_then(Value::as_str))
            .find(|value| !value.is_empty())
            .unwrap_or_default()
            .to_owned(),
        size: at("/server_type/name").to_owned(),
        image: at("/image/name").to_owned(),
        created: text(server, "created").map(str::to_owned),
    })
}

/// The state the provider names.
fn status_of(name: &str) -> CloudServerStatus {
    match name {
        "initializing" => CloudServerStatus::Initializing,
        "starting" => CloudServerStatus::Starting,
        "running" => CloudServerStatus::Running,
        "stopping" => CloudServerStatus::Stopping,
        "off" => CloudServerStatus::Off,
        "deleting" => CloudServerStatus::Deleting,
        "rebuilding" => CloudServerStatus::Rebuilding,
        "migrating" => CloudServerStatus::Migrating,
        _ => CloudServerStatus::Unknown,
    }
}

/// A label in a query: its letters and digits, and every other character
/// as itself escaped.
fn encoded(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_string()
            } else {
                format!("%{byte:02X}", byte = u8::try_from(c).unwrap_or(b'?'))
            }
        })
        .collect()
}
