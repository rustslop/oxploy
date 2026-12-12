//! AWS Secrets Manager, called over its JSON API with a request signed as
//! Signature Version 4.

use std::collections::BTreeMap;

use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Config, Http, MAX_PAGES, Secret, VaultError, field_of};

type HmacSha256 = Hmac<Sha256>;

const PROVIDER: &str = "AWS Secrets Manager";

/// The service that an endpoint and a signed scope are named for.
const SERVICE: &str = "secretsmanager";

const CONTENT_TYPE: &str = "application/x-amz-json-1.1";

/// The headers a request signs, in the order its canonical request lists them.
const SIGNED_HEADERS: &str = "content-type;host;x-amz-date;x-amz-target";

/// The most names one listing returns.
const MAX_NAMES: usize = 500;

/// The exceptions AWS answers a bad credential with, none of them a 401.
const CREDENTIAL_EXCEPTIONS: [&str; 6] = [
    "AccessDeniedException",
    "ExpiredTokenException",
    "InvalidClientTokenIdException",
    "InvalidSignatureException",
    "SignatureDoesNotMatch",
    "UnrecognizedClientException",
];

/// A client with one access key of an AWS account.
#[derive(Debug, Clone)]
pub(super) struct Aws {
    http: Http,
    endpoint: String,
    /// The `Host` a request to the endpoint carries.
    host: String,
    region: String,
    access_key_id: Secret,
    secret_access_key: Secret,
}

fn credentials_refused(status: u16, body: &str) -> bool {
    status == 403
        || super::exception_of(body)
            .is_some_and(|kind| CREDENTIAL_EXCEPTIONS.contains(&kind.as_str()))
}

fn hmac(key: &[u8], text: &[u8]) -> Result<Vec<u8>, VaultError> {
    let mut mac = HmacSha256::new_from_slice(key).map_err(|_| VaultError::Refused {
        provider: PROVIDER,
        detail: "the request could not be signed".to_owned(),
    })?;
    mac.update(text);
    Ok(mac.finalize().into_bytes().to_vec())
}

/// The endpoint of the region, or the one in the config, with the `Host` its
/// requests carry: a custom endpoint keeps a port that is not the usual one.
fn endpoint(config: Config<'_>, region: &str) -> Result<(String, String), VaultError> {
    let invalid = || VaultError::Refused {
        provider: PROVIDER,
        detail: "endpoint is not the address of a Secrets Manager API".to_owned(),
    };
    let endpoint = config.optional("endpoint").map_or_else(
        || format!("https://{SERVICE}.{region}.amazonaws.com"),
        |endpoint| endpoint.trim_end_matches('/').to_owned(),
    );
    let parsed = reqwest::Url::parse(&endpoint).map_err(|_| invalid())?;
    let host = parsed.host_str().ok_or_else(invalid)?;
    let host = parsed.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}"));
    Ok((endpoint, host))
}

impl Aws {
    pub(super) fn new(config: &Value) -> Result<Self, VaultError> {
        let config = Config::new(PROVIDER, config);
        let access_key_id = Secret::new(config.required("access_key_id")?);
        let secret_access_key = Secret::new(config.required("secret_access_key")?);
        let region = config.required("region")?.to_owned();
        let (endpoint, host) = endpoint(config, &region)?;
        Ok(Self {
            http: Http::new(PROVIDER, vec![access_key_id.clone(), secret_access_key.clone()])?,
            endpoint,
            host,
            region,
            access_key_id,
            secret_access_key,
        })
    }

    /// A `POST` of `body` that asks for `target`, signed for this minute.
    fn signed(&self, target: &str, body: &str) -> Result<reqwest::RequestBuilder, VaultError> {
        let now = chrono::Utc::now();
        let day = now.format("%Y%m%d").to_string();
        let date = now.format("%Y%m%dT%H%M%SZ").to_string();
        // The target names the service as the JSON protocol does
        // (`SecretsManager.ListSecrets`), not as the signing scope does.
        let amz_target = format!("SecretsManager.{target}");
        let payload_hash = hex::encode(Sha256::digest(body.as_bytes()));
        let canonical = format!(
            "POST\n/\n\ncontent-type:{CONTENT_TYPE}\nhost:{}\nx-amz-date:{date}\nx-amz-target:{amz_target}\n\n{SIGNED_HEADERS}\n{payload_hash}",
            self.host
        );
        let scope = format!("{day}/{}/{SERVICE}/aws4_request", self.region);
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n{date}\n{scope}\n{}",
            hex::encode(Sha256::digest(canonical.as_bytes()))
        );
        let signing_key = [
            format!("AWS4{}", self.secret_access_key.expose()).into_bytes(),
            day.as_bytes().to_vec(),
            self.region.as_bytes().to_vec(),
            SERVICE.as_bytes().to_vec(),
            b"aws4_request".to_vec(),
        ]
        .into_iter()
        .try_fold(Vec::new(), |key, text| hmac(&key, &text))?;
        let signature = hex::encode(hmac(&signing_key, to_sign.as_bytes())?);
        let authorization = format!(
            "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={SIGNED_HEADERS}, Signature={signature}",
            self.access_key_id.expose()
        );
        Ok(self
            .http
            .post(format!("{}/", self.endpoint))
            .header(reqwest::header::CONTENT_TYPE, CONTENT_TYPE)
            .header("X-Amz-Target", amz_target)
            .header("X-Amz-Date", date)
            .header(reqwest::header::AUTHORIZATION, authorization)
            .body(body.to_owned()))
    }

    /// Asks the service for `target` with `request`, and reads its answer.
    async fn call(&self, target: &str, request: &Value) -> Result<Value, VaultError> {
        let unreadable = || VaultError::BadAnswer {
            provider: PROVIDER,
            detail: "the request could not be written".to_owned(),
        };
        let body = serde_json::to_string(request).map_err(|_| unreadable())?;
        let response = self.http.send(self.signed(target, &body)?, credentials_refused).await?;
        self.http.read_json(response).await
    }

    /// The text of the secret `name`: AWS answers a missing one with an
    /// exception that is read as not found.
    async fn text(&self, name: &str) -> Result<String, VaultError> {
        let answer = self.call("GetSecretValue", &json!({ "SecretId": name })).await?;
        let unreadable = |detail: &str| VaultError::Refused {
            provider: PROVIDER,
            detail: format!("secret \"{name}\": {detail}"),
        };
        answer
            .get("SecretString")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| unreadable("it has no text value, and binary secrets are not read"))
    }

    pub(super) async fn test_connection(&self) -> Result<(), VaultError> {
        self.call("ListSecrets", &json!({ "MaxResults": 1 })).await.map(|_| ())
    }

    pub(super) async fn list_secret_names(&self) -> Result<Vec<String>, VaultError> {
        let mut names = Vec::new();
        let mut next: Option<String> = None;
        let mut pages = 0;
        loop {
            let mut request = json!({ "MaxResults": 100 });
            if let Some(next) = &next {
                request["NextToken"] = json!(next);
            }
            let answer = self.call("ListSecrets", &request).await?;
            let listed = answer.get("SecretList").and_then(Value::as_array).ok_or_else(|| {
                VaultError::BadAnswer {
                    provider: PROVIDER,
                    detail: "no SecretList in the answer of the listing".to_owned(),
                }
            })?;
            names.extend(
                listed
                    .iter()
                    .filter_map(|secret| secret.get("Name"))
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
            next = answer
                .get("NextToken")
                .and_then(Value::as_str)
                .filter(|next| !next.is_empty())
                .map(str::to_owned);
            pages += 1;
            if next.is_none() || names.len() >= MAX_NAMES || pages >= MAX_PAGES {
                break;
            }
        }
        names.truncate(MAX_NAMES);
        Ok(names)
    }

    pub(super) async fn fetch(
        &self,
        references: &[String],
    ) -> Result<BTreeMap<String, String>, VaultError> {
        let mut values = BTreeMap::new();
        // The text of each secret read so far, by name.
        let mut texts: BTreeMap<&str, String> = BTreeMap::new();
        for reference in references {
            // A reference is a name: with a field, `name:field`. An ARN holds colons of its own.
            let (name, field) = split(reference)?;
            if !texts.contains_key(name) {
                texts.insert(name, self.text(name).await?);
            }
            let Some(text) = texts.get(name) else {
                continue;
            };
            let value = match field {
                None => text.clone(),
                Some(field) => {
                    let json: Value = serde_json::from_str(text).map_err(|_| VaultError::Refused {
                        provider: PROVIDER,
                        detail: format!("secret \"{name}\" is not JSON, so its field \"{field}\" cannot be read"),
                    })?;
                    field_of(&json, field).ok_or_else(|| VaultError::NotFound {
                        provider: PROVIDER,
                        resource: format!("field \"{field}\" of secret \"{name}\""),
                    })?
                }
            };
            values.insert(reference.clone(), value);
        }
        Ok(values)
    }
}

/// The name a reference reads, and the field of the secret when it names one.
fn split(reference: &str) -> Result<(&str, Option<&str>), VaultError> {
    let invalid = || VaultError::InvalidReference {
        provider: PROVIDER,
        reference: reference.to_owned(),
        expected: "the name of the secret, as db/password, with :field for one value of a JSON secret",
    };
    if reference.starts_with("arn:") {
        return Err(invalid());
    }
    Ok(match reference.rsplit_once(':') {
        Some((name, field)) if !name.is_empty() && !field.is_empty() => (name, Some(field)),
        _ => (reference, None),
    })
}
