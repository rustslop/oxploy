#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! P14.S06 / IAM-017 — SAML negative/positive assertions against a fake IdP
//! built with the same `saml-rs` the SP uses (the "provider's fake" of the
//! brief; the Keycloak E2E scenario is not part of this run).
//!
//! A real SP (`oxploy_auth::saml`) and a real IdP (`saml_rs::IdentityProvider`
//! with the test key below) are wired together: the IdP issues signed
//! responses, the SP verifies them through `finish_login`. Tampered payloads
//! and a response issued for a different SP audience must be refused.

use std::time::SystemTime;

use base64::Engine as _;
use oxploy_auth::saml::{SamlAuthError, SamlServiceProvider};
use oxploy_domain::sso::SsoSamlConfig;
use saml_rs::constants::Binding;
use saml_rs::entity::User;
use saml_rs::idp::{IdentityProvider, LoginResponseOptions};
use saml_rs::metadata::{Endpoint, IdpMetadataConfig};
use saml_rs::{EntitySetting, ServiceProvider};

const IDP_ENTITY: &str = "https://idp.p14.test/entity";
const SP_ENTITY: &str = "https://sp.p14.test/entity";
const OTHER_SP_ENTITY: &str = "https://other-sp.p14.test/entity";
const ACS_URL: &str = "https://sp.p14.test/acs";
const RELAY: &str = "relay-state-1";

const IDP_KEY: &str = r#"-----BEGIN PRIVATE KEY-----
MIIEvAIBADANBgkqhkiG9w0BAQEFAASCBKYwggSiAgEAAoIBAQDbwhJNP/XeVCHT
ITMhIJHVdzBtAcqRNEigalbKd1x4hkjIRZEcRFk0FUnTl9gbNPt/vRFVvfZYerxS
xymrY64Pgju5mf1zZ2/opk13FiofMO7OLztNROKaM1bjV/tZzCNxDJmgR2Du6uVJ
Vzuns7N9STrR6rMkCNnr014fo5ZJzsPxtbxKHF7v/YCUtiQ28O4AXhz5Ds87hqOK
znIvubSYxV2menyUADWjGBjNeRIe3a/XzDLEnX1anBbzeVfNQ41O8lIVjmh1Bk/H
vwLm/CxhDSH2ewRPukLPKoigzWekLLb1BSWoZySzRda7xiW/B9CyYxCEIGfTxIUm
vjMpO9apAgMBAAECggEABiCdKLDrMW3LG6XwqlshddWYRhHSDMZrwqf0ZOTQcT6H
8lLuPt7bqzYaFDTxqPXgj/6SPdUeyfdyH3oU0Vs60+KKY8cavV2u+HUFR+1tneex
YOe0PEKlcYM+SEyAYk/s1Q7INyMxCA2zTZ40YvKsbdvdhf4zTIKVVkaoeIgJKA73
RKgcaGA5A+RzvJwyMvQ8VSh1pXEL7zUm4LQxAIgcZz8prYs6qupipwu0cumimA+K
HZfBVmLI6uSe4kiH8vhQ3tpzJHBp0hN2kBwQodAwqevJZ0X2ufN/UwIYGNegbDPa
AH/+KY9p1XJi7/5CgaxM1qiAKgd38bTXK0b7Tz3xuQKBgQD2A+dS70P+QRzYKt1w
hYj4KMSSqJYgXpxGyJ7Ilt9pg7fhlN49292ewHh4ML+qKfbSPTOgxjNsaAKaklOk
0x2SoAYsFofUnP9O3XqhXmARc+5c6lrnQjKUFKmHqGpyqAJJxpOpEhQlqlDG8R+B
RHBtkeftCxRkEdUgj6458Ckz0wKBgQDkrVsyplCSKsvJ+xZqxqO9m+badmMCUujz
DcfwqfmjDvMEbBPzJCQNBKnI92aJ/uBlhikEklZdHGmayyQULfJChzsRsrCF2/T7
XwSsjFLoqc/B6QDrSM40frfcCnNng12UQ+zdOMzeyTreVOWde8kwdw8OkjjZSMiC
vZ0zSMZKEwKBgGsZyfQWC+C9kgQdrSeWSsnWXbWHRUw0RA6guleTLxHtcPj46UO+
2x2IpymT92zqNfTTBg3hG3P/V9rZBycDbaVumyFIcbvC2XcI/qEPx/zxHn0+3XI+
JGzJDgDr9eOSduSNWa1KHJFFM0NYp6GMHPHmijRtFWR3SvSQ+IVqo1VXAoGAHXwE
oDk1dkMyV26aa1YFUrNBRrWw+mG6S2xhdTRVTaLlzpIo2Fa2lz8crR7JB83nHO/5
Ze+AVy0MqLq8giWScOWCxjtl6zx7D9YmgiDtp7YNZZEnXy7Z94bHKgXm71fOvwkr
BzMFp0wG3RfRK0cEn80aEeTkk4+A2uqb1Drz5iUCgYAh+PG0cplOBnMVY/lqt/2G
DLGzJa4+6qJska3fO+PDpsFsf2lndi6yTMOWpyKcjf49oOJR0OgtU6cmw/VycXYs
h0j0/HHml/tMfuZqSjPVzA0eorMM5baHd9HF8lbxJIFCnYWZr1xzuyBTcQS3dzRK
vKtOu660crim2ZRCpPGU1g==
-----END PRIVATE KEY-----"#;
const IDP_CERT: &str = r#"-----BEGIN CERTIFICATE-----
MIIDGTCCAgGgAwIBAgIUbZP9px1dl9mAAloFc8i9L5ZskaAwDQYJKoZIhvcNAQEL
BQAwHDEaMBgGA1UEAwwRZmFrZS1pZHAucDE0LnRlc3QwHhcNMjYxMjExMTgwMzE3
WhcNMzYxMjA4MTgwMzE3WjAcMRowGAYDVQQDDBFmYWtlLWlkcC5wMTQudGVzdDCC
ASIwDQYJKoZIhvcNAQEBBQADggEPADCCAQoCggEBANvCEk0/9d5UIdMhMyEgkdV3
MG0BypE0SKBqVsp3XHiGSMhFkRxEWTQVSdOX2Bs0+3+9EVW99lh6vFLHKatjrg+C
O7mZ/XNnb+imTXcWKh8w7s4vO01E4pozVuNX+1nMI3EMmaBHYO7q5UlXO6ezs31J
OtHqsyQI2evTXh+jlknOw/G1vEocXu/9gJS2JDbw7gBeHPkOzzuGo4rOci+5tJjF
XaZ6fJQANaMYGM15Eh7dr9fMMsSdfVqcFvN5V81DjU7yUhWOaHUGT8e/Aub8LGEN
IfZ7BE+6Qs8qiKDNZ6QstvUFJahnJLNF1rvGJb8H0LJjEIQgZ9PEhSa+Myk71qkC
AwEAAaNTMFEwHQYDVR0OBBYEFAcqXvQ5Ido7v4D5rkHRI7pAGRhxMB8GA1UdIwQY
MBaAFAcqXvQ5Ido7v4D5rkHRI7pAGRhxMA8GA1UdEwEB/wQFMAMBAf8wDQYJKoZI
hvcNAQELBQADggEBAJtkKMgLNujP/SwcLNh4hlrnn0IBBGNPs5bzjRlePSP8O65u
ybVJctIINIpurlsPDVUIvSwge1dYzjBPB3yc6BX5cO+MaLU/C6z9LDRQmHiyMn8k
b+nrsR9ljsOrCp2HyKtoiQGp01JhGoVstDLwzHzw1sP5bTmTGfbpmdxMS8qM+/pa
sSvz6JBVd1y95qj2CLp8TZeP21J/KyAkjxKFd9xN2G1yd/q19anS2lzDoozSXVio
7oBPehU4rmPbPA0KoUOarCWwcJNTQz0+pWHRSw6v176AhcYYQ5FUoSZyF/uGth5I
/F9imrGpc2MIlI7Tlpyjncl3t2m23yUHRHiWYgI=
-----END CERTIFICATE-----"#;

fn fake_idp() -> IdentityProvider {
    let config = IdpMetadataConfig {
        entity_id: IDP_ENTITY.to_owned(),
        signing_certs: vec![IDP_CERT.to_owned()],
        single_sign_on_service: vec![
            Endpoint::new(Binding::Redirect, "https://idp.p14.test/sso"),
            Endpoint::new(Binding::Post, "https://idp.p14.test/sso"),
        ],
        ..IdpMetadataConfig::default()
    };
    let mut setting = EntitySetting::default();
    setting.private_key = Some(IDP_KEY.to_owned());
    setting.signing_cert = Some(IDP_CERT.to_owned());
    IdentityProvider::from_config(&config, setting).expect("fake IdP builds")
}

fn sp() -> SamlServiceProvider {
    let idp = fake_idp();
    let config: SsoSamlConfig =
        serde_json::from_value(serde_json::json!({ "idp_metadata_xml": idp.metadata_xml() }))
            .expect("config");
    SamlServiceProvider::from_config(IDP_ENTITY, SP_ENTITY, ACS_URL, &config).expect("SP builds")
}

/// Issue a signed response from the fake IdP for `sp_entity` (over the SP
/// metadata the panel would publish), answering the pending request.
fn issue_for(
    sp_entity: &str,
) -> (SamlServiceProvider, String, oxploy_auth::saml::SerializedPendingAuthnRequest) {
    let service = sp();
    let started = service.start_login(RELAY).expect("start login");
    let pending = started.pending;

    // The SP metadata the IdP answers to: ours, or a lookalike other SP with
    // the same ACS URL but a different entityID (different audience).
    let sp_metadata = if sp_entity == SP_ENTITY {
        service.metadata_xml().to_owned()
    } else {
        service.metadata_xml().replace(SP_ENTITY, sp_entity)
    };
    let peer = ServiceProvider::from_metadata(&sp_metadata, EntitySetting::default())
        .expect("peer SP metadata parses");
    let idp = fake_idp();
    let user = User::new("person@p14.test");
    let options = LoginResponseOptions {
        in_response_to: Some(&pending.request_id),
        relay_state: Some(RELAY),
        ..LoginResponseOptions::default()
    };
    let context = idp
        .create_login_response(&peer, Binding::Post, &user, &options)
        .expect("IdP issues a signed response");
    (service, context.context, pending)
}

#[test]
fn saml_fake_idp_signed_response_verifies() {
    let (service, response, pending) = issue_for(SP_ENTITY);
    let verified = service
        .finish_login(&pending, &response, Some(RELAY), SystemTime::now())
        .expect("signed response for this SP verifies");
    assert_eq!(verified.name_id, "person@p14.test");
    assert_eq!(verified.issuer, IDP_ENTITY);
    assert!(verified.verified_signature_count >= 1, "a signature was verified");
    assert!(
        !verified.replay_entries.is_empty(),
        "replay keys are produced for the caller to commit"
    );
}

#[test]
fn saml_tampered_response_is_rejected() {
    let (service, response, pending) = issue_for(SP_ENTITY);
    // Rewrite the NameID inside the signed XML, then re-encode: the signature
    // no longer covers the assertion.
    let xml = base64::engine::general_purpose::STANDARD.decode(&response).expect("b64");
    let xml = String::from_utf8_lossy(&xml).replace("person@p14.test", "attacker@p14.test");
    let tampered = base64::engine::general_purpose::STANDARD.encode(xml.as_bytes());
    let err = service
        .finish_login(&pending, &tampered, Some(RELAY), SystemTime::now())
        .expect_err("tampered assertion must be refused");
    assert!(
        matches!(err, SamlAuthError::SignatureInvalid(_)),
        "tampering is a signature failure: {err:?}"
    );
}

#[test]
fn saml_wrong_audience_is_rejected() {
    let (service, response, pending) = issue_for(OTHER_SP_ENTITY);
    let err = service
        .finish_login(&pending, &response, Some(RELAY), SystemTime::now())
        .expect_err("response for another audience must be refused");
    assert!(matches!(err, SamlAuthError::AudienceMismatch(_)), "wrong audience: {err:?}");
}
