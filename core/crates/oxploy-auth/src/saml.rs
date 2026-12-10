//! SP-initiated SAML 2.0 Web Browser SSO built on `saml-rs` + `bergshamra` (`aws-lc`).
//!
//! Built clean-room from OASIS SAML 2.0 Core, Bindings, Profiles, and Metadata
//! specifications (decision D-12; IAM-017, P14.S06).
//!
//! Security invariants enforced on every response:
//! - XML signature verification uses only certificates declared in the configured
//!   IdP metadata (`trusted_keys_only`), never attacker-supplied inline certificates.
//! - Weak signature/digest algorithms (MD5, RIPEMD-160), RSA keys shorter than
//!   2048 bits, `ds:Object` smuggling, duplicate XML IDs, and XML Signature
//!   Wrapping (XSW) structures are rejected fail-closed (`XmlSignatureProfile::ExcludeWeakAlgorithms`).
//! - Audience restriction evaluation is strictly enforced (`AudienceValidationPolicy::Validate`):
//!   both wrong audiences and omitted `<AudienceRestriction>` elements are rejected.
//! - Strict `InResponseTo`, `RelayState`, `Destination`, `Recipient`, `Issuer`,
//!   bearer `SubjectConfirmation`, and `NotBefore`/`NotOnOrAfter` checks are enforced.
//! - Replay protection collects every `ResponseId` and `AssertionId` with its
//!   effective `NotOnOrAfter` + clock-skew deadline so the caller commits them
//!   atomically to PostgreSQL before issuing a session.

use std::fmt;
use std::time::SystemTime;

use oxploy_domain::sso::{SamlBinding, SsoSamlConfig, validate_saml_config};
use saml_rs::constants::{Binding, CertUse, name_id_format};
use saml_rs::metadata::{Endpoint, IdpMetadataConfig, generate_idp_metadata};
use saml_rs::{
    AcsEndpoint, AssertionSignaturePolicy, AudienceValidationPolicy, AuthnRequest,
    AuthnRequestSigningPolicy, BrowserInput, CertificatePem, ClockSkew, Credentials, EntityId,
    ForceAuthn, FormField, IdpDescriptor, LogoutPolicy, MetadataTrustPolicy, NameIdCreationPolicy,
    NameIdFormat, PendingAuthnRequest, PendingSnapshot, PrivateKeyPem, RelayStateParam,
    ReplayCache, ReplayKey, ReplayPolicy, ResponseSignaturePolicy, Saml, SamlError,
    SamlValidationContext, Sp, SpConfig, SpValidationPolicy, SsoResponse, SsoResponseBinding,
    StartSso, XmlSignatureProfile,
};
use serde::{Deserialize, Serialize};

/// Categorized errors produced by SAML 2.0 configuration, login start, or ACS verification.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum SamlAuthError {
    /// Invalid SP or IdP configuration, metadata XML, or cryptographic key material.
    #[error("invalid SAML configuration: {0}")]
    Config(String),
    /// XML signature missing, invalid, wrapped (XSW), untrusted, or using a disallowed algorithm.
    #[error("SAML signature verification failed: {0}")]
    SignatureInvalid(String),
    /// Assertion `<AudienceRestriction>` is missing or does not include this SP's entity ID.
    #[error("SAML audience mismatch: {0}")]
    AudienceMismatch(String),
    /// Duplicate SAML response or assertion identifier detected.
    #[error("SAML replay detected: {0}")]
    ReplayDetected(String),
    /// Assertion, subject confirmation, session, or metadata time window is invalid or expired.
    #[error("SAML time window invalid: {0}")]
    TimeWindowInvalid(String),
    /// Issuer, destination, recipient, `InResponseTo`, `RelayState`, or subject confirmation mismatch.
    #[error("SAML correlation check failed: {0}")]
    CorrelationMismatch(String),
    /// Malformed XML/Base64 payload, non-success SAML status, or other protocol failure.
    #[error("SAML protocol error: {0}")]
    ProtocolError(String),
}

impl SamlAuthError {
    fn from_saml_error(err: SamlError) -> Self {
        match err {
            SamlError::PotentialWrappingAttack
            | SamlError::SignedReferenceMismatch
            | SamlError::SignatureMissing
            | SamlError::SignatureVerification { .. }
            | SamlError::AssertionSignatureRequired
            | SamlError::ReferenceResolution { .. }
            | SamlError::NoTrustedCertificate
            | SamlError::CertificateMismatch
            | SamlError::AlgorithmUnsupported
            | SamlError::MissingSigAlg => Self::SignatureInvalid(err.to_string()),

            SamlError::AudienceMismatch { .. } | SamlError::UnmatchAudience => {
                Self::AudienceMismatch(err.to_string())
            }

            SamlError::ReplayDetected { .. } => Self::ReplayDetected(err.to_string()),

            SamlError::TimeWindowInvalid { .. } | SamlError::ExpiredSession => {
                Self::TimeWindowInvalid(err.to_string())
            }

            SamlError::IssuerMismatch { .. }
            | SamlError::UnmatchIssuer
            | SamlError::DestinationMismatch { .. }
            | SamlError::UnmatchDestination
            | SamlError::InResponseToMismatch { .. }
            | SamlError::InvalidInResponseTo
            | SamlError::RelayStateMismatch { .. }
            | SamlError::SubjectConfirmationInvalid { .. }
            | SamlError::SubjectUnconfirmed
            | SamlError::PrincipalMismatch => Self::CorrelationMismatch(err.to_string()),

            other => Self::ProtocolError(other.to_string()),
        }
    }
}

/// Persistable snapshot of an outbound SP-initiated `AuthnRequest` for DB storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SerializedPendingAuthnRequest {
    /// SAML `AuthnRequest/@ID` correlated against `Response/@InResponseTo`.
    pub request_id: String,
    /// Opaque `RelayState` value (at most 80 bytes per SAML Bindings 2.0).
    pub relay_state: String,
    /// Expected IdP Entity ID.
    pub idp_entity_id: String,
    /// Expected response binding (`"post"`).
    pub expected_binding: String,
    /// Outbound request binding (`"redirect"` or `"post"`).
    pub request_binding: Option<String>,
    /// Selected ACS endpoint URL.
    pub acs_url: String,
    /// Selected ACS endpoint binding (`"post"`).
    pub acs_binding: String,
    /// Optional ACS endpoint index.
    pub acs_index: Option<u16>,
    /// Whether the selected ACS endpoint is marked default.
    pub acs_is_default: bool,
}

impl SerializedPendingAuthnRequest {
    fn from_pending(pending: &PendingAuthnRequest) -> Result<Self, SamlAuthError> {
        let snapshot = pending.snapshot();
        let relay_state = snapshot
            .relay_state
            .as_deref()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                SamlAuthError::ProtocolError("missing relay state on pending request".into())
            })?
            .to_owned();
        Ok(Self {
            request_id: snapshot.id,
            relay_state,
            idp_entity_id: snapshot.peer_entity_id,
            expected_binding: snapshot.expected_binding,
            request_binding: snapshot.request_binding,
            acs_url: snapshot.acs_url,
            acs_binding: snapshot.acs_binding,
            acs_index: snapshot.acs_index,
            acs_is_default: snapshot.acs_is_default,
        })
    }

    fn to_pending(&self) -> Result<PendingAuthnRequest, SamlAuthError> {
        let relay = RelayStateParam::try_from_option(Some(self.relay_state.clone()))
            .map_err(|e| SamlAuthError::ProtocolError(e.to_string()))?;
        let mut snapshot = PendingSnapshot::<AuthnRequest>::authn_request(
            self.request_id.clone(),
            relay,
            self.idp_entity_id.clone(),
            self.expected_binding.clone(),
            self.acs_url.clone(),
            self.acs_binding.clone(),
        );
        snapshot.request_binding.clone_from(&self.request_binding);
        snapshot.acs_index = self.acs_index;
        snapshot.acs_is_default = self.acs_is_default;
        PendingAuthnRequest::from_snapshot(snapshot).map_err(SamlAuthError::from_saml_error)
    }
}

/// Browser dispatch instructions for an SP-initiated SAML login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SamlOutbound {
    /// Redirect the browser via HTTP-Redirect binding (`GET` to `url`).
    Redirect {
        /// Complete IdP SingleSignOnService URL containing `SAMLRequest` and `RelayState`.
        url: String,
    },
    /// Submit an HTML form via HTTP-POST binding (`POST` to `action` with hidden `fields`).
    Post {
        /// IdP SingleSignOnService POST endpoint URL.
        action: String,
        /// Form fields (`SAMLRequest`, `RelayState`).
        fields: Vec<(String, String)>,
    },
}

/// Output of starting an SP-initiated SAML login.
#[derive(Debug, Clone)]
pub struct StartedSamlLogin {
    /// Browser dispatch payload (redirect URL or POST form fields).
    pub outbound: SamlOutbound,
    /// Persistable pending request state to store before redirecting the browser.
    pub pending: SerializedPendingAuthnRequest,
}

/// One replay-protection key extracted from a verified SAML response/assertion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SamlReplayRecord {
    /// Stable namespaced key (e.g. `response_id:...`, `assertion_id:...`).
    pub cache_key: String,
    /// Instant after which the replay entry may expire.
    pub expires_at: SystemTime,
}

/// Cryptographically verified SAML 2.0 assertion identity and attributes.
#[derive(Debug, Clone)]
pub struct VerifiedSamlAssertion {
    /// Verified IdP Issuer Entity ID.
    pub issuer: String,
    /// Verified SAML `Response/@ID`.
    pub response_id: String,
    /// Verified consumed `Assertion/@ID`.
    pub assertion_id: String,
    /// Authenticated principal `NameID` value.
    pub name_id: String,
    /// Optional `NameID/@Format` URN.
    pub name_id_format: Option<String>,
    /// Extracted SAML attributes (`(name, values)`).
    pub attributes: Vec<(String, Vec<String>)>,
    /// Replay keys (`ResponseId` + all `AssertionId`s) with expiration instants that
    /// the caller MUST persist atomically before issuing a session.
    pub replay_entries: Vec<SamlReplayRecord>,
    /// Number of cryptographically verified embedded XML signatures covering this session.
    pub verified_signature_count: usize,
}

/// Configured SAML 2.0 Service Provider paired with its trusted IdP descriptor.
pub struct SamlServiceProvider {
    sp: Saml<Sp>,
    idp: IdpDescriptor,
    request_binding: SamlBinding,
    force_authn: bool,
}

impl fmt::Debug for SamlServiceProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SamlServiceProvider")
            .field("idp_entity_id", &self.idp.entity_id().as_str())
            .field("request_binding", &self.request_binding)
            .field("force_authn", &self.force_authn)
            .finish_non_exhaustive()
    }
}

fn parse_name_id_format(raw: Option<&str>) -> NameIdFormat {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None | Some(name_id_format::EMAIL_ADDRESS) => NameIdFormat::EmailAddress,
        Some(name_id_format::PERSISTENT) => NameIdFormat::Persistent,
        Some(name_id_format::TRANSIENT) => NameIdFormat::Transient,
        Some(name_id_format::ENTITY) => NameIdFormat::Entity,
        Some(name_id_format::UNSPECIFIED) => NameIdFormat::Unspecified,
        Some(name_id_format::KERBEROS) => NameIdFormat::Kerberos,
        Some(name_id_format::WINDOWS_DOMAIN_QUALIFIED_NAME) => {
            NameIdFormat::WindowsDomainQualifiedName
        }
        Some(name_id_format::X509_SUBJECT_NAME) => NameIdFormat::X509SubjectName,
        Some(other) => NameIdFormat::Custom(other.to_owned()),
    }
}

/// Synchronous `ReplayCache` adapter that records every `(ReplayKey, expires_at)`
/// emitted by `saml-rs` during validation so the async API layer can commit them
/// atomically into PostgreSQL without blocking the Tokio runtime.
struct CollectingReplayCache {
    entries: Vec<SamlReplayRecord>,
}

impl CollectingReplayCache {
    fn new() -> Self {
        Self { entries: Vec::new() }
    }
}

impl ReplayCache for CollectingReplayCache {
    fn check_and_store(&mut self, key: ReplayKey, expires_at: SystemTime) -> Result<(), SamlError> {
        let cache_key = key.cache_key();
        if self.entries.iter().any(|entry| entry.cache_key == cache_key) {
            return Err(SamlError::ReplayDetected { key: cache_key });
        }
        self.entries.push(SamlReplayRecord { cache_key, expires_at });
        Ok(())
    }
}

impl SamlServiceProvider {
    /// Build and validate a SAML 2.0 Service Provider and its trusted IdP descriptor.
    ///
    /// Expects `config.sp_signing_key` and `config.sp_decryption_key` to already be
    /// decrypted PEM strings (never `enc:` ciphertexts).
    pub fn from_config(
        issuer: &str,
        sp_entity_id: &str,
        acs_url: &str,
        config: &SsoSamlConfig,
    ) -> Result<Self, SamlAuthError> {
        validate_saml_config(config).map_err(SamlAuthError::Config)?;

        let entity_id =
            EntityId::try_new(sp_entity_id).map_err(|e| SamlAuthError::Config(e.to_string()))?;
        let acs = AcsEndpoint::post(acs_url)
            .map_err(|e| SamlAuthError::Config(e.to_string()))?
            .mark_default();

        let credentials = Credentials {
            signing_key: config
                .sp_signing_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PrivateKeyPem::new),
            signing_certificate: config
                .sp_signing_certificate
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(CertificatePem::new),
            decryption_key: config
                .sp_decryption_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PrivateKeyPem::new),
            encryption_certificate: config
                .sp_encryption_certificate
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(CertificatePem::new),
            ..Credentials::default()
        };

        let validation = SpValidationPolicy {
            assertions: if config.require_signed_assertions {
                AssertionSignaturePolicy::RequireSigned
            } else {
                AssertionSignaturePolicy::AllowUnsignedForCompatibility
            },
            responses: ResponseSignaturePolicy::RequireForEncryptedCbc,
            xml_signatures: XmlSignatureProfile::ExcludeWeakAlgorithms,
            authn_requests: if config.sign_authn_requests {
                AuthnRequestSigningPolicy::Sign
            } else {
                AuthnRequestSigningPolicy::DoNotSignForCompatibility
            },
            audience: AudienceValidationPolicy::Validate,
            name_id_creation: if config.allow_create {
                NameIdCreationPolicy::AllowCreate
            } else {
                NameIdCreationPolicy::DoNotAllowCreate
            },
            logout: LogoutPolicy::recommended(),
        };

        let sp_config = SpConfig::builder(entity_id)
            .acs_endpoint(acs)
            .name_id_format(parse_name_id_format(config.name_id_format.as_deref()))
            .credentials(credentials)
            .validation(validation)
            .build()
            .map_err(|e| SamlAuthError::Config(e.to_string()))?;

        let sp = Saml::sp(sp_config).map_err(|e| SamlAuthError::Config(e.to_string()))?;
        let idp = build_idp_descriptor(issuer, config)?;

        if idp.metadata().x509_certificates(CertUse::Signing).is_empty() {
            return Err(SamlAuthError::Config(
                "IdP metadata contains no signing X.509 certificate".into(),
            ));
        }

        Ok(Self {
            sp,
            idp,
            request_binding: config.request_binding,
            force_authn: config.force_authn,
        })
    }

    /// Generate this Service Provider's SAML 2.0 `<md:EntityDescriptor>` metadata XML.
    #[must_use]
    pub fn metadata_xml(&self) -> &str {
        self.sp.metadata_xml()
    }

    /// Build an SP-initiated `AuthnRequest` and its persistable pending state.
    pub fn start_login(&self, relay_state: &str) -> Result<StartedSamlLogin, SamlAuthError> {
        let relay = RelayStateParam::try_from_option(Some(relay_state.to_owned()))
            .map_err(|e| SamlAuthError::ProtocolError(e.to_string()))?;

        let mut options = match self.request_binding {
            SamlBinding::Redirect => StartSso::redirect(),
            SamlBinding::Post => StartSso::post(),
        }
        .response_binding(SsoResponseBinding::Post)
        .relay_state(relay)
        .apply_web_browser_sso_generation_rules();

        if self.force_authn {
            options = options.force_authn(ForceAuthn::Required);
        }

        let started =
            self.sp.start_sso(&self.idp, options).map_err(SamlAuthError::from_saml_error)?;

        let pending = SerializedPendingAuthnRequest::from_pending(&started.pending)?;
        let outbound = match self.request_binding {
            SamlBinding::Redirect => SamlOutbound::Redirect {
                url: started
                    .outbound
                    .redirect_url()
                    .map_err(SamlAuthError::from_saml_error)?
                    .to_owned(),
            },
            SamlBinding::Post => {
                let form = started.outbound.post_form().map_err(SamlAuthError::from_saml_error)?;
                SamlOutbound::Post {
                    action: form.action().as_str().to_owned(),
                    fields: form
                        .fields()
                        .iter()
                        .map(|f| (f.name().to_owned(), f.value().to_owned()))
                        .collect(),
                }
            }
        };

        Ok(StartedSamlLogin { outbound, pending })
    }

    /// Validate an inbound HTTP-POST `SAMLResponse` against a pending `AuthnRequest`.
    ///
    /// Returns the verified assertion identity, attributes, and replay entries. The
    /// caller MUST atomically commit `pending` consumption and every entry in
    /// `replay_entries` before creating a session.
    pub fn finish_login(
        &self,
        pending: &SerializedPendingAuthnRequest,
        saml_response: &str,
        relay_state: Option<&str>,
        now: SystemTime,
    ) -> Result<VerifiedSamlAssertion, SamlAuthError> {
        let pending_req = pending.to_pending()?;
        let mut fields = vec![FormField::new("SAMLResponse", saml_response)];
        if let Some(rs) = relay_state {
            fields.push(FormField::new("RelayState", rs));
        }

        let mut collector = CollectingReplayCache::new();
        let validation =
            SamlValidationContext::new(now, ReplayPolicy::RequireCache(&mut collector))
                .with_clock_skew(ClockSkew::five_minutes());

        let session = self
            .sp
            .finish_sso(
                &self.idp,
                &pending_req,
                BrowserInput::<SsoResponse>::post(fields),
                validation,
            )
            .map_err(SamlAuthError::from_saml_error)?;

        let verified_signature_count = session.verified_xml_signatures().len();
        if verified_signature_count == 0 {
            return Err(SamlAuthError::SignatureInvalid(
                "SAML response carried no verified XML signature".into(),
            ));
        }
        if collector.entries.is_empty() {
            return Err(SamlAuthError::ProtocolError(
                "SAML verification produced no replay protection keys".into(),
            ));
        }

        let attributes = session
            .attributes()
            .as_slice()
            .iter()
            .map(|attr| {
                (
                    attr.name().to_owned(),
                    attr.values().iter().map(|v| v.as_str().to_owned()).collect(),
                )
            })
            .collect();

        Ok(VerifiedSamlAssertion {
            issuer: session.issuer().as_str().to_owned(),
            response_id: session.response_id().as_str().to_owned(),
            assertion_id: session.assertion_id().as_str().to_owned(),
            name_id: session.name_id().value().to_owned(),
            name_id_format: session.name_id().format().map(|f| f.as_uri().to_owned()),
            attributes,
            replay_entries: collector.entries,
            verified_signature_count,
        })
    }
}

fn build_idp_descriptor(
    issuer: &str,
    config: &SsoSamlConfig,
) -> Result<IdpDescriptor, SamlAuthError> {
    let expected_entity_id =
        EntityId::try_new(issuer).map_err(|e| SamlAuthError::Config(e.to_string()))?;

    if let Some(xml) = config.idp_metadata_xml.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if config.require_signed_metadata {
            let cert_pem = config
                .idp_certificate
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    SamlAuthError::Config("require_signed_metadata requires idp_certificate".into())
                })?;
            let pinned = [CertificatePem::new(cert_pem)];
            return IdpDescriptor::from_metadata_xml_for(
                expected_entity_id,
                xml,
                MetadataTrustPolicy::RequireSignature { trusted_certificates: &pinned },
            )
            .map_err(|e| SamlAuthError::Config(e.to_string()));
        }
        return IdpDescriptor::from_metadata_xml_for(
            expected_entity_id,
            xml,
            MetadataTrustPolicy::UnsignedForCompatibility,
        )
        .map_err(|e| SamlAuthError::Config(e.to_string()));
    }

    let sso_url = config
        .idp_sso_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| SamlAuthError::Config("idp_sso_url is required".into()))?;
    let cert = config
        .idp_certificate
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| SamlAuthError::Config("idp_certificate is required".into()))?;

    let metadata_xml = generate_idp_metadata(&IdpMetadataConfig {
        entity_id: issuer.to_owned(),
        signing_certs: vec![cert.to_owned()],
        single_sign_on_service: vec![
            Endpoint::new(Binding::Redirect, sso_url),
            Endpoint::new(Binding::Post, sso_url),
        ],
        ..IdpMetadataConfig::default()
    })
    .map_err(|e| SamlAuthError::Config(e.to_string()))?;

    IdpDescriptor::from_metadata_xml_for(
        expected_entity_id,
        &metadata_xml,
        MetadataTrustPolicy::UnsignedForCompatibility,
    )
    .map_err(|e| SamlAuthError::Config(e.to_string()))
}
