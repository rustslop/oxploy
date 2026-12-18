//! Maps to: dokploy/packages/server/src/db/schema/sso.ts (OIDC/SAML config storage shape)
//!
//! Pure types for durable SSO provider configuration (OIDC and SAML 2.0),
//! OIDC authorization-URL construction, and SAML 2.0 SP endpoint / attribute
//! resolution helpers.

use serde::{Deserialize, Serialize};
use std::fmt::{self, Write as _};
use utoipa::ToSchema;

/// SSO protocol discriminator for an `sso_provider` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SsoProtocol {
    /// OpenID Connect (OAuth 2.0 authorization-code flow).
    Oidc,
    /// SAML 2.0 Service Provider (SP-initiated Web Browser SSO).
    Saml,
}

/// Outbound SAML 2.0 `AuthnRequest` binding between SP and IdP.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SamlBinding {
    /// HTTP-Redirect binding (OASIS SAML 2.0 Bindings §3.4).
    #[default]
    Redirect,
    /// HTTP-POST binding (OASIS SAML 2.0 Bindings §3.5).
    Post,
}

/// Optional SAML attribute name overrides for mapping IdP assertions to user fields.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SamlAttributeMapping {
    /// Custom SAML attribute name carrying the user's email address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Custom SAML attribute name carrying the user's display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

fn default_true() -> bool {
    true
}

/// SAML 2.0 Service Provider configuration, persisted as JSON on `sso_provider.saml_config`.
///
/// Private key fields (`sp_signing_key`, `sp_decryption_key`) are encrypted at rest
/// with the `enc:` AES-256-GCM envelope by the API layer and redacted from `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SsoSamlConfig {
    /// Full IdP SAML 2.0 metadata XML (`<EntityDescriptor>`).
    ///
    /// When provided, SSO endpoints and IdP signing certificates are read from
    /// this document. When omitted, both `idp_sso_url` and `idp_certificate`
    /// must be supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idp_metadata_xml: Option<String>,
    /// Manual IdP SingleSignOnService URL (used when `idp_metadata_xml` is absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idp_sso_url: Option<String>,
    /// IdP signing X.509 certificate in PEM or bare base64 DER form.
    ///
    /// Required when `idp_metadata_xml` is absent, and also used as the pinned
    /// metadata-signing certificate when `require_signed_metadata` is enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idp_certificate: Option<String>,
    /// Optional SP Entity ID override; defaults to `{admin_url}/api/v1/sso/{provider_id}/metadata`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sp_entity_id: Option<String>,
    /// Optional PEM private key used to sign outbound `AuthnRequest` messages (encrypted at rest).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sp_signing_key: Option<String>,
    /// Optional PEM X.509 certificate corresponding to `sp_signing_key`, published in SP metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sp_signing_certificate: Option<String>,
    /// Optional PEM private key used to decrypt `<EncryptedAssertion>` payloads (encrypted at rest).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sp_decryption_key: Option<String>,
    /// Optional PEM X.509 certificate corresponding to `sp_decryption_key`, published in SP metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sp_encryption_certificate: Option<String>,
    /// Outbound binding used to deliver `AuthnRequest` to the IdP (default: `redirect`).
    #[serde(default)]
    pub request_binding: SamlBinding,
    /// Whether outbound `AuthnRequest` messages are signed with `sp_signing_key`.
    #[serde(default)]
    pub sign_authn_requests: bool,
    /// Require an XML signature directly on the `<Assertion>` element (in addition to
    /// the mandatory Response-or-Assertion signature requirement).
    #[serde(default)]
    pub require_signed_assertions: bool,
    /// Require `idp_metadata_xml` to carry a valid XML signature verified against `idp_certificate`.
    #[serde(default)]
    pub require_signed_metadata: bool,
    /// Set `ForceAuthn="true"` on outbound `AuthnRequest` messages.
    #[serde(default)]
    pub force_authn: bool,
    /// Set `AllowCreate="true"` on `NameIDPolicy` in outbound `AuthnRequest` messages (default: `true`).
    #[serde(default = "default_true")]
    pub allow_create: bool,
    /// Advertised `<NameIDFormat>` URN (defaults to `urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_id_format: Option<String>,
    /// Attribute name overrides for email and display name extraction.
    #[serde(default)]
    pub attribute_mapping: SamlAttributeMapping,
}

impl fmt::Debug for SsoSamlConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SsoSamlConfig")
            .field("has_idp_metadata_xml", &self.idp_metadata_xml.is_some())
            .field("idp_sso_url", &self.idp_sso_url)
            .field("has_idp_certificate", &self.idp_certificate.is_some())
            .field("sp_entity_id", &self.sp_entity_id)
            .field("has_sp_signing_key", &self.sp_signing_key.is_some())
            .field("has_sp_signing_certificate", &self.sp_signing_certificate.is_some())
            .field("has_sp_decryption_key", &self.sp_decryption_key.is_some())
            .field("has_sp_encryption_certificate", &self.sp_encryption_certificate.is_some())
            .field("request_binding", &self.request_binding)
            .field("sign_authn_requests", &self.sign_authn_requests)
            .field("require_signed_assertions", &self.require_signed_assertions)
            .field("require_signed_metadata", &self.require_signed_metadata)
            .field("force_authn", &self.force_authn)
            .field("allow_create", &self.allow_create)
            .field("name_id_format", &self.name_id_format)
            .field("attribute_mapping", &self.attribute_mapping)
            .finish()
    }
}

/// Default SAML 2.0 Service Provider Entity ID for a configured provider slug.
#[must_use]
pub fn default_sp_entity_id(admin_url: &str, provider_id: &str) -> String {
    default_saml_metadata_url(admin_url, provider_id)
}

/// Public SAML 2.0 SP Metadata XML URL for a configured provider slug.
#[must_use]
pub fn default_saml_metadata_url(admin_url: &str, provider_id: &str) -> String {
    format!("{}/api/v1/sso/{provider_id}/metadata", admin_url.trim_end_matches('/'))
}

/// Public SAML 2.0 Assertion Consumer Service (ACS) HTTP-POST URL for a configured provider slug.
#[must_use]
pub fn default_saml_acs_url(admin_url: &str, provider_id: &str) -> String {
    format!("{}/api/v1/sso/{provider_id}/acs", admin_url.trim_end_matches('/'))
}

/// Stable `account.provider_id` namespace for a SAML SSO provider.
#[must_use]
pub fn saml_account_provider_id(provider_id: &str) -> String {
    format!("saml:{provider_id}")
}

/// Perform pure structural validation of a [`SsoSamlConfig`] before parsing metadata/keys.
pub fn validate_saml_config(config: &SsoSamlConfig) -> Result<(), String> {
    let has_metadata = config.idp_metadata_xml.as_deref().is_some_and(|xml| !xml.trim().is_empty());
    let has_sso_url = config.idp_sso_url.as_deref().is_some_and(|u| !u.trim().is_empty());
    let has_cert = config.idp_certificate.as_deref().is_some_and(|c| !c.trim().is_empty());

    if !has_metadata {
        if !has_sso_url {
            return Err("SAML config requires either idp_metadata_xml or idp_sso_url".into());
        }
        if !has_cert {
            return Err(
                "SAML config requires idp_certificate when idp_metadata_xml is omitted".into()
            );
        }
    }

    if let Some(sso_url) = config.idp_sso_url.as_deref() {
        let trimmed = sso_url.trim();
        if !trimmed.is_empty()
            && !trimmed.starts_with("https://")
            && !trimmed.starts_with("http://")
        {
            return Err("idp_sso_url must start with https:// or http://".into());
        }
    }

    if config.require_signed_metadata {
        if !has_metadata {
            return Err("require_signed_metadata requires idp_metadata_xml".into());
        }
        if !has_cert {
            return Err(
                "require_signed_metadata requires idp_certificate to pin the metadata signing key"
                    .into(),
            );
        }
    }

    if config.sign_authn_requests {
        let has_key = config.sp_signing_key.as_deref().is_some_and(|k| !k.trim().is_empty());
        let has_sp_cert =
            config.sp_signing_certificate.as_deref().is_some_and(|c| !c.trim().is_empty());
        if !has_key || !has_sp_cert {
            return Err(
                "sign_authn_requests requires both sp_signing_key and sp_signing_certificate"
                    .into(),
            );
        }
    }

    if config.sp_signing_key.as_deref().is_some_and(|k| !k.trim().is_empty())
        && config.sp_signing_certificate.as_deref().is_none_or(|c| c.trim().is_empty())
    {
        return Err("sp_signing_key requires matching sp_signing_certificate".into());
    }

    if config.sp_decryption_key.as_deref().is_some_and(|k| !k.trim().is_empty())
        && config.sp_encryption_certificate.as_deref().is_none_or(|c| c.trim().is_empty())
    {
        return Err("sp_decryption_key requires matching sp_encryption_certificate".into());
    }

    Ok(())
}

/// Standard SAML attribute names commonly used by IdPs (Keycloak, Entra ID, Okta, Shibboleth)
/// to transmit a user's email address.
const DEFAULT_EMAIL_ATTRIBUTES: &[&str] = &[
    "email",
    "mail",
    "emailAddress",
    "http://schemas.xmlsoap.org/ws/2005/05/identity/claims/emailaddress",
    "urn:oid:0.9.2342.19200300.100.1.3",
];

/// Standard SAML attribute names commonly used to transmit a user's display name.
const DEFAULT_NAME_ATTRIBUTES: &[&str] = &[
    "displayName",
    "name",
    "cn",
    "http://schemas.xmlsoap.org/ws/2005/05/identity/claims/name",
    "http://schemas.microsoft.com/identity/claims/displayname",
    "urn:oid:2.16.840.1.113730.3.1.241",
];

const EMAIL_NAME_ID_FORMAT: &str = "urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress";

fn first_non_empty_attr<'a>(
    attributes: &'a [(String, Vec<String>)],
    candidate_name: &str,
) -> Option<&'a str> {
    attributes
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(candidate_name))
        .and_then(|(_, values)| values.iter().map(|v| v.trim()).find(|v| !v.is_empty()))
}

fn looks_like_email(value: &str) -> bool {
    let trimmed = value.trim();
    let Some((local, domain)) = trimmed.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && !trimmed.chars().any(char::is_whitespace)
}

/// Extract a normalized lowercase email address from a verified SAML assertion.
#[must_use]
pub fn extract_saml_email(
    name_id: &str,
    name_id_format: Option<&str>,
    attributes: &[(String, Vec<String>)],
    mapping: &SamlAttributeMapping,
) -> Option<String> {
    if let Some(custom) = mapping.email.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && let Some(val) = first_non_empty_attr(attributes, custom)
        && looks_like_email(val)
    {
        return Some(val.to_ascii_lowercase());
    }

    for attr_name in DEFAULT_EMAIL_ATTRIBUTES {
        if let Some(val) = first_non_empty_attr(attributes, attr_name)
            && looks_like_email(val)
        {
            return Some(val.to_ascii_lowercase());
        }
    }

    let trimmed_name_id = name_id.trim();
    if looks_like_email(trimmed_name_id)
        && (name_id_format.is_none()
            || name_id_format == Some(EMAIL_NAME_ID_FORMAT)
            || name_id_format
                .is_some_and(|fmt| fmt.ends_with(":unspecified") || fmt.ends_with(":emailAddress")))
    {
        return Some(trimmed_name_id.to_ascii_lowercase());
    }

    None
}

/// Extract an optional display name from a verified SAML assertion.
#[must_use]
pub fn extract_saml_display_name(
    attributes: &[(String, Vec<String>)],
    mapping: &SamlAttributeMapping,
) -> Option<String> {
    if let Some(custom) = mapping.name.as_deref().map(str::trim).filter(|s| !s.is_empty())
        && let Some(val) = first_non_empty_attr(attributes, custom)
    {
        return Some(val.to_owned());
    }

    for attr_name in DEFAULT_NAME_ATTRIBUTES {
        if let Some(val) = first_non_empty_attr(attributes, attr_name) {
            return Some(val.to_owned());
        }
    }

    None
}

/// Check whether `email` belongs to the provider's authorized email `domain`.
#[must_use]
pub fn email_matches_domain(email: &str, domain: &str) -> bool {
    let expected = domain.trim().trim_start_matches('@').to_ascii_lowercase();
    if expected.is_empty() {
        return false;
    }
    let Some((local, actual_domain)) = email.trim().split_once('@') else {
        return false;
    };
    !local.is_empty() && actual_domain.eq_ignore_ascii_case(&expected)
}

/// OIDC provider configuration, persisted as JSON on `sso_provider.oidc_config`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SsoOidcConfig {
    /// OAuth client id issued by the identity provider.
    pub client_id: String,
    /// OAuth client secret (stored encrypted-at-rest by the caller if desired).
    pub client_secret: String,
    /// Authorization endpoint URL.
    pub authorization_url: String,
    /// Token endpoint URL (code exchange).
    pub token_url: String,
    /// Optional userinfo endpoint URL; defaults to OIDC discovery heuristics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub userinfo_url: Option<String>,
    /// Space-separated scopes to request.
    #[serde(default = "default_scopes")]
    pub scopes: String,
}

fn default_scopes() -> String {
    "openid email profile".to_owned()
}

impl SsoOidcConfig {
    /// Scope list split on whitespace.
    #[must_use]
    pub fn scope_list(&self) -> Vec<&str> {
        self.scopes.split_whitespace().collect()
    }
}

/// Build an OIDC authorization redirect URL.
///
/// Uses `response_type=code` and URL-encodes every query component so a
/// hostile issuer/redirect value cannot inject extra parameters.
#[must_use]
pub fn build_oidc_authorize_url(config: &SsoOidcConfig, redirect_uri: &str, state: &str) -> String {
    let mut url = format!(
        "{}{}client_id={}&redirect_uri={}&response_type=code&state={}",
        config.authorization_url,
        if config.authorization_url.contains('?') { '&' } else { '?' },
        urlencode(&config.client_id),
        urlencode(redirect_uri),
        urlencode(state),
    );
    if !config.scopes.trim().is_empty() {
        url.push_str("&scope=");
        url.push_str(&urlencode(&config.scopes));
    }
    url
}

/// Percent-encode a query component per `application/x-www-form-urlencoded`.
fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn config() -> SsoOidcConfig {
        SsoOidcConfig {
            client_id: "cid 1".into(),
            client_secret: "secret".into(),
            authorization_url: "https://idp.example/authorize".into(),
            token_url: "https://idp.example/token".into(),
            userinfo_url: Some("https://idp.example/userinfo".into()),
            scopes: "openid email".into(),
        }
    }

    #[test]
    fn authorize_url_contains_required_params() {
        let url = build_oidc_authorize_url(&config(), "https://app/cb", "st&ate");
        assert!(url.starts_with("https://idp.example/authorize?"));
        assert!(url.contains("client_id=cid%201"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("state=st%26ate"));
        assert!(url.contains("scope=openid%20email"));
    }

    #[test]
    fn authorize_url_uses_ampersand_when_issuer_has_query() {
        let mut cfg = config();
        cfg.authorization_url = "https://idp.example/authorize?tenant=t1".into();
        let url = build_oidc_authorize_url(&cfg, "https://app/cb", "s");
        assert!(url.starts_with("https://idp.example/authorize?tenant=t1&"));
    }

    #[test]
    fn authorize_url_omits_empty_scope() {
        let mut cfg = config();
        cfg.scopes = "   ".into();
        let url = build_oidc_authorize_url(&cfg, "https://app/cb", "s");
        assert!(!url.contains("scope="));
    }

    #[test]
    fn default_scopes_applied_on_deserialize() {
        let json = r#"{"client_id":"a","client_secret":"b","authorization_url":"https://x","token_url":"https://y"}"#;
        let cfg: SsoOidcConfig = serde_json::from_str(json).unwrap();
        assert_eq!(cfg.scopes, "openid email profile");
        assert_eq!(cfg.userinfo_url, None);
    }

    #[test]
    fn scope_list_splits_whitespace() {
        assert_eq!(config().scope_list(), vec!["openid", "email"]);
    }

    #[test]
    fn urlencode_keeps_unreserved_and_encodes_specials() {
        assert_eq!(urlencode("aZ09-_.~"), "aZ09-_.~");
        assert_eq!(urlencode("a b&c=d"), "a%20b%26c%3Dd");
        assert_eq!(urlencode("é"), "%C3%A9");
    }
}
