//! WebAuthn / Passkey helpers backed by `webauthn-rs` (IAM-021, P14.S08).

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::digest::{SHA256, digest};
use url::Url;

pub use webauthn_rs::prelude::{
    AttestationMetadata, AuthenticationResult, CreationChallengeResponse, Credential, Passkey,
    PasskeyAuthentication, PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential,
    RequestChallengeResponse, Uuid, Webauthn, WebauthnBuilder,
};

/// Build a [`Webauthn`] relying party bound to the panel's public URL.
///
/// The RP ID is the host of `admin_url` and its origin the parsed `admin_url`,
/// so a passkey works only where the panel is served at that address.
pub fn build_webauthn(admin_url: &str, rp_name: &str) -> Result<Webauthn, String> {
    let rp_origin = Url::parse(admin_url)
        .map_err(|err| format!("invalid admin_url for WebAuthn RP origin: {err}"))?;
    let rp_id = rp_origin
        .host_str()
        .ok_or_else(|| "admin_url has no host for WebAuthn RP ID".to_owned())?;
    WebauthnBuilder::new(rp_id, &rp_origin)
        .map_err(|err| format!("invalid WebAuthn RP configuration: {err}"))?
        .rp_name(rp_name)
        .build()
        .map_err(|err| format!("failed to build WebAuthn RP: {err}"))
}

/// Map an Oxploy user ID to the WebAuthn user handle of its account.
///
/// A user ID that already is a UUID is used as is. Any other ID gets the first
/// 16 bytes of the SHA-256 of `oxploy-webauthn-user:{id}`, with the version and
/// variant bits set, so the account keeps one opaque handle across every
/// registration and the handle carries no part of the ID itself.
pub fn user_id_to_uuid(user_id: &str) -> Uuid {
    if let Ok(parsed) = Uuid::parse_str(user_id) {
        return parsed;
    }
    let hash = digest(&SHA256, format!("oxploy-webauthn-user:{user_id}").as_bytes());
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&hash.as_ref()[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// Encode raw credential ID bytes as URL-safe unpadded base64, the form the
/// `passkey.credential_id` column stores.
pub fn encode_credential_id(cred_id: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(cred_id)
}

/// Serialize a [`Passkey`] to the JSON kept in `passkey.public_key`.
pub fn serialize_passkey(passkey: &Passkey) -> Result<String, String> {
    serde_json::to_string(passkey).map_err(|err| format!("failed to serialize passkey: {err}"))
}

/// Read a [`Passkey`] back from the JSON kept in `passkey.public_key`.
pub fn deserialize_passkey(raw: &str) -> Result<Passkey, String> {
    serde_json::from_str(raw).map_err(|err| format!("failed to deserialize passkey: {err}"))
}

/// What the `passkey` table shows about a credential next to its public key.
#[derive(Debug, Clone)]
pub struct PasskeyMetadata {
    /// The authenticator may hold the key on several devices or back it up.
    pub backup_eligible: bool,
    /// The authenticator reports the key as currently backed up or synced.
    pub backed_up: bool,
    /// `multiDevice` when the key is backup eligible, else `singleDevice`.
    pub device_type: &'static str,
    /// JSON array of the transports the credential answered with at registration.
    pub transports: Option<String>,
    /// The authenticator model GUID, when its attestation carried one.
    pub aaguid: Option<String>,
    /// The signature counter at the time of the credential's last update.
    pub counter: u32,
}

/// Read the display metadata of a [`Passkey`].
///
/// This is the one place the `danger-credential-internals` feature is used, for
/// the purpose its documentation names: a storage mechanism beside the
/// serialized credential. The fields are read and never written.
pub fn passkey_metadata(passkey: &Passkey) -> PasskeyMetadata {
    let credential = Credential::from(passkey.clone());
    let aaguid = match &credential.attestation.metadata {
        AttestationMetadata::Packed { aaguid } | AttestationMetadata::Tpm { aaguid, .. } => {
            Some(aaguid.to_string())
        }
        _ => None,
    };
    PasskeyMetadata {
        backup_eligible: credential.backup_eligible,
        backed_up: credential.backup_state,
        device_type: if credential.backup_eligible { "multiDevice" } else { "singleDevice" },
        transports: credential.transports.as_ref().and_then(|t| serde_json::to_string(t).ok()),
        aaguid,
        counter: u32::try_from(credential.counter).unwrap_or(u32::MAX),
    }
}
