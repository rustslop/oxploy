//! Phase.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{Config, Http, Secret, VaultError, encode_path, standard_refusal};

const PROVIDER: &str = "Phase";

const DEFAULT_API_URL: &str = "https://api.phase.dev";

/// A client of one Phase app, with one REST token.
#[derive(Debug, Clone)]
pub(super) struct Phase {
    http: Http,
    base_url: String,
    token: Secret,
    app_id: String,
    env: String,
    path: String,
}

/// The token without the scheme written in front of it when it is copied from
/// Phase's own page: `Bearer` and `ServiceAccount`.
fn normalized(token: &str) -> String {
    let token = token.trim();
    let token = token.strip_prefix("Bearer").map_or(token, str::trim_start);
    let token = token.strip_prefix("ServiceAccount").map_or(token, str::trim_start);
    token.to_owned()
}

impl Phase {
    pub(super) fn new(config: &Value) -> Result<Self, VaultError> {
        let config = Config::new(PROVIDER, config);
        let token = Secret::new(normalized(config.required("token")?));
        Ok(Self {
            http: Http::new(PROVIDER, vec![token.clone()])?,
            base_url: config.base_url("api_url", Some(DEFAULT_API_URL))?,
            token,
            app_id: config.required("app_id")?.to_owned(),
            env: config.required("env")?.to_owned(),
            path: config.or_default("path", "/").to_owned(),
        })
    }

    /// A `GET` of the API with the token.
    fn request(&self, path: &str) -> reqwest::RequestBuilder {
        self.http.get(format!("{}{path}", self.base_url)).header(
            reqwest::header::AUTHORIZATION,
            format!("Bearer ServiceAccount {}", self.token.expose()),
        )
    }

    /// Every secret of the app's environment under the configured path, by key.
    async fn secrets(&self) -> Result<BTreeMap<String, String>, VaultError> {
        let query = [
            ("app_id", self.app_id.as_str()),
            ("env", self.env.as_str()),
            ("path", self.path.as_str()),
        ];
        let response =
            self.http.send(self.request("/v1/secrets/").query(&query), standard_refusal).await?;
        let body = self.http.read_json(response).await?;
        let Some(list) = body.as_array() else {
            return Err(VaultError::BadAnswer {
                provider: PROVIDER,
                detail: "the secrets did not come as a list".to_owned(),
            });
        };
        Ok(list
            .iter()
            .filter_map(|secret| {
                let key = secret.get("key").and_then(Value::as_str)?;
                let value = secret.get("value").and_then(Value::as_str).unwrap_or_default();
                Some((key.to_owned(), value.to_owned()))
            })
            .collect())
    }

    pub(super) async fn test_connection(&self) -> Result<(), VaultError> {
        let response = self
            .http
            .send(
                self.request(&format!("/v1/apps/{}/", encode_path(&self.app_id))),
                standard_refusal,
            )
            .await?;
        let body = self.http.read_json(response).await?;
        // Phase reads the values of an app over its REST API only when the app
        // has Server-side Encryption on.
        if body.get("sseEnabled") == Some(&Value::Bool(false)) {
            return Err(VaultError::Refused {
                provider: PROVIDER,
                detail: "enable Server-side Encryption on this Phase App to read its secrets over the REST API".to_owned(),
            });
        }
        self.secrets().await.map(|_| ())
    }

    pub(super) async fn list_secret_names(&self) -> Result<Vec<String>, VaultError> {
        self.secrets().await.map(|secrets| secrets.into_keys().collect())
    }

    pub(super) async fn fetch(
        &self,
        references: &[String],
    ) -> Result<BTreeMap<String, String>, VaultError> {
        let secrets = self.secrets().await?;
        references
            .iter()
            .map(|key| {
                secrets
                    .get(key)
                    .cloned()
                    .ok_or_else(|| VaultError::NotFound {
                        provider: PROVIDER,
                        resource: format!("secret \"{key}\" in environment \"{}\"", self.env),
                    })
                    .map(|value| (key.clone(), value))
            })
            .collect()
    }
}
