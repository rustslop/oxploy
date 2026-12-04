//! Signature Version 4 for one request to an AWS service.
//!
//! Only what EC2 is asked with here is signed: a `POST` of a form, to a
//! host, with no query string. The four headers that are signed are listed
//! in [`SIGNED_HEADERS`], and the request carries each of them.

use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use crate::error::InfraError;

type HmacSha256 = Hmac<Sha256>;

/// The headers a request signs, in the order the canonical request lists them.
const SIGNED_HEADERS: &str = "content-type;host;x-amz-content-sha256;x-amz-date";

/// The headers a signed request carries besides its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SignedRequest {
    /// `x-amz-date`.
    pub date: String,
    /// `x-amz-content-sha256`.
    pub content_hash: String,
    /// `Authorization`.
    pub authorization: String,
}

/// The keys and the place a request is signed for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SigV4<'a> {
    /// The access key id.
    pub access_key_id: &'a str,
    /// The secret access key.
    pub secret_access_key: &'a str,
    /// The region of the service's endpoint.
    pub region: &'a str,
    /// The service, as `ec2`.
    pub service: &'a str,
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn hmac(key: &[u8], text: &[u8]) -> Result<Vec<u8>, InfraError> {
    let mut mac = HmacSha256::new_from_slice(key).map_err(|e| {
        InfraError::OperationFailed(format!("the request could not be signed: {e}"))
    })?;
    mac.update(text);
    Ok(mac.finalize().into_bytes().to_vec())
}

impl SigV4<'_> {
    /// The three headers that sign a `POST` of `body` to `host` at `path`,
    /// made at `now`.
    ///
    /// # Errors
    ///
    /// [`InfraError::OperationFailed`] when HMAC-SHA256 refuses a key.
    pub(crate) fn sign(
        &self,
        host: &str,
        path: &str,
        content_type: &str,
        body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<SignedRequest, InfraError> {
        let day = now.format("%Y%m%d").to_string();
        let date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let payload_hash = hex(&Sha256::digest(body));
        let canonical = format!(
            "POST\n{path}\n\ncontent-type:{content_type}\nhost:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{date}\n\n{SIGNED_HEADERS}\n{payload_hash}"
        );
        let scope = format!("{day}/{}/{}/aws4_request", self.region, self.service);
        let to_sign = format!(
            "AWS4-HMAC-SHA256\n{date}\n{scope}\n{}",
            hex(&Sha256::digest(canonical.as_bytes()))
        );
        let date_key = hmac(format!("AWS4{}", self.secret_access_key).as_bytes(), day.as_bytes())?;
        let region_key = hmac(&date_key, self.region.as_bytes())?;
        let service_key = hmac(&region_key, self.service.as_bytes())?;
        let signing_key = hmac(&service_key, b"aws4_request")?;
        let signature = hex(&hmac(&signing_key, to_sign.as_bytes())?);
        Ok(SignedRequest {
            date,
            content_hash: payload_hash,
            authorization: format!(
                "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={SIGNED_HEADERS}, Signature={signature}",
                self.access_key_id
            ),
        })
    }
}
