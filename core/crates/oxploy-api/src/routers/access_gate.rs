//! Access gates (P25.S03, EDG-005/EDG-006): a sign-in in front of one
//! application, and the Cloudflare Access JWT verification the gate
//! alternative runs on.
//!
//! Two modes: `panel` (the Oxploy sign-in — password, passkey or one of
//! the panel's SSO/OIDC providers — checked at the entry and handed to
//! the app host as a gate cookie, see `routers/edge.rs`) and
//! `cloudflare_access` (the `Cf-Access-Jwt-Assertion` header verified
//! against the team domain's JWKS, audience pinned). Either way the
//! allow-list of emails and groups decides who passes.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::{
    Json,
    extract::{Path, State},
};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use oxploy_domain::access_gate::{GateMode, GateUser};
use oxploy_domain::permissions::{Action, ResourceType};
use oxploy_infra::db::entities::{access_gate, application, sso_provider};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde::{Deserialize, Serialize};
use tracing::instrument;

use crate::error::ApiError;
use crate::extractors::AuthUser;
use crate::routers::proxy_sync;
use crate::state::AppState;

/// The gate of an application as the API returns it. `configured: false`
/// (with nulls) when the application has no gate row yet.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct GateResponse {
    /// The configured.
    pub configured: bool,
    /// The application id.
    pub application_id: String,
    /// The enabled.
    pub enabled: bool,
    /// The mode.
    pub mode: Option<String>,
    /// The provider id.
    pub provider_id: Option<String>,
    /// The team domain.
    pub team_domain: Option<String>,
    /// The audience.
    pub audience: Option<String>,
    /// The allow emails.
    pub allow_emails: Vec<String>,
    /// The allow groups.
    pub allow_groups: Vec<String>,
}

fn string_list(value: &serde_json::Value) -> Vec<String> {
    value.as_array().map_or_default(|items| {
        items.iter().filter_map(|item| item.as_str().map(ToOwned::to_owned)).collect()
    })
}

fn gate_response(application_id: &str, row: Option<&access_gate::Model>) -> GateResponse {
    match row {
        Some(row) => GateResponse {
            configured: true,
            application_id: application_id.to_owned(),
            enabled: row.enabled,
            mode: Some(row.mode.clone()),
            provider_id: row.provider_id.clone(),
            team_domain: row.team_domain.clone(),
            audience: row.audience.clone(),
            allow_emails: string_list(&row.allow_emails),
            allow_groups: string_list(&row.allow_groups),
        },
        None => GateResponse {
            configured: false,
            application_id: application_id.to_owned(),
            enabled: false,
            mode: None,
            provider_id: None,
            team_domain: None,
            audience: None,
            allow_emails: Vec::new(),
            allow_groups: Vec::new(),
        },
    }
}

async fn require_application(
    db: &sea_orm::DatabaseConnection,
    application_id: &str,
) -> Result<(), ApiError> {
    application::Entity::find_by_id(application_id.to_owned())
        .one(db)
        .await?
        .map(|_| ())
        .ok_or_else(|| ApiError::NotFound(format!("application {application_id} not found")))
}

fn validation_error(field: &str, message: impl Into<String>) -> ApiError {
    ApiError::Validation { fields: HashMap::from([(field.to_owned(), vec![message.into()])]) }
}

/// `GET /applications/{id}/access-gate`.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    get,
    path = "/applications/{id}/access-gate",
    operation_id = "access_gate_get_access_gate",
    tag = "access_gate",
    params(("id" = String, Path)),
    responses((status = OK, body = GateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn get_gate(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<GateResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    require_application(&state.db, &id).await?;
    let row = access_gate::Entity::find()
        .filter(access_gate::Column::ApplicationId.eq(id.clone()))
        .one(&state.db)
        .await?;
    Ok(Json(gate_response(&id, row.as_ref())))
}

/// Request body of a gate upsert.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct UpsertGateRequest {
    /// Whether the gate runs.
    #[serde(default = "default_true")]
    /// The enabled.
    pub enabled: bool,
    /// `panel` or `cloudflare_access`.
    pub mode: String,
    /// Panel SSO provider slug (panel mode, optional).
    #[serde(default)]
    /// The provider id.
    pub provider_id: Option<String>,
    /// Cloudflare team domain (cloudflare_access mode).
    #[serde(default)]
    /// The team domain.
    pub team_domain: Option<String>,
    /// The `aud` a valid Access JWT must carry (cloudflare_access).
    #[serde(default)]
    /// The audience.
    pub audience: Option<String>,
    /// Allowed emails or `*@domain` patterns.
    #[serde(default)]
    /// The allow emails.
    pub allow_emails: Vec<String>,
    /// Allowed group names.
    #[serde(default)]
    /// The allow groups.
    pub allow_groups: Vec<String>,
}

fn default_true() -> bool {
    true
}

/// `PUT /applications/{id}/access-gate`: create or replace the gate,
/// then re-write the application's routes so the edge hook appears.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    put,
    path = "/applications/{id}/access-gate",
    operation_id = "access_gate_put_access_gate",
    tag = "access_gate",
    params(("id" = String, Path)),
    request_body = UpsertGateRequest,
    responses((status = OK, body = GateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn put_gate(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpsertGateRequest>,
) -> Result<Json<GateResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    require_application(&state.db, &id).await?;
    let mode = GateMode::parse(&body.mode)
        .ok_or_else(|| validation_error("mode", "the mode must be panel or cloudflare_access"))?;
    let provider_id = body.provider_id.as_deref().map(str::trim).filter(|value| !value.is_empty());
    let team_domain = body
        .team_domain
        .as_deref()
        .map(|value| value.trim().trim_start_matches("https://").trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty());
    let audience = body.audience.as_deref().map(str::trim).filter(|value| !value.is_empty());
    if mode == GateMode::CloudflareAccess {
        match team_domain.as_deref() {
            Some(team) if team.contains('.') && !team.contains(char::is_whitespace) => {}
            _ => {
                return Err(validation_error(
                    "team_domain",
                    "cloudflare_access needs the team domain, such as team.cloudflareaccess.com",
                ));
            }
        }
        if audience.is_none() {
            return Err(validation_error(
                "audience",
                "cloudflare_access needs the audience (the application AUD tag)",
            ));
        }
    }
    if let Some(provider) = provider_id {
        let found = sso_provider::Entity::find()
            .filter(sso_provider::Column::ProviderId.eq(provider.to_owned()))
            .one(&state.db)
            .await?;
        if found.is_none() {
            return Err(validation_error(
                "provider_id",
                format!("SSO provider '{provider}' not found"),
            ));
        }
    }
    for email in &body.allow_emails {
        let email = email.trim();
        if email.is_empty() || !email.contains('@') {
            return Err(validation_error(
                "allow_emails",
                format!("'{email}' is not an email or a *@domain pattern"),
            ));
        }
    }
    let stamp = chrono::Utc::now().to_rfc3339();
    let emails = serde_json::json!(
        body.allow_emails.iter().map(|email| email.trim().to_owned()).collect::<Vec<_>>()
    );
    let groups = serde_json::json!(
        body.allow_groups
            .iter()
            .map(|group| group.trim().to_owned())
            .filter(|group| !group.is_empty())
            .collect::<Vec<_>>()
    );
    let existing = access_gate::Entity::find()
        .filter(access_gate::Column::ApplicationId.eq(id.clone()))
        .one(&state.db)
        .await?;
    let row = match existing {
        Some(old) => {
            let mut active: access_gate::ActiveModel = old.into();
            active.enabled = Set(body.enabled);
            active.mode = Set(mode.as_str().to_owned());
            active.provider_id = Set(provider_id.map(ToOwned::to_owned));
            active.team_domain = Set(team_domain);
            active.audience = Set(audience.map(ToOwned::to_owned));
            active.allow_emails = Set(emails);
            active.allow_groups = Set(groups);
            active.updated_at = Set(stamp);
            active.update(&state.db).await?
        }
        None => {
            access_gate::ActiveModel {
                access_gate_id: Set(ulid::Ulid::new().to_string()),
                application_id: Set(id.clone()),
                enabled: Set(body.enabled),
                mode: Set(mode.as_str().to_owned()),
                provider_id: Set(provider_id.map(ToOwned::to_owned)),
                team_domain: Set(team_domain),
                audience: Set(audience.map(ToOwned::to_owned)),
                allow_emails: Set(emails),
                allow_groups: Set(groups),
                created_at: Set(stamp.clone()),
                updated_at: Set(stamp),
            }
            .insert(&state.db)
            .await?
        }
    };
    proxy_sync::sync_application_proxy(&state.db, &id, &state.config.data_dir).await;
    Ok(Json(gate_response(&id, Some(&row))))
}

/// Request body for removing a gate.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(utoipa::ToSchema)]
pub struct RemoveGateRequest {
    /// Must be `true`: removing the gate opens the application.
    pub confirm: bool,
}

/// `DELETE /applications/{id}/access-gate`.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    delete,
    path = "/applications/{id}/access-gate",
    operation_id = "access_gate_remove_access_gate",
    tag = "access_gate",
    params(("id" = String, Path)),
    request_body = RemoveGateRequest,
    responses((status = OK, body = GateResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn remove_gate(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<RemoveGateRequest>,
) -> Result<Json<GateResponse>, ApiError> {
    auth.require_permission(Action::Update, ResourceType::Application)?;
    if !body.confirm {
        return Err(ApiError::BadRequest(
            "confirm must be true: removing the gate opens the application".to_owned(),
        ));
    }
    require_application(&state.db, &id).await?;
    let existing = access_gate::Entity::find()
        .filter(access_gate::Column::ApplicationId.eq(id.clone()))
        .one(&state.db)
        .await?
        .ok_or_else(|| ApiError::NotFound("no access gate on this application".to_owned()))?;
    access_gate::Entity::delete_by_id(existing.access_gate_id).exec(&state.db).await?;
    proxy_sync::sync_application_proxy(&state.db, &id, &state.config.data_dir).await;
    Ok(Json(gate_response(&id, None)))
}

/// Sign-out answer: where each mode signs the visitor out.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct SignOutResponse {
    /// The Cloudflare Access logout URL (ends the team session for
    /// every gated app), when the gate is a Cloudflare one.
    pub cloudflare_logout_url: Option<String>,
    /// The panel sign-out entry on the application host (clears the
    /// gate and clearance cookies there).
    pub panel_sign_out_url: String,
}

/// `POST /applications/{id}/access-gate/sign-out`: the sign-out URLs.
///
/// Sign-out across gated apps (P25.S03): for Cloudflare Access the
/// team logout ends every app's session at once; for the panel gate
/// the entry on the app host clears its cookies.
#[instrument(skip_all, fields(application_id = %id))]
#[utoipa::path(
    post,
    path = "/applications/{id}/access-gate/sign-out",
    operation_id = "access_gate_sign_out",
    tag = "access_gate",
    params(("id" = String, Path)),
    responses((status = OK, body = SignOutResponse)),
    security(("sessionCookie" = []), ("bearerAuth" = [])),
)]
pub async fn sign_out(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<SignOutResponse>, ApiError> {
    auth.require_permission(Action::Read, ResourceType::Application)?;
    require_application(&state.db, &id).await?;
    let row = access_gate::Entity::find()
        .filter(access_gate::Column::ApplicationId.eq(id.clone()))
        .one(&state.db)
        .await?;
    let cloudflare_logout_url = row
        .as_ref()
        .filter(|row| row.mode == "cloudflare_access")
        .and_then(|row| row.team_domain.clone())
        .map(|team| format!("https://{team}/cdn-cgi/access/logout"));
    Ok(Json(SignOutResponse {
        cloudflare_logout_url,
        panel_sign_out_url: format!(
            "{}/api/v1/edge/gate-sign-out",
            state.config.admin_url.trim_end_matches('/')
        ),
    }))
}

// ---------------------------------------------------------------------------
// Cloudflare Access JWT verification
// ---------------------------------------------------------------------------

/// The claims of a Cloudflare Access JWT this gate reads.
#[derive(Debug, Deserialize)]
struct CfClaims {
    email: Option<String>,
    sub: Option<String>,
    #[serde(default)]
    groups: Option<Vec<String>>,
}

/// Verify a Cloudflare Access JWT against a JWKS document: RS256
/// signature by the key the header names, audience pinned, expiry
/// honoured. Pure over the JWKS value, so the tests run it without a
/// network.
///
/// # Errors
///
/// One sentence per failure, for the log line at the hook.
pub fn cf_verify_with_jwks(
    token: &str,
    jwks: &serde_json::Value,
    audience: &str,
) -> Result<GateUser, String> {
    let header = decode_header(token).map_err(|error| format!("unreadable JWT header: {error}"))?;
    let kid = header.kid.ok_or_else(|| "the JWT names no key (kid)".to_owned())?;
    let keys = jwks
        .get("keys")
        .and_then(|keys| keys.as_array())
        .ok_or_else(|| "the JWKS has no keys".to_owned())?;
    let key = keys
        .iter()
        .find(|candidate| {
            candidate.get("kid").and_then(|value| value.as_str()) == Some(kid.as_str())
        })
        .ok_or_else(|| format!("no JWKS key named '{kid}'"))?;
    let (Some(n), Some(e)) = (
        key.get("n").and_then(|value| value.as_str()),
        key.get("e").and_then(|value| value.as_str()),
    ) else {
        return Err("the JWKS key is not an RSA key".to_owned());
    };
    let decoding_key = DecodingKey::from_rsa_components(n, e)
        .map_err(|error| format!("the JWKS key could not be read: {error}"))?;
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_audience(&[audience]);
    validation.leeway = 10;
    validation.required_spec_claims.insert("exp".to_owned());
    let data = decode::<CfClaims>(token, &decoding_key, &validation)
        .map_err(|error| format!("the JWT was refused: {error}"))?;
    let email = data
        .claims
        .email
        .or(data.claims.sub)
        .ok_or_else(|| "the JWT carries no email or subject".to_owned())?;
    Ok(GateUser { email, groups: data.claims.groups.unwrap_or_default() })
}

fn jwks_cache() -> &'static Mutex<HashMap<String, (Instant, serde_json::Value)>> {
    static CACHE: std::sync::LazyLock<Mutex<HashMap<String, (Instant, serde_json::Value)>>> =
        std::sync::LazyLock::new(|| Mutex::new(HashMap::new()));
    &CACHE
}

/// The JWKS of a team domain, fetched once an hour and cached.
fn certs_url(team_domain: &str) -> Result<String, String> {
    // A real Cloudflare team domain: fetch over https.
    // A loopback http base (http://127.0.0.1:PORT or http://localhost:PORT)
    // is accepted as a local stand-in for tests / self-hosted verification;
    // only loopback is allowed so this never becomes an SSRF primitive.
    if let Some(base) = team_domain.strip_prefix("http://") {
        let host = base.split('/').next().unwrap_or_default();
        let host_no_port = host.rsplit_once(':').map_or(host, |(h, _)| h);
        let loopback = host_no_port == "127.0.0.1" || host_no_port == "localhost";
        if loopback {
            return Ok(format!("http://{base}/cdn-cgi/access/certs"));
        }
        return Err("only a loopback http team domain is allowed as a stand-in".to_owned());
    }
    Ok(format!("https://{team_domain}/cdn-cgi/access/certs"))
}

async fn team_jwks(team_domain: &str) -> Result<serde_json::Value, String> {
    let fresh_for = Duration::from_secs(3600);
    if let Ok(cache) = jwks_cache().lock()
        && let Some((fetched_at, jwks)) = cache.get(team_domain)
        && fetched_at.elapsed() < fresh_for
    {
        return Ok(jwks.clone());
    }
    let url = certs_url(team_domain)?;
    let jwks: serde_json::Value = reqwest::get(&url)
        .await
        .map_err(|error| format!("the Cloudflare certs could not be fetched: {error}"))?
        .error_for_status()
        .map_err(|error| format!("the Cloudflare certs answered an error: {error}"))?
        .json()
        .await
        .map_err(|error| format!("the Cloudflare certs were not JSON: {error}"))?;
    if let Ok(mut cache) = jwks_cache().lock() {
        cache.insert(team_domain.to_owned(), (Instant::now(), jwks.clone()));
    }
    Ok(jwks)
}

/// Verify a Cloudflare Access JWT for a gate: fetch the team JWKS
/// (cached) and check the token against it.
///
/// # Errors
///
/// One sentence per failure, for the log line at the hook.
pub async fn cf_verify(token: &str, team_domain: &str, audience: &str) -> Result<GateUser, String> {
    if team_domain.trim().is_empty() || audience.trim().is_empty() {
        return Err("the gate names no team domain or audience".to_owned());
    }
    let jwks = team_jwks(team_domain).await?;
    cf_verify_with_jwks(token, &jwks, audience)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jsonwebtoken::{EncodingKey, Header, encode};

    const TEST_KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----
MIIEvAIBADANBgkqhkiG9w0BAQEFAASCBKYwggSiAgEAAoIBAQCOqtxMxOuZk3Yv
FVh+q/yOnA1TwtmPebf7TZrpWRTmf0ua6+X2hdri7VBcyrBeuv77n3hd/WUP/zwW
z5QFdjl+mb7ZOvBXpaL2etqgwpan63zt78vN3mqcrVxfnaQzulIj8bzsF7vzFR7e
B66xYoQuazUhyZQ4w4ukcXsDV8kREMVDeXSO6cg+IM8Zqh3bNwqHbDRNW72siX9t
Rh740Jyy+tlaxTo012iBSeycL9nlbLkLY02lFnVEXNLsHiJHTy4t4zg7gJrG3WTC
H7ICuMK4hVP4aoQdoU04dkbmNADT18WAPYa/eqxDc18Doqmq0E0OzEHwU3ZnW2LY
bepF/ii/AgMBAAECggEABjs7RRUiz0HsGxFdHKdJcDcrs9liZExmN1FD72ZHLewo
crtT/4kILvo7lNn7ix+yzG3CNaTAOcslpj9p0TVBPKDdf6J95e4jqI1kKDpnly0H
d2MObU8GLBK8YqbBicrdFJnV7R/6QxtMjlkajb/mUxq2puOlmDceTc/xFgvLCfY3
XImfK9QxcwBKg1XA2PaTuVGavGN1vOBeB5kWDhZe+8o4FajEI9mBefMcZGP0y/t9
gGOh8p99XQ/zi+Np41rzrc/ujpQy1AV3a/7qURYtLYeoIAjIet+HCork/qCkRryp
A2WfmFKzO/uD+mCZn70fihb/apK5gaVn/uE8HDhRaQKBgQDDkx6dzvogRaVyUW8v
WZwSEYuCPS+9FrMtsUCBkENUEmYL2JY+y4thIyPxy7kmm9OZ4chOqgLOnH/tJPB0
EHfLNK9MHOK4/rVKQ6feYJnSLRCnAAN9ws3xH8msZg/1a+L8hlMcjYVK9WgjVyG3
rZs9BUv/C0sNBUAtY6YBAylqmQKBgQC6vxFlcYQiNQ0AbphfQtSjPaPgbziOZRZR
Bai5yaMkwCH7nyxFuB5YLIFwPSMy0s5swX6GwsjjBJN2wxzjIlS5ErnQcHga6NFb
9juFeCILzZsSrrfqQlIMXHg80XegrfFRzXSiGFq/Gl/W8BuHZnJu3Gx/CBPlht7r
M6dQYWxdFwKBgCPViP6RNfNDz5Sqpxyd5qLI5C7w1xZmWl484/zZWfzFgj0Zai4H
TXp23dcn5LzWQGcpn3IKZIlG04m4AvbBLbHl7Vic0k3jHYSF8PQl7wk7iJmQvxMD
5ogPsvwLl1D4e5aZZhENPScG4BXZmSv2e0Mq/Um14AJ6u8+VOo1k7unBAoGAdsq+
LTKlpADtMV4ozUg87U5zpXv6lRIWvRmFeBGdFu6lb2OUjREPNHWzLQunDVht+V6o
tt7HXSn3CDAbexzGmiggTUiODkgVjZM3z7JYrftvbtX3pivj93sG/WEd4PdlL+0r
CUXGzBPh7V81k88GciEDX1drGLHPsfxcrVQb06cCgYA8p4YQvuqEGmspDbCv7hYH
/Ox9l13imHlEgB6OZ5l2JQppbsJIn5x+PWXufFQ0lbjeBs98Ee9GhwsCy+htYMjF
KGTS+LnhNygUdErdFhaigXLtTSQbxiqnh1+ZJXqotk31RmQk7WxkkhcOScRLNQgM
izwG/CWOlALvw/Q3dLx+Dw==
-----END PRIVATE KEY-----";
    const TEST_JWKS: &str = r#"{"keys": [{"kty": "RSA", "kid": "test-key-1", "use": "sig", "alg": "RS256", "n": "jqrcTMTrmZN2LxVYfqv8jpwNU8LZj3m3-02a6VkU5n9Lmuvl9oXa4u1QXMqwXrr--594Xf1lD_88Fs-UBXY5fpm-2TrwV6Wi9nraoMKWp-t87e_Lzd5qnK1cX52kM7pSI_G87Be78xUe3geusWKELms1IcmUOMOLpHF7A1fJERDFQ3l0junIPiDPGaod2zcKh2w0TVu9rIl_bUYe-NCcsvrZWsU6NNdogUnsnC_Z5Wy5C2NNpRZ1RFzS7B4iR08uLeM4O4Caxt1kwh-yArjCuIVT-GqEHaFNOHZG5jQA09fFgD2Gv3qsQ3NfA6KpqtBNDsxB8FN2Z1ti2G3qRf4ovw", "e": "AQAB"}]}"#;

    fn signed_token(audience: &str, email: &str, exp: u64) -> String {
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some("test-key-1".to_owned());
        let claims = serde_json::json!({
            "email": email,
            "aud": audience,
            "exp": exp,
            "sub": "user-1",
        });
        let key = EncodingKey::from_rsa_pem(TEST_KEY_PEM.as_bytes()).expect("test key parses");
        encode(&header, &claims, &key).expect("test token signs")
    }

    #[test]
    fn valid_access_jwt_verifies() {
        let jwks: serde_json::Value = serde_json::from_str(TEST_JWKS).expect("jwks parses");
        let now = chrono::Utc::now().timestamp();
        let token = signed_token("my-audience", "ada@example.com", (now + 300).cast_unsigned());
        let user = cf_verify_with_jwks(&token, &jwks, "my-audience").expect("verifies");
        assert_eq!(user.email, "ada@example.com");
    }

    #[test]
    fn forged_and_wrong_audience_jwts_are_refused() {
        let jwks: serde_json::Value = serde_json::from_str(TEST_JWKS).expect("jwks parses");
        let now = chrono::Utc::now().timestamp().cast_unsigned();
        // Wrong audience.
        let wrong_aud = signed_token("someone-elses-app", "ada@example.com", now + 300);
        assert!(cf_verify_with_jwks(&wrong_aud, &jwks, "my-audience").is_err());
        // Expired.
        let expired = signed_token("my-audience", "ada@example.com", now - 300);
        assert!(cf_verify_with_jwks(&expired, &jwks, "my-audience").is_err());
        // Garbage.
        assert!(cf_verify_with_jwks("not.a.jwt", &jwks, "my-audience").is_err());
        assert!(cf_verify_with_jwks("", &jwks, "my-audience").is_err());
        // Tampered signature: flip the last character.
        let mut tampered: Vec<char> =
            signed_token("my-audience", "ada@example.com", now + 300).chars().collect();
        let last = tampered.len() - 1;
        tampered[last] = if tampered[last] == 'A' { 'B' } else { 'A' };
        let tampered: String = tampered.into_iter().collect();
        assert!(cf_verify_with_jwks(&tampered, &jwks, "my-audience").is_err());
        // Unknown kid: a JWKS without our key.
        let empty = serde_json::json!({"keys": []});
        let token = signed_token("my-audience", "ada@example.com", now + 300);
        assert!(cf_verify_with_jwks(&token, &empty, "my-audience").is_err());
    }

    #[test]
    fn loopback_certs_url_is_allowed_but_remote_http_is_not() {
        assert_eq!(
            certs_url("http://127.0.0.1:9999").unwrap(),
            "http://127.0.0.1:9999/cdn-cgi/access/certs"
        );
        assert_eq!(
            certs_url("http://localhost:9999").unwrap(),
            "http://localhost:9999/cdn-cgi/access/certs"
        );
        assert_eq!(
            certs_url("team.cloudflareaccess.com").unwrap(),
            "https://team.cloudflareaccess.com/cdn-cgi/access/certs"
        );
        assert!(certs_url("http://evil.example.com:9999").is_err());
    }

    #[tokio::test]
    async fn cf_verify_positive_path_against_local_jwks_stand_in() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let jwks_body = TEST_JWKS.to_owned();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            // Serve one request (the JWKS fetch).
            if let Ok((mut socket, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = socket.read(&mut buf).await;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    jwks_body.len(),
                    jwks_body
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
        });
        let now = chrono::Utc::now().timestamp().cast_unsigned();
        let token = signed_token("my-audience", "ada@example.com", now + 300);
        let team = format!("http://127.0.0.1:{}", addr.port());
        let user =
            cf_verify(&token, &team, "my-audience").await.expect("verifies against local JWKS");
        assert_eq!(user.email, "ada@example.com");
    }
}
