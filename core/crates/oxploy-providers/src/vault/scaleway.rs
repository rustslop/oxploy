//! Scaleway Secret Manager.

use std::collections::{BTreeMap, btree_map::Entry};

use base64::Engine as _;
use serde_json::Value;

use super::{Config, Http, MAX_PAGES, Secret, VaultError, field_of, standard_refusal};

const PROVIDER: &str = "Scaleway Secret Manager";

const DEFAULT_API_URL: &str = "https://api.scaleway.com";

const DEFAULT_REGION: &str = "fr-par";

/// The version of a secret that is read.
const REVISION: &str = "latest_enabled";

const PAGE_SIZE: usize = 100;

/// The most names one listing returns.
const MAX_NAMES: usize = 500;

/// A client of one Scaleway project, with one secret key.
#[derive(Debug, Clone)]
pub(super) struct Scaleway {
    http: Http,
    /// `{api_url}/secret-manager/v1beta1/regions/{region}`.
    base_url: String,
    project_id: String,
    secret_key: Secret,
}

/// A reference `[folder/]name[:field]`: the folder of the secret in the
/// manager, its name, and one value of it when it is JSON.
struct Parts<'a> {
    path: String,
    name: &'a str,
    field: Option<&'a str>,
}

fn parse(reference: &str) -> Result<Parts<'_>, VaultError> {
    let (full_name, field) = match reference.rsplit_once(':') {
        Some((full_name, field)) if !full_name.is_empty() && !field.is_empty() => {
            (full_name, Some(field))
        }
        _ => (reference, None),
    };
    let (folder, name) = full_name.rsplit_once('/').unwrap_or(("", full_name));
    if name.is_empty() {
        return Err(VaultError::InvalidReference {
            provider: PROVIDER,
            reference: reference.to_owned(),
            expected: "name, or folder/name, with :field for one value of a JSON secret",
        });
    }
    let path = if folder.is_empty() { "/".to_owned() } else { format!("/{folder}") };
    Ok(Parts { path: path.trim_end_matches('/').to_owned(), name, field })
}

impl Scaleway {
    pub(super) fn new(config: &Value) -> Result<Self, VaultError> {
        let config = Config::new(PROVIDER, config);
        let secret_key = Secret::new(config.required("secret_key")?);
        let region = config.or_default("region", DEFAULT_REGION);
        Ok(Self {
            http: Http::new(PROVIDER, vec![secret_key.clone()])?,
            base_url: format!(
                "{}/secret-manager/v1beta1/regions/{}",
                config.base_url("api_url", Some(DEFAULT_API_URL))?,
                region.trim_matches('/')
            ),
            project_id: config.required("project_id")?.to_owned(),
            secret_key,
        })
    }

    /// A `GET` of the manager with the secret key.
    fn request(&self, path: &str, query: &[(&str, &str)]) -> reqwest::RequestBuilder {
        self.http
            .get(format!("{}{path}", self.base_url))
            .header("X-Auth-Token", self.secret_key.expose())
            .query(query)
    }

    /// The value of the latest enabled version of the secret `name` in the
    /// folder `path`, or `None` when the project has none.
    async fn access(&self, path: &str, name: &str) -> Result<Option<String>, VaultError> {
        let query = [
            ("project_id", self.project_id.as_str()),
            ("secret_name", name),
            ("secret_path", path),
        ];
        let Some(response) = self
            .http
            .send_opt(
                self.request(&format!("/secrets-by-path/versions/{REVISION}/access"), &query),
                standard_refusal,
            )
            .await?
        else {
            return Ok(None);
        };
        let body = self.http.read_json(response).await?;
        let unreadable = |detail: &str| VaultError::BadAnswer {
            provider: PROVIDER,
            detail: format!("secret \"{name}\": {detail}"),
        };
        let Some(data) = body.get("data").and_then(Value::as_str) else {
            return Err(unreadable("no data in the answer"));
        };
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|_| unreadable("its data is not base64"))?;
        String::from_utf8(bytes).map(Some).map_err(|_| unreadable("its data is not text"))
    }

    pub(super) async fn test_connection(&self) -> Result<(), VaultError> {
        let query = [("project_id", self.project_id.as_str()), ("page_size", "1")];
        self.http.send(self.request("/secrets", &query), standard_refusal).await?;
        Ok(())
    }

    pub(super) async fn list_secret_names(&self) -> Result<Vec<String>, VaultError> {
        let mut names = Vec::new();
        let mut page: usize = 1;
        loop {
            let page_number = page.to_string();
            let page_size = PAGE_SIZE.to_string();
            let query = [
                ("project_id", self.project_id.as_str()),
                ("page", page_number.as_str()),
                ("page_size", page_size.as_str()),
            ];
            let response =
                self.http.send(self.request("/secrets", &query), standard_refusal).await?;
            let body = self.http.read_json(response).await?;
            let listed = body.get("secrets").and_then(Value::as_array).ok_or_else(|| {
                VaultError::BadAnswer {
                    provider: PROVIDER,
                    detail: "no secrets in the answer of the listing".to_owned(),
                }
            })?;
            for secret in listed {
                let Some(name) =
                    secret.get("name").and_then(Value::as_str).filter(|name| !name.is_empty())
                else {
                    continue;
                };
                let folder =
                    secret.get("path").and_then(Value::as_str).unwrap_or("/").trim_matches('/');
                names.push(if folder.is_empty() {
                    name.to_owned()
                } else {
                    format!("{folder}/{name}")
                });
            }
            if listed.len() < PAGE_SIZE || names.len() >= MAX_NAMES || page >= MAX_PAGES {
                break;
            }
            page += 1;
        }
        names.truncate(MAX_NAMES);
        Ok(names)
    }

    pub(super) async fn fetch(
        &self,
        references: &[String],
    ) -> Result<BTreeMap<String, String>, VaultError> {
        let mut values = BTreeMap::new();
        // The value of each secret read so far, by folder and name.
        let mut payloads: BTreeMap<(String, &str), String> = BTreeMap::new();
        for reference in references {
            let parts = parse(reference)?;
            let key = (parts.path.clone(), parts.name);
            if let Entry::Vacant(entry) = payloads.entry(key.clone()) {
                let Some(payload) = self.access(&parts.path, parts.name).await? else {
                    return Err(VaultError::NotFound {
                        provider: PROVIDER,
                        resource: format!("secret \"{}\" in path \"{}\"", parts.name, parts.path),
                    });
                };
                entry.insert(payload);
            }
            let Some(payload) = payloads.get(&key) else {
                continue;
            };
            let value = match parts.field {
                None => payload.clone(),
                Some(field) => {
                    let json: Value = serde_json::from_str(payload).map_err(|_| VaultError::Refused {
                        provider: PROVIDER,
                        detail: format!("secret \"{}\" is not JSON, so its field \"{field}\" cannot be read", parts.name),
                    })?;
                    field_of(&json, field).ok_or_else(|| VaultError::NotFound {
                        provider: PROVIDER,
                        resource: format!("field \"{field}\" of secret \"{}\"", parts.name),
                    })?
                }
            };
            values.insert(reference.clone(), value);
        }
        Ok(values)
    }
}
