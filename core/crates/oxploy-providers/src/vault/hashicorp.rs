//! HashiCorp Vault, KV version 2.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::{
    Config, Http, Secret, VaultError, encode_path, split_reference, standard_refusal, text_of,
};

const PROVIDER: &str = "HashiCorp Vault";

/// The most folders deep the listing walks.
const MAX_DEPTH: usize = 4;

/// The most names the listing returns.
const MAX_NAMES: usize = 200;

/// A client of one Vault, with one token.
#[derive(Debug, Clone)]
pub(super) struct Hashicorp {
    http: Http,
    base_url: String,
    token: Secret,
    namespace: Option<String>,
    mount: String,
}

impl Hashicorp {
    pub(super) fn new(config: &Value) -> Result<Self, VaultError> {
        let config = Config::new(PROVIDER, config);
        let token = Secret::new(config.required("token")?);
        let mount = config.or_default("mount", "secret").trim_matches('/').to_owned();
        if mount.is_empty() {
            return Err(VaultError::MissingConfig { provider: PROVIDER, field: "mount" });
        }
        Ok(Self {
            http: Http::new(PROVIDER, vec![token.clone()])?,
            base_url: config.base_url("url", None)?,
            token,
            namespace: config.optional("namespace").map(str::to_owned),
            mount,
        })
    }

    /// A `GET` under `/v1/` of the Vault, with the token of the client.
    fn request(&self, path: &str) -> reqwest::RequestBuilder {
        let mut request = self
            .http
            .get(format!("{}/v1/{path}", self.base_url))
            .header("X-Vault-Token", self.token.expose());
        if let Some(namespace) = &self.namespace {
            request = request.header("X-Vault-Namespace", namespace);
        }
        request
    }

    /// The fields of the secret at `path`, or `None` when there is none.
    async fn read(&self, path: &str) -> Result<Option<Map<String, Value>>, VaultError> {
        let path = format!("{}/data/{}", encode_path(&self.mount), encode_path(path));
        let Some(response) = self.http.send_opt(self.request(&path), standard_refusal).await?
        else {
            return Ok(None);
        };
        let body = self.http.read_json(response).await?;
        Ok(Some(body.pointer("/data/data").and_then(Value::as_object).cloned().unwrap_or_default()))
    }

    /// The names under `folder`, which ends in `/` or is empty.
    async fn walk(
        &self,
        folder: &str,
        depth: usize,
        names: &mut Vec<String>,
    ) -> Result<(), VaultError> {
        if depth > MAX_DEPTH || names.len() >= MAX_NAMES {
            return Ok(());
        }
        let metadata = format!(
            "{}/metadata{}",
            encode_path(&self.mount),
            if folder.is_empty() {
                String::new()
            } else {
                format!("/{}", encode_path(folder.trim_end_matches('/')))
            }
        );
        // A mount with nothing in it, or a token that may read a path without
        // listing its folder, makes Vault answer 404: there is nothing to list.
        let Some(response) = self.http.send_opt(self.request(&metadata), standard_refusal).await?
        else {
            return Ok(());
        };
        let body = self.http.read_json(response).await?;
        let Some(keys) = body.pointer("/data/keys").and_then(Value::as_array) else {
            return Err(VaultError::BadAnswer {
                provider: PROVIDER,
                detail: "no keys in the answer of the listing".to_owned(),
            });
        };
        for key in keys.iter().filter_map(Value::as_str) {
            if names.len() >= MAX_NAMES {
                break;
            }
            let full_path = format!("{folder}{key}");
            if key.ends_with('/') {
                Box::pin(self.walk(&full_path, depth + 1, names)).await?;
                continue;
            }
            let fields: Vec<String> = match self.read(&full_path).await {
                Ok(Some(secret)) => secret.keys().cloned().collect(),
                // A token may list a folder and still be refused the values of
                // a secret in it: the secret is listed by its path alone.
                Ok(None) | Err(VaultError::Api { .. } | VaultError::Auth { status: 403, .. }) => {
                    Vec::new()
                }
                Err(error) => return Err(error),
            };
            if fields.is_empty() {
                names.push(full_path);
            } else {
                names.extend(fields.into_iter().map(|field| format!("{full_path}:{field}")));
            }
        }
        Ok(())
    }

    pub(super) async fn test_connection(&self) -> Result<(), VaultError> {
        // `lookup-self` reads the token itself, which a good token may always
        // do and a bad one cannot. `/sys/health` would answer either way.
        self.http.send(self.request("auth/token/lookup-self"), standard_refusal).await?;
        Ok(())
    }

    pub(super) async fn list_secret_names(&self) -> Result<Vec<String>, VaultError> {
        let mut names = Vec::new();
        self.walk("", 0, &mut names).await?;
        Ok(names)
    }

    pub(super) async fn fetch(
        &self,
        references: &[String],
    ) -> Result<BTreeMap<String, String>, VaultError> {
        let mut values = BTreeMap::new();
        let mut secrets: BTreeMap<&str, Map<String, Value>> = BTreeMap::new();
        for reference in references {
            let (path, field) =
                split_reference(PROVIDER, reference, "path:field, as myapp/prod:DB_PASSWORD")?;
            if !secrets.contains_key(path) {
                let Some(secret) = self.read(path).await? else {
                    return Err(VaultError::NotFound {
                        provider: PROVIDER,
                        resource: format!("secret \"{path}\""),
                    });
                };
                secrets.insert(path, secret);
            }
            let Some(value) =
                secrets.get(path).and_then(|secret| secret.get(field)).and_then(text_of)
            else {
                return Err(VaultError::NotFound {
                    provider: PROVIDER,
                    resource: format!("field \"{field}\" of secret \"{path}\""),
                });
            };
            values.insert(reference.clone(), value);
        }
        Ok(values)
    }
}
