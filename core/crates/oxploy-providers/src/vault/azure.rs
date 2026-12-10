//! Azure Key Vault.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{
    Config, Http, MAX_PAGES, Secret, VaultError, encode_path, login_refused, standard_refusal,
};

const PROVIDER: &str = "Azure Key Vault";

const DEFAULT_LOGIN_URL: &str = "https://login.microsoftonline.com";

const API_VERSION: &str = "7.4";

/// The most names one listing returns.
const MAX_NAMES: usize = 200;

/// A client of one vault, with one service principal.
#[derive(Debug, Clone)]
pub(super) struct Azure {
    http: Http,
    base_url: String,
    login_url: String,
    tenant_id: String,
    client_id: String,
    client_secret: Secret,
}

impl Azure {
    pub(super) fn new(config: &Value) -> Result<Self, VaultError> {
        let config = Config::new(PROVIDER, config);
        let client_secret = Secret::new(config.required("client_secret")?);
        Ok(Self {
            http: Http::new(PROVIDER, vec![client_secret.clone()])?,
            base_url: config.base_url("vault_uri", None)?,
            login_url: config.base_url("login_url", Some(DEFAULT_LOGIN_URL))?,
            tenant_id: config.required("tenant_id")?.to_owned(),
            client_id: config.required("client_id")?.to_owned(),
            client_secret,
        })
    }

    /// The access token the vault takes, from the client credentials.
    async fn token(&self) -> Result<Secret, VaultError> {
        let request = self
            .http
            .post(format!("{}/{}/oauth2/v2.0/token", self.login_url, encode_path(&self.tenant_id)))
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.expose()),
                ("scope", "https://vault.azure.net/.default"),
            ]);
        let body = self.http.read_json(self.http.send(request, login_refused).await?).await?;
        body.get("access_token")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(Secret::new)
            .ok_or_else(|| VaultError::BadAnswer {
                provider: PROVIDER,
                detail: "no access token in the answer of the login".to_owned(),
            })
    }

    /// A `GET` of the vault with the access token. `path` starts with `/`.
    fn authorized(&self, path: &str, token: &Secret) -> reqwest::RequestBuilder {
        self.http
            .get(format!("{}{path}", self.base_url))
            .header(reqwest::header::AUTHORIZATION, format!("Bearer {}", token.expose()))
    }

    /// The value of the secret `name`, or `None` when the vault has none.
    async fn read(&self, token: &Secret, name: &str) -> Result<Option<String>, VaultError> {
        let path = format!("/secrets/{}?api-version={API_VERSION}", encode_path(name));
        let Some(response) =
            self.http.send_opt(self.authorized(&path, token), standard_refusal).await?
        else {
            return Ok(None);
        };
        let body = self.http.read_json(response).await?;
        Ok(body.get("value").and_then(Value::as_str).map(str::to_owned))
    }

    pub(super) async fn test_connection(&self) -> Result<(), VaultError> {
        let token = self.token().await?;
        let path = format!("/secrets?api-version={API_VERSION}&maxresults=1");
        self.http.send(self.authorized(&path, &token), standard_refusal).await?;
        Ok(())
    }

    pub(super) async fn list_secret_names(&self) -> Result<Vec<String>, VaultError> {
        let token = self.token().await?;
        let mut names = Vec::new();
        let mut page = Some(format!("/secrets?api-version={API_VERSION}&maxresults=25"));
        let mut pages = 0;
        while let Some(path) = page.take() {
            if pages >= MAX_PAGES || names.len() >= MAX_NAMES {
                break;
            }
            pages += 1;
            let response = self.http.send(self.authorized(&path, &token), standard_refusal).await?;
            let body = self.http.read_json(response).await?;
            for secret in body.get("value").and_then(Value::as_array).into_iter().flatten() {
                let name = secret
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| id.rsplit('/').next())
                    .filter(|name| !name.is_empty());
                if let Some(name) = name {
                    names.push(name.to_owned());
                }
            }
            // `nextLink` is written by the vault, and only a page of the secrets of this vault is followed.
            let own = format!("{}/secrets", self.base_url);
            page = body
                .get("nextLink")
                .and_then(Value::as_str)
                .filter(|link| link.starts_with(&own))
                .map(str::to_owned);
        }
        names.truncate(MAX_NAMES);
        Ok(names)
    }

    pub(super) async fn fetch(
        &self,
        references: &[String],
    ) -> Result<BTreeMap<String, String>, VaultError> {
        let token = self.token().await?;
        let mut values = BTreeMap::new();
        for name in references {
            let Some(value) = self.read(&token, name).await? else {
                return Err(VaultError::NotFound {
                    provider: PROVIDER,
                    resource: format!("secret \"{name}\""),
                });
            };
            values.insert(name.clone(), value);
        }
        Ok(values)
    }
}
