//! Doppler.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{Config, Http, Secret, VaultError, standard_refusal, text_of};

const PROVIDER: &str = "Doppler";

const DEFAULT_API_URL: &str = "https://api.doppler.com";

/// A client with one Doppler service token, which Doppler pins to one config.
#[derive(Debug, Clone)]
pub(super) struct Doppler {
    http: Http,
    base_url: String,
    service_token: Secret,
    project: Option<String>,
    config: Option<String>,
}

impl Doppler {
    pub(super) fn new(config: &Value) -> Result<Self, VaultError> {
        let config = Config::new(PROVIDER, config);
        let service_token = Secret::new(config.required("service_token")?);
        Ok(Self {
            http: Http::new(PROVIDER, vec![service_token.clone()])?,
            base_url: config.base_url("api_url", Some(DEFAULT_API_URL))?,
            service_token,
            project: config.optional("project").map(str::to_owned),
            config: config.optional("config").map(str::to_owned),
        })
    }

    /// Every secret of the config, by key.
    async fn download(&self) -> Result<BTreeMap<String, String>, VaultError> {
        let mut query = vec![("format", "json")];
        if let Some(project) = &self.project {
            query.push(("project", project.as_str()));
        }
        if let Some(config) = &self.config {
            query.push(("config", config.as_str()));
        }
        let request = self
            .http
            .get(format!("{}/v3/configs/config/secrets/download", self.base_url))
            .header(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {}", self.service_token.expose()),
            )
            .header(reqwest::header::ACCEPT, "application/json")
            .query(&query);
        let body = self.http.read_json(self.http.send(request, standard_refusal).await?).await?;
        let Some(secrets) = body.as_object() else {
            return Err(VaultError::BadAnswer {
                provider: PROVIDER,
                detail: "the secrets did not come as an object".to_owned(),
            });
        };
        Ok(secrets.iter().filter_map(|(key, value)| Some((key.clone(), text_of(value)?))).collect())
    }

    pub(super) async fn test_connection(&self) -> Result<(), VaultError> {
        self.download().await.map(|_| ())
    }

    pub(super) async fn list_secret_names(&self) -> Result<Vec<String>, VaultError> {
        self.download().await.map(|secrets| secrets.into_keys().collect())
    }

    pub(super) async fn fetch(
        &self,
        references: &[String],
    ) -> Result<BTreeMap<String, String>, VaultError> {
        let secrets = self.download().await?;
        references
            .iter()
            .map(|key| {
                secrets
                    .get(key)
                    .cloned()
                    .ok_or_else(|| VaultError::NotFound {
                        provider: PROVIDER,
                        resource: format!("secret \"{key}\" in this config"),
                    })
                    .map(|value| (key.clone(), value))
            })
            .collect()
    }
}
