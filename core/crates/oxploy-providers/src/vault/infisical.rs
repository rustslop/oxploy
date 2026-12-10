//! Infisical.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{Config, Http, Secret, VaultError, login_refused, standard_refusal};

const PROVIDER: &str = "Infisical";

const DEFAULT_SITE_URL: &str = "https://app.infisical.com";

/// A client of one Infisical machine identity, with one project and environment.
#[derive(Debug, Clone)]
pub(super) struct Infisical {
    http: Http,
    base_url: String,
    client_id: String,
    client_secret: Secret,
    project_id: String,
    environment: String,
    secret_path: String,
}

impl Infisical {
    pub(super) fn new(config: &Value) -> Result<Self, VaultError> {
        let config = Config::new(PROVIDER, config);
        let client_secret = Secret::new(config.required("client_secret")?);
        Ok(Self {
            http: Http::new(PROVIDER, vec![client_secret.clone()])?,
            base_url: config.base_url("site_url", Some(DEFAULT_SITE_URL))?,
            client_id: config.required("client_id")?.to_owned(),
            client_secret,
            project_id: config.required("project_id")?.to_owned(),
            environment: config.required("environment_slug")?.to_owned(),
            secret_path: config.or_default("secret_path", "/").to_owned(),
        })
    }

    /// Logs in and returns the access token the other requests carry.
    async fn login(&self) -> Result<Secret, VaultError> {
        let request = self
            .http
            .post(format!("{}/api/v1/auth/universal-auth/login", self.base_url))
            .json(&serde_json::json!({
                "clientId": self.client_id,
                "clientSecret": self.client_secret.expose(),
            }));
        let body = self.http.read_json(self.http.send(request, login_refused).await?).await?;
        body.get("accessToken")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .map(Secret::new)
            .ok_or_else(|| VaultError::BadAnswer {
                provider: PROVIDER,
                detail: "no access token in the answer of the login".to_owned(),
            })
    }

    /// A `GET` of the API with the access token.
    fn authorized(&self, path: &str, token: &Secret) -> reqwest::RequestBuilder {
        self.http
            .get(format!("{}/{path}", self.base_url))
            .header(reqwest::header::AUTHORIZATION, format!("Bearer {}", token.expose()))
    }

    /// The secrets of the configured path, by key: the imported ones first, so
    /// that a secret of the path itself wins over an import of the same name.
    async fn read(&self, token: &Secret) -> Result<BTreeMap<String, String>, VaultError> {
        let request = self.authorized("api/v4/secrets", token).query(&[
            ("projectId", self.project_id.as_str()),
            ("environment", self.environment.as_str()),
            ("secretPath", self.secret_path.as_str()),
            ("includeImports", "true"),
            ("viewSecretValue", "true"),
            ("expandSecretReferences", "true"),
        ]);
        // Older instances have no v4 API and answer it with 404.
        let response = match self.http.send(request, standard_refusal).await {
            Err(VaultError::NotFound { .. }) => {
                let request = self.authorized("api/v3/secrets/raw", token).query(&[
                    ("workspaceId", self.project_id.as_str()),
                    ("environment", self.environment.as_str()),
                    ("secretPath", self.secret_path.as_str()),
                    ("include_imports", "true"),
                    ("viewSecretValue", "true"),
                    ("expandSecretReferences", "true"),
                ]);
                self.http.send(request, standard_refusal).await?
            }
            answer => answer?,
        };
        let body = self.http.read_json(response).await?;
        let mut secrets = BTreeMap::new();
        let mut take = |list: Option<&Value>| {
            for secret in list.and_then(Value::as_array).into_iter().flatten() {
                let key =
                    secret.get("secretKey").or_else(|| secret.get("key")).and_then(Value::as_str);
                let value = secret
                    .get("secretValue")
                    .or_else(|| secret.get("value"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if let Some(key) = key {
                    secrets.insert(key.to_owned(), value.to_owned());
                }
            }
        };
        for imported in body.get("imports").and_then(Value::as_array).into_iter().flatten() {
            take(imported.get("secrets"));
        }
        take(body.get("secrets"));
        Ok(secrets)
    }

    pub(super) async fn test_connection(&self) -> Result<(), VaultError> {
        let token = self.login().await?;
        self.read(&token).await.map(|_| ())
    }

    pub(super) async fn list_secret_names(&self) -> Result<Vec<String>, VaultError> {
        let token = self.login().await?;
        Ok(self.read(&token).await?.into_keys().collect())
    }

    pub(super) async fn fetch(
        &self,
        references: &[String],
    ) -> Result<BTreeMap<String, String>, VaultError> {
        let token = self.login().await?;
        let secrets = self.read(&token).await?;
        references
            .iter()
            .map(|key| {
                secrets
                    .get(key)
                    .cloned()
                    .ok_or_else(|| VaultError::NotFound {
                        provider: PROVIDER,
                        resource: format!(
                            "secret \"{key}\" in environment \"{}\"",
                            self.environment
                        ),
                    })
                    .map(|value| (key.clone(), value))
            })
            .collect()
    }
}
