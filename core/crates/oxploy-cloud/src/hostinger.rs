//! Hostinger: the virtual machines it sells Oxploy.
//!
//! Its API is JSON over HTTPS, reached with the token as a bearer. A virtual
//! machine is bought: one call pays for a period of a plan of the catalog
//! and sets the machine up, and it may answer `202` while the payment is
//! being processed. It gives a machine no label or tag, so one that was
//! bought without its answer being heard is told from the others by the ids
//! the account had before. Built from the public OpenAPI specification of
//! Hostinger.

use reqwest::Method;
use serde_json::{Value, json};

use crate::http::Http;
use crate::read::{counted, id_text, key_of, missing, number, text, version_in};
use crate::{
    CloudError, CloudServer, CloudServerStatus, CreateServer, Image, LABEL_SERVER_ID, Region,
    ServerSize, SshKeyRef,
};

/// Where the API is.
pub(crate) const API_BASE: &str = "https://developers.hostinger.com";

/// The environment variable that names another place for the API, so that
/// a stand-in can be used: by the tests of this crate, and by a test bed.
pub const API_BASE_ENV: &str = "OXPLOY_HOSTINGER_API_BASE";

/// How the provider is named in an error.
const NAME: &str = "Hostinger";

/// The virtual machines of the account.
const MACHINES: &str = "/api/vps/v1/virtual-machines";

/// The data centers a machine can be in.
const DATA_CENTERS: &str = "/api/vps/v1/data-centers";

/// The operating systems a machine can start from.
const TEMPLATES: &str = "/api/vps/v1/templates";

/// The plans of the catalog that can be bought.
const CATALOG: &str = "/api/billing/v1/catalog?category=VPS";

/// The scripts of the account that run once a machine is installed.
const SCRIPTS: &str = "/api/vps/v1/post-install-scripts";

/// The keys of the account, as the API still lists them.
const KEYS: &str = "/api/vps/v1/public-keys";

/// The client for one account.
pub(crate) struct Hostinger<'a> {
    http: &'a Http,
    token: &'a str,
}

impl std::fmt::Debug for Hostinger<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hostinger").finish_non_exhaustive()
    }
}

impl<'a> Hostinger<'a> {
    /// The client of the account that `token` reaches.
    pub(crate) fn new(http: &'a Http, token: &'a str) -> Self {
        Self { http, token }
    }

    /// Ask for the virtual machines: the call succeeds when the token
    /// reaches the account.
    pub(crate) async fn validate(&self) -> Result<(), CloudError> {
        self.http.call(Method::GET, MACHINES, self.token, None).await.map(|_| ())
    }

    /// The data centers, each by its id, as a request names one.
    pub(crate) async fn regions(&self) -> Result<Vec<Region>, CloudError> {
        let centers = self.http.list(DATA_CENTERS, "data_centers", self.token).await?;
        centers
            .iter()
            .map(|center| {
                Ok(Region {
                    name: id_text(center.get("id").ok_or_else(|| missing(NAME, "data center id"))?)
                        .ok_or_else(|| missing(NAME, "data center id"))?,
                    city: text(center, "city").unwrap_or_default().to_owned(),
                    country: text(center, "location").unwrap_or_default().to_owned(),
                })
            })
            .collect()
    }

    /// The KVM plans of the catalog, one for each way of paying for one:
    /// its name is the price item a request names. The catalog says of no
    /// data center that a plan cannot be had there, so each lists them all.
    pub(crate) async fn sizes(&self, _region: Option<&str>) -> Result<Vec<ServerSize>, CloudError> {
        let everywhere: Vec<String> =
            self.regions().await?.into_iter().map(|region| region.name).collect();
        let catalog = self.http.call(Method::GET, CATALOG, self.token, None).await?;
        let Some(items) = catalog.as_array() else {
            return Err(missing(NAME, "catalog"));
        };
        let mut sizes = Vec::new();
        for item in items.iter().filter(|item| text(item, "id").is_some_and(is_kvm)) {
            let metadata = item.get("metadata").unwrap_or(&Value::Null);
            let Some(prices) = item.get("prices").and_then(Value::as_array) else {
                continue;
            };
            for price in prices.iter().filter_map(|price| text(price, "id")) {
                sizes.push(ServerSize {
                    name: price.to_owned(),
                    cores: counted(metadata, "cpus"),
                    memory_mb: counted(metadata, "memory"),
                    disk_gb: gigabytes(metadata.get("disk")),
                    architecture: String::new(),
                    regions: everywhere.clone(),
                });
            }
        }
        Ok(sizes)
    }

    /// The operating system templates, each by its id, as a request names
    /// one. A template that installs an application with the system is not
    /// one: its name says so with ` with `.
    pub(crate) async fn images(&self) -> Result<Vec<Image>, CloudError> {
        let templates = self.http.list(TEMPLATES, "templates", self.token).await?;
        Ok(templates
            .iter()
            .filter(|template| text(template, "name").is_some_and(|name| !name.contains(" with ")))
            .filter_map(|template| {
                let name = text(template, "name")?;
                Some(Image {
                    name: id_text(template.get("id")?)?,
                    os: name.split_whitespace().next().unwrap_or_default().to_ascii_lowercase(),
                    version: version_in(name),
                    architecture: String::new(),
                })
            })
            .collect())
    }

    /// The keys of the account, as the API still lists them. A machine is
    /// given its keys as it is set up, not from this list.
    pub(crate) async fn ssh_keys(&self) -> Result<Vec<SshKeyRef>, CloudError> {
        let keys = self.http.list(KEYS, "data", self.token).await?;
        keys.iter().map(|key| key_of(key, "key", NAME)).collect()
    }

    /// The key to give the machine as it is set up, as [`Hostinger::create_server`]
    /// sends the ids it is given. Hostinger keeps no key of its own for it: a
    /// key has no id, so the id here is the public key itself.
    pub(crate) fn key_to_give(name: &str, public_key: &str) -> SshKeyRef {
        SshKeyRef {
            id: public_key.trim().to_owned(),
            name: name.to_owned(),
            public_key: public_key.trim().to_owned(),
        }
    }

    /// Buy a virtual machine, with the keys, the post-install script and the
    /// hostname it was asked with.
    ///
    /// A purchase that fails without its answer saying so may have been made
    /// and charged: the account is read before and after, and a machine that
    /// appeared is this one's. One that was bought but not set up is set up
    /// now, once.
    pub(crate) async fn create_server(
        &self,
        request: &CreateServer<'_>,
    ) -> Result<CloudServer, CloudError> {
        let data_center =
            number(request.region).ok_or_else(|| not_an_id("region", request.region))?;
        let template = number(request.image).ok_or_else(|| not_an_id("template", request.image))?;
        let keys: Vec<&str> = request.ssh_key_ids.iter().map(|key| key.trim()).collect();
        let mut setup = json!({
            "data_center_id": data_center,
            "template_id": template,
            "ssh_keys": keys,
            "enable_backups": false,
        });
        // Hostinger takes a hostname that is fully qualified, and names the
        // machine itself otherwise.
        if request.name.contains('.') {
            setup["hostname"] = Value::String(request.name.to_owned());
        }
        if let Some(script) = request.cloud_init {
            let server_id = request
                .labels
                .iter()
                .find(|(label, _)| *label == LABEL_SERVER_ID)
                .map_or(request.name, |(_, value)| *value);
            let id = self.post_install_script(&format!("oxploy-{server_id}"), script).await?;
            setup["post_install_script_id"] = Value::from(id);
        }
        let before = self.ids().await.ok();
        let body = json!({ "item_id": request.size, "setup": setup });
        let answer = self.http.call(Method::POST, MACHINES, self.token, Some(&body)).await;
        let failed = match answer {
            Ok(answer) => match answer.get("virtual_machine") {
                Some(machine) => return parse_machine(machine),
                None => pending(&answer),
            },
            Err(error) => error,
        };
        let Some(before) = before.as_deref() else {
            return Err(failed);
        };
        let now = self.ids().await;
        let Ok(now) = now else {
            return Err(failed);
        };
        let mut appeared: Vec<String> = now.into_iter().filter(|id| !before.contains(id)).collect();
        match appeared.len() {
            1 => {
                let id = appeared.remove(0);
                let bought = self.machine(&id).await?;
                if text(&bought, "state") == Some("initial") {
                    let _ = self
                        .http
                        .call(
                            Method::POST,
                            &format!("{MACHINES}/{id}/setup"),
                            self.token,
                            Some(&setup),
                        )
                        .await;
                }
                self.machine(&id).await.and_then(|raw| parse_machine(&raw))
            }
            _ => Err(failed),
        }
    }

    /// The script `content`, saved in the account as `name` where it is not
    /// saved already, and its id.
    async fn post_install_script(&self, name: &str, content: &str) -> Result<u64, CloudError> {
        let saved = self.http.list(SCRIPTS, "data", self.token).await?;
        let existing =
            saved.iter().find(|script| script.get("name").and_then(Value::as_str) == Some(name));
        if let Some(existing) = existing {
            return id_text(
                existing.get("id").ok_or_else(|| missing(NAME, "post-install script id"))?,
            )
            .and_then(|id| number(&id))
            .ok_or_else(|| missing(NAME, "post-install script id"));
        }
        let body = json!({ "name": name, "content": content });
        let answer = self.http.call(Method::POST, SCRIPTS, self.token, Some(&body)).await?;
        let id = answer.get("id").or_else(|| answer.pointer("/data/id"));
        id_text(id.ok_or_else(|| missing(NAME, "post-install script id"))?)
            .and_then(|id| number(&id))
            .ok_or_else(|| missing(NAME, "post-install script id"))
    }

    /// Hostinger gives a virtual machine no label or tag, so none can be
    /// looked for by one: what [`Hostinger::find_servers`] would answer is
    /// made here, as nothing is asked of the provider.
    pub(crate) fn no_labels() -> CloudError {
        CloudError::NoLabels { provider: NAME }
    }

    /// What the provider says of the virtual machine `id`.
    pub(crate) async fn server(&self, id: &str) -> Result<CloudServer, CloudError> {
        parse_machine(&self.machine(id).await?)
    }

    /// The virtual machine `id`, as the API says it.
    async fn machine(&self, id: &str) -> Result<Value, CloudError> {
        self.http.call(Method::GET, &format!("{MACHINES}/{id}"), self.token, None).await
    }

    /// The ids of the virtual machines of the account.
    async fn ids(&self) -> Result<Vec<String>, CloudError> {
        let machines = self.http.list(MACHINES, "virtual_machines", self.token).await?;
        machines
            .iter()
            .map(|machine| {
                id_text(machine.get("id").ok_or_else(|| missing(NAME, "virtual machine id"))?)
                    .ok_or_else(|| missing(NAME, "virtual machine id"))
            })
            .collect()
    }

    /// Stop the virtual machine `id` from being renewed: Hostinger has no
    /// call that deletes one, and it goes when the period paid for ends. One
    /// whose subscription is gone already is gone.
    pub(crate) async fn delete_server(&self, id: &str) -> Result<(), CloudError> {
        let machine = self.machine(id).await?;
        let subscription = machine
            .get("subscription_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| CloudError::Protocol {
                provider: NAME,
                message: format!("virtual machine {id} has no subscription to stop renewing"),
            })?;
        let path = format!("/api/billing/v1/subscriptions/{subscription}/auto-renewal/disable");
        match self.http.call(Method::DELETE, &path, self.token, None).await {
            Ok(_) | Err(CloudError::NotFound { .. }) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// Whether a catalog item is a KVM plan: its id ends in `-vps-kvm` and a
/// number, as `hostingercom-vps-kvm2`. The other plans of the category are
/// not for a server of Oxploy.
fn is_kvm(id: &str) -> bool {
    id.rsplit_once("-vps-kvm")
        .is_some_and(|(_, size)| !size.is_empty() && size.chars().all(|c| c.is_ascii_digit()))
}

/// A size the catalog gives in megabytes, in gigabytes. It says nothing of
/// it where the metadata has no such number.
fn gigabytes(value: Option<&Value>) -> u32 {
    let Some(number) = value.and_then(Value::as_u64) else {
        return 0;
    };
    u32::try_from(if number >= 1024 { number / 1024 } else { number }).unwrap_or(u32::MAX)
}

/// What the API said of an order that made no virtual machine.
fn pending(answer: &Value) -> CloudError {
    if text(answer, "status") == Some("payment_initiated") {
        return CloudError::Accepted {
            provider: NAME,
            status: 202,
            code: "payment_initiated".to_owned(),
            message: format!(
                "order {} is waiting for its payment: the virtual machine is not set up until \
                 the payment is confirmed and the setup is finished in hPanel",
                text(answer, "id").unwrap_or("of unknown number")
            ),
        };
    }
    missing(NAME, "virtual machine")
}

/// That `value` does not name what a request must name by a number.
fn not_an_id(what: &str, value: &str) -> CloudError {
    CloudError::Protocol {
        provider: NAME,
        message: format!("the {what} \"{value}\" is not the id of a {what}"),
    }
}

/// The virtual machine of an answer, read by what may be missing while it
/// is made.
fn parse_machine(machine: &Value) -> Result<CloudServer, CloudError> {
    Ok(CloudServer {
        id: id_text(machine.get("id").ok_or_else(|| missing(NAME, "virtual machine id"))?)
            .ok_or_else(|| missing(NAME, "virtual machine id"))?,
        name: text(machine, "hostname").unwrap_or_default().to_owned(),
        status: match text(machine, "state") {
            Some("creating" | "initial") => CloudServerStatus::Initializing,
            Some("starting") => CloudServerStatus::Starting,
            Some("running") => CloudServerStatus::Running,
            Some("stopping") => CloudServerStatus::Stopping,
            Some("stopped") => CloudServerStatus::Off,
            Some("destroying") => CloudServerStatus::Deleting,
            Some("destroyed") => CloudServerStatus::Gone,
            Some("recreating") => CloudServerStatus::Rebuilding,
            _ => CloudServerStatus::Unknown,
        },
        ipv4: machine
            .get("ipv4")
            .and_then(Value::as_array)
            .and_then(|addresses| addresses.first())
            .and_then(|address| text(address, "address"))
            .map(str::to_owned),
        region: machine.get("data_center_id").and_then(id_text).unwrap_or_default(),
        size: text(machine, "plan").unwrap_or_default().to_owned(),
        image: machine.pointer("/template/id").and_then(id_text).unwrap_or_default(),
        created: text(machine, "created_at").map(str::to_owned),
    })
}
