//! Checking that a message really comes from Amazon SNS.

use crate::error::ApiError;
use crate::state::AppState;
use base64::Engine;
use rsa::RsaPublicKey;
use rsa::pkcs1v15::{Signature, VerifyingKey};
use rsa::pkcs8::DecodePublicKey;
use rsa::signature::Verifier;
use serde::Deserialize;
use std::fmt::Write as _;
use std::time::Duration;

/// An SNS delivery, in either direction of a subscription.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SnsMessage {
    pub r#type: String,
    pub message_id: String,
    pub topic_arn: String,
    pub message: String,
    pub timestamp: String,
    pub subject: Option<String>,
    pub signature: String,
    pub signature_version: String,
    #[serde(rename = "SigningCertURL")]
    pub signing_cert_url: String,
    #[serde(rename = "SubscribeURL")]
    pub subscribe_url: Option<String>,
    pub token: Option<String>,
}

impl SnsMessage {
    fn signed_text(&self) -> String {
        let fields: [(&str, Option<&str>); 7] = [
            ("Message", Some(&self.message)),
            ("MessageId", Some(&self.message_id)),
            ("Subject", self.subject.as_deref().filter(|_| self.r#type == "Notification")),
            (
                "SubscribeURL",
                self.subscribe_url.as_deref().filter(|_| self.r#type != "Notification"),
            ),
            ("Timestamp", Some(&self.timestamp)),
            ("Token", self.token.as_deref().filter(|_| self.r#type != "Notification")),
            ("TopicArn", Some(&self.topic_arn)),
        ];
        let mut text: String = fields
            .iter()
            .filter_map(|(name, value)| value.map(|v| format!("{name}\n{v}\n")))
            .collect();
        let _ = writeln!(text, "Type\n{}", self.r#type);
        text
    }
}

fn refused(why: &str) -> ApiError {
    ApiError::Forbidden(format!("SNS message refused: {why}"))
}

fn region_of(topic_arn: &str) -> Option<&str> {
    let mut parts = topic_arn.split(':');
    let (arn, partition, service) = (parts.next()?, parts.next()?, parts.next()?);
    let region = parts.next()?;
    (arn == "arn" && partition.starts_with("aws") && service == "sns" && !region.is_empty())
        .then_some(region)
}

/// An `https` address on the SNS host of the topic's own region. Anything else
/// would let a sender choose the certificate that vouches for them.
fn sns_url(raw: &str, topic_arn: &str) -> Result<url::Url, ApiError> {
    let region = region_of(topic_arn).ok_or_else(|| refused("the topic ARN is not valid"))?;
    let url = url::Url::parse(raw).map_err(|_| refused("an address is not a URL"))?;
    let host = url.host_str().unwrap_or_default();
    let expected =
        [format!("sns.{region}.amazonaws.com"), format!("sns.{region}.amazonaws.com.cn")];
    if url.scheme() != "https"
        || !expected.iter().any(|e| e == host)
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(refused("an address is not an Amazon SNS address of the topic's region"));
    }
    Ok(url)
}

async fn get(state: &AppState, url: url::Url) -> Result<Vec<u8>, ApiError> {
    let target = match state.sns_api_base() {
        Some(base) => {
            let query = url.query().map_or_else(String::new, |q| format!("?{q}"));
            format!("{base}{}{query}", url.path())
        }
        None => url.to_string(),
    };
    let client = oxploy_infra::outbound::guarded_client(
        reqwest::Client::builder().timeout(Duration::from_secs(10)),
        0,
    )
    .map_err(|e| ApiError::Internal(format!("SNS client: {e}")))?;
    let response = client
        .get(target)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| ApiError::Upstream(format!("SNS request failed: {}", e.without_url())))?;
    let body = response
        .bytes()
        .await
        .map_err(|e| ApiError::Upstream(format!("SNS request failed: {}", e.without_url())))?;
    Ok(body.to_vec())
}

/// Verify the signature of `message` against the certificate it names.
pub async fn verify(state: &AppState, message: &SnsMessage) -> Result<(), ApiError> {
    let url = sns_url(&message.signing_cert_url, &message.topic_arn)?;
    let certificate = std::path::Path::new(url.path()).extension().is_some_and(|e| e == "pem");
    if !certificate || url.query().is_some() {
        return Err(refused("the certificate address does not name a certificate"));
    }
    let pem = get(state, url).await?;
    let (_, pem) = x509_parser::pem::parse_x509_pem(&pem)
        .map_err(|_| refused("the certificate is not PEM"))?;
    let certificate = pem.parse_x509().map_err(|_| refused("the certificate cannot be read"))?;
    let key = RsaPublicKey::from_public_key_der(certificate.public_key().raw)
        .map_err(|_| refused("the certificate has no RSA key"))?;
    let signature = base64::engine::general_purpose::STANDARD
        .decode(&message.signature)
        .ok()
        .and_then(|bytes| Signature::try_from(bytes.as_slice()).ok())
        .ok_or_else(|| refused("the signature cannot be read"))?;
    let text = message.signed_text();
    let checked = match message.signature_version.as_str() {
        "1" => VerifyingKey::<sha1::Sha1>::new(key).verify(text.as_bytes(), &signature),
        "2" => VerifyingKey::<rsa::sha2::Sha256>::new(key).verify(text.as_bytes(), &signature),
        _ => return Err(refused("unknown signature version")),
    };
    checked.map_err(|_| refused("the signature does not match"))
}

/// Confirm the subscription that `message` asks for.
pub async fn confirm(state: &AppState, message: &SnsMessage) -> Result<(), ApiError> {
    let address = message.subscribe_url.as_deref().ok_or_else(|| refused("no SubscribeURL"))?;
    let url = sns_url(address, &message.topic_arn)?;
    get(state, url).await.map(drop)
}
